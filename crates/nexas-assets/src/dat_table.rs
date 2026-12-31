use crate::encoding::{decode_bytes, detect_table_encoding, TextEncoding};
use crate::error::{AssetError, Result};

#[derive(Debug, Clone)]
pub enum DatCell {
    Int(i32),
    Str(String),
}

#[derive(Debug, Clone)]
pub struct DatTable {
    pub col_types: Vec<i32>,
    pub rows: Vec<Vec<DatCell>>,
    pub detected_encoding: TextEncoding,
}

fn read_i32_le(p: &[u8]) -> i32 {
    i32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

impl DatTable {
    pub fn parse(data: &[u8], is_u8: bool, requested: TextEncoding) -> Result<Self> {
        if data.len() < 4 {
            return Err(AssetError::InvalidFormat(
                "DatTable".into(),
                "file < 4 bytes".into(),
            ));
        }
        let mut pos = 0usize;
        let num_cols = read_i32_le(&data[pos..pos + 4]);
        pos += 4;
        if num_cols <= 0 || num_cols > 4096 || data.len() - pos < (num_cols as usize) * 4 {
            return Err(AssetError::InvalidFormat(
                "DatTable".into(),
                format!("invalid column count {num_cols}"),
            ));
        }
        let num_cols = num_cols as usize;
        let mut col_types = Vec::with_capacity(num_cols);
        for _ in 0..num_cols {
            col_types.push(read_i32_le(&data[pos..pos + 4]));
            pos += 4;
        }

        enum RawCell<'a> {
            Int(i32),
            Str(&'a [u8]),
        }

        let mut raw_rows: Vec<Vec<RawCell<'_>>> = Vec::new();
        let mut all_raw_strings: Vec<&[u8]> = Vec::new();

        while pos < data.len() {
            let mut row = Vec::with_capacity(num_cols);
            let mut ok = true;
            for &t in &col_types {
                if t == 2 {
                    if data.len() - pos < 4 {
                        ok = false;
                        break;
                    }
                    row.push(RawCell::Int(read_i32_le(&data[pos..pos + 4])));
                    pos += 4;
                } else if t == 1 || t == 6 {
                    if is_u8 {
                        if data.len() - pos < 4 {
                            ok = false;
                            break;
                        }
                        let len = read_i32_le(&data[pos..pos + 4]);
                        pos += 4;
                        if len < 0 || data.len() - pos < len as usize {
                            ok = false;
                            break;
                        }
                        let sl = &data[pos..pos + len as usize];
                        if !sl.is_empty() {
                            all_raw_strings.push(sl);
                        }
                        row.push(RawCell::Str(sl));
                        pos += len as usize;
                    } else {
                        let start = pos;
                        while pos < data.len() && data[pos] != 0 {
                            pos += 1;
                        }
                        let sl = &data[start..pos];
                        if !sl.is_empty() {
                            all_raw_strings.push(sl);
                        }
                        if pos < data.len() {
                            pos += 1;
                        }
                        row.push(RawCell::Str(sl));
                    }
                } else {
                    if data.len() - pos < 4 {
                        ok = false;
                        break;
                    }
                    row.push(RawCell::Int(read_i32_le(&data[pos..pos + 4])));
                    pos += 4;
                }
            }
            if !ok {
                break;
            }
            raw_rows.push(row);
        }

        let strict_override = requested != TextEncoding::Auto;
        let detected_encoding = detect_table_encoding(&all_raw_strings, requested, is_u8);

        let mut rows = Vec::with_capacity(raw_rows.len());
        for rr in raw_rows {
            let mut row = Vec::with_capacity(num_cols);
            for cell in rr {
                match cell {
                    RawCell::Int(v) => row.push(DatCell::Int(v)),
                    RawCell::Str(sl) => {
                        row.push(DatCell::Str(decode_bytes(sl, detected_encoding, strict_override)))
                    }
                }
            }
            rows.push(row);
        }

        Ok(Self {
            col_types,
            rows,
            detected_encoding,
        })
    }

    pub fn col_count(&self) -> usize {
        self.col_types.len()
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn is_int_col(&self, col: usize) -> bool {
        self.col_types
            .get(col)
            .map(|&t| t != 1 && t != 6)
            .unwrap_or(false)
    }

    pub fn is_string_col(&self, col: usize) -> bool {
        self.col_types
            .get(col)
            .map(|&t| t == 1 || t == 6)
            .unwrap_or(false)
    }

    pub fn get_int(&self, row: usize, col: usize, default: i32) -> i32 {
        match self.rows.get(row).and_then(|r| r.get(col)) {
            Some(DatCell::Int(v)) => *v,
            _ => default,
        }
    }

    pub fn get_string(&self, row: usize, col: usize, default: &str) -> String {
        match self.rows.get(row).and_then(|r| r.get(col)) {
            Some(DatCell::Str(s)) => s.clone(),
            _ => default.to_owned(),
        }
    }
}
