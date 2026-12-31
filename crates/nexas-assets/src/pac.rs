use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::ZlibDecoder;
use ruzstd::StreamingDecoder;

use crate::encoding::{
    decode_bytes, detect_table_encoding, fnv1a_lower_hash, strip_path, to_lower_ascii, TextEncoding,
};
use crate::error::{AssetError, Result};

#[derive(Debug, Clone)]
pub struct PacEntry {
    pub name: String,
    pub lower_name: String,
    pub name_hash: u64,
    pub offset: u64,
    pub orig_size: u32,
    pub comp_size: u32,
}

pub struct PacArchive {
    file: File,
    pub file_path: PathBuf,
    pub file_name: String,
    pub comp_type: i32,
    pub index_encoding: TextEncoding,
    pub entries: Vec<PacEntry>,
}

fn read_u32_le(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    cur_byte: u8,
    bits_left: u8,
    error: bool,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            cur_byte: 0,
            bits_left: 0,
            error: false,
        }
    }

    #[inline]
    fn read_bit(&mut self) -> u32 {
        if self.bits_left == 0 {
            if self.byte_pos >= self.data.len() {
                self.error = true;
                return 0;
            }
            self.cur_byte = self.data[self.byte_pos];
            self.byte_pos += 1;
            self.bits_left = 8;
        }
        self.bits_left -= 1;
        ((self.cur_byte >> self.bits_left) & 1) as u32
    }

    #[inline]
    fn read_bits(&mut self, count: u32) -> u32 {
        let mut v = 0u32;
        for _ in 0..count {
            v = (v << 1) | self.read_bit();
        }
        v
    }
}

fn read_huff_tree(
    br: &mut BitReader<'_>,
    lhs: &mut [u16; 1024],
    rhs: &mut [u16; 1024],
    next_node: &mut usize,
) -> u16 {
    if br.error {
        return 0;
    }
    if br.read_bit() != 0 {
        if *next_node >= 1024 {
            br.error = true;
            return 0;
        }
        let id = *next_node;
        *next_node += 1;
        lhs[id] = read_huff_tree(br, lhs, rhs, next_node);
        rhs[id] = read_huff_tree(br, lhs, rhs, next_node);
        id as u16
    } else {
        br.read_bits(8) as u16
    }
}

fn huffman_decode(data: &[u8], out_size: usize) -> Option<Vec<u8>> {
    let mut out = vec![0u8; out_size];
    if out_size == 0 {
        return Some(out);
    }
    let mut br = BitReader::new(data);
    let mut lhs = [0u16; 1024];
    let mut rhs = [0u16; 1024];
    let mut next_node = 256usize;
    let root = read_huff_tree(&mut br, &mut lhs, &mut rhs, &mut next_node);
    if br.error {
        return None;
    }
    for slot in &mut out {
        let mut n = root as usize;
        while n >= 256 {
            n = if br.read_bit() != 0 {
                rhs[n] as usize
            } else {
                lhs[n] as usize
            };
            if br.error {
                return None;
            }
        }
        *slot = n as u8;
    }
    Some(out)
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut offset: u64, mut dst: &mut [u8]) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !dst.is_empty() {
        let n = file.seek_read(dst, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected EOF in PAC seek_read",
            ));
        }
        offset += n as u64;
        dst = &mut dst[n..];
    }
    Ok(())
}

#[cfg(unix)]
fn read_exact_at(file: &File, mut offset: u64, mut dst: &mut [u8]) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    while !dst.is_empty() {
        let n = file.read_at(dst, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected EOF in PAC read_at",
            ));
        }
        offset += n as u64;
        dst = &mut dst[n..];
    }
    Ok(())
}

impl PacArchive {
    pub fn open<P: AsRef<Path>>(path: P, requested_enc: TextEncoding) -> Result<Self> {
        let path_buf = path.as_ref().to_path_buf();
        let file_name = strip_path(&path_buf.to_string_lossy()).to_owned();
        let file = File::open(&path_buf)?;
        let file_len = file.metadata()?.len();
        if file_len < 16 {
            return Err(AssetError::InvalidPac(
                file_name,
                "file smaller than 16 bytes".into(),
            ));
        }

        let mut header = [0u8; 12];
        read_exact_at(&file, 0, &mut header)?;
        if &header[0..3] != b"PAC" {
            return Err(AssetError::InvalidPac(
                file_name,
                "missing PAC magic".into(),
            ));
        }
        let entry_count = read_u32_le(&header[4..8]) as usize;
        let comp_type = read_u32_le(&header[8..12]) as i32;

        let mut footer = [0u8; 4];
        read_exact_at(&file, file_len - 4, &mut footer)?;
        let index_size = read_u32_le(&footer) as u64;
        if index_size == 0 || index_size > file_len - 16 {
            return Err(AssetError::InvalidPac(
                file_name,
                format!("invalid index size {index_size}"),
            ));
        }

        let mut raw_index = vec![0u8; index_size as usize];
        read_exact_at(&file, file_len - 4 - index_size, &mut raw_index)?;
        for b in &mut raw_index {
            *b = !*b;
        }

        let decoded_bytes = entry_count.checked_mul(76).ok_or_else(|| {
            AssetError::InvalidPac(file_name.clone(), "entry count overflow".into())
        })?;
        let index_data = huffman_decode(&raw_index, decoded_bytes).ok_or_else(|| {
            AssetError::InvalidPac(file_name.clone(), "Huffman index decode failed".into())
        })?;

        let mut raw_names: Vec<&[u8]> = Vec::with_capacity(entry_count);
        for i in 0..entry_count {
            let rec = &index_data[i * 76..(i + 1) * 76];
            let name_len = rec[..64].iter().position(|&b| b == 0).unwrap_or(64);
            raw_names.push(&rec[..name_len]);
        }

        let strict_override = requested_enc != TextEncoding::Auto;
        let index_encoding = detect_table_encoding(&raw_names, requested_enc, false);

        let mut entries = Vec::with_capacity(entry_count);
        for (i, raw_name) in raw_names.iter().enumerate() {
            let rec = &index_data[i * 76..(i + 1) * 76];
            let name = decode_bytes(raw_name, index_encoding, strict_override);
            let lower_name = to_lower_ascii(&name);
            let name_hash = fnv1a_lower_hash(&lower_name);
            // keep offset as u64 (Stand.pac in Seifuku is > 2.41 GB.)
            let offset = read_u32_le(&rec[64..68]) as u64;
            let orig_size = read_u32_le(&rec[68..72]);
            let comp_size = read_u32_le(&rec[72..76]);
            entries.push(PacEntry {
                name,
                lower_name,
                name_hash,
                offset,
                orig_size,
                comp_size,
            });
        }

        Ok(Self {
            file,
            file_path: path_buf,
            file_name,
            comp_type,
            index_encoding,
            entries,
        })
    }

    pub fn read_entry(&self, entry: &PacEntry) -> Result<Vec<u8>> {
        if entry.orig_size == 0 {
            return Ok(Vec::new());
        }
        let mut raw = vec![0u8; entry.comp_size as usize];
        read_exact_at(&self.file, entry.offset, &mut raw)?;

        if entry.comp_size == entry.orig_size || self.comp_type == 0 {
            return Ok(raw);
        }

        let is_zstd_magic = raw.len() >= 4
            && raw[0] == 0x28
            && raw[1] == 0xB5
            && raw[2] == 0x2F
            && raw[3] == 0xFD;

        if self.comp_type == 7 || is_zstd_magic {
            let mut decoder = StreamingDecoder::new(raw.as_slice()).map_err(|e| {
                AssetError::Decompress(entry.name.clone(), format!("zstd init: {e}"))
            })?;
            let mut out = Vec::with_capacity(entry.orig_size as usize);
            decoder.read_to_end(&mut out).map_err(|e| {
                AssetError::Decompress(entry.name.clone(), format!("zstd decode: {e}"))
            })?;
            return Ok(out);
        }

        if self.comp_type == 4
            || self.comp_type == 1
            || self.comp_type == 3
            || self.comp_type == 5
            || self.comp_type == 6
            || (raw.len() >= 2 && raw[0] == 0x78)
        {
            let mut decoder = ZlibDecoder::new(raw.as_slice());
            let mut out = Vec::with_capacity(entry.orig_size as usize);
            if decoder.read_to_end(&mut out).is_ok() && !out.is_empty() {
                return Ok(out);
            }
            // Some NeXAS zlib streams have trailing bytes; fall back to partial read if populated
            if !out.is_empty() {
                return Ok(out);
            }
            return Err(AssetError::Decompress(
                entry.name.clone(),
                "zlib decode failed".into(),
            ));
        }

        Ok(raw)
    }

    /// Stream an archive entry directly to a file on disk without buffering the entire
    /// decompressed payload in memory (essential for 100-250 MB Zstd-compressed movies on Android).
    pub fn stream_entry_to_file(&self, entry: &PacEntry, dst_path: &Path) -> Result<()> {
        use std::io::{BufReader, BufWriter, Seek, SeekFrom, Write};

        let mut src = File::open(&self.file_path)?;
        src.seek(SeekFrom::Start(entry.offset))?;

        let tmp_path = dst_path.with_extension("tmp");
        let dst_file = File::create(&tmp_path)?;
        let mut writer = BufWriter::with_capacity(256 * 1024, dst_file);

        if entry.orig_size == 0 {
            writer.flush()?;
            drop(writer);
            std::fs::rename(&tmp_path, dst_path)?;
            return Ok(());
        }

        if entry.comp_size == entry.orig_size || self.comp_type == 0 {
            let mut limited = src.take(entry.comp_size as u64);
            std::io::copy(&mut limited, &mut writer)?;
            writer.flush()?;
            drop(writer);
            std::fs::rename(&tmp_path, dst_path)?;
            return Ok(());
        }

        // Peek first 4 bytes to verify compression magic
        let mut magic = [0u8; 4];
        let peek_n = entry.comp_size.min(4) as usize;
        read_exact_at(&self.file, entry.offset, &mut magic[..peek_n])?;
        let is_zstd_magic = peek_n == 4
            && magic[0] == 0x28
            && magic[1] == 0xB5
            && magic[2] == 0x2F
            && magic[3] == 0xFD;

        let limited = BufReader::with_capacity(256 * 1024, src.take(entry.comp_size as u64));

        if self.comp_type == 7 || is_zstd_magic {
            let mut decoder = StreamingDecoder::new(limited).map_err(|e| {
                AssetError::Decompress(entry.name.clone(), format!("zstd stream init: {e}"))
            })?;
            std::io::copy(&mut decoder, &mut writer).map_err(|e| {
                AssetError::Decompress(entry.name.clone(), format!("zstd stream decode: {e}"))
            })?;
        } else if self.comp_type == 4
            || self.comp_type == 1
            || self.comp_type == 3
            || self.comp_type == 5
            || self.comp_type == 6
            || (peek_n >= 2 && magic[0] == 0x78)
        {
            let mut decoder = ZlibDecoder::new(limited);
            std::io::copy(&mut decoder, &mut writer).map_err(|e| {
                AssetError::Decompress(entry.name.clone(), format!("zlib stream decode: {e}"))
            })?;
        } else {
            let mut reader = limited;
            std::io::copy(&mut reader, &mut writer)?;
        }

        writer.flush()?;
        drop(writer);
        if dst_path.exists() {
            let _ = std::fs::remove_file(dst_path);
        }
        std::fs::rename(&tmp_path, dst_path)?;
        Ok(())
    }
}
