use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::dat_table::DatTable;
use crate::encoding::{strip_extension, strip_path, to_lower_ascii, TextEncoding};
use crate::error::Result;
use crate::pac::PacArchive;

#[derive(Debug, Clone)]
pub struct NamedBytes {
    pub resolved_name: String,
    pub data: Vec<u8>,
}

/// Lightweight handle to a movie asset (loose file or PAC entry) that can be
/// prepared/decompressed asynchronously on a background thread without blocking the UI.
#[derive(Clone)]
pub enum MovieLocator {
    LooseFile {
        resolved_name: String,
        path: PathBuf,
    },
    PacSlice {
        resolved_name: String,
        pac_path: PathBuf,
        offset: u64,
        len: u64,
    },
    PacCompressed {
        resolved_name: String,
        archive: Arc<PacArchive>,
        entry_idx: usize,
    },
}

impl MovieLocator {
    pub fn resolved_name(&self) -> &str {
        match self {
            Self::LooseFile { resolved_name, .. }
            | Self::PacSlice { resolved_name, .. }
            | Self::PacCompressed { resolved_name, .. } => resolved_name,
        }
    }

    /// Uncompressed size in bytes.
    pub fn byte_size(&self) -> u64 {
        match self {
            Self::LooseFile { path, .. } => fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            Self::PacSlice { len, .. } => *len,
            Self::PacCompressed { archive, entry_idx, .. } => {
                archive.entries[*entry_idx].orig_size as u64
            }
        }
    }
}

#[derive(Debug, Clone)]
enum VfsLocation {
    Loose(PathBuf),
    Pac { archive_idx: usize, entry_idx: usize },
}

#[derive(Debug, Clone)]
pub struct GameFolderInfo {
    pub valid: bool,
    pub title: String,
    pub screen_width: i32,
    pub screen_height: i32,
    pub is_utf8: bool,
    pub detected_encoding: TextEncoding,
    pub script_packs: Vec<String>,
    pub pac_count: usize,
    pub total_entries: usize,
}

pub struct NexasVfs {
    root_dir: PathBuf,
    root_name: String,
    requested_encoding: TextEncoding,
    preferred_script_pack: Option<String>,
    archives: Vec<Arc<PacArchive>>,
    index: HashMap<String, VfsLocation>,
    orig_names: HashMap<String, String>,
    available_script_packs: Vec<String>,
    pub uses_u8_format: bool,
}

fn is_ignored_dir(lower: &str) -> bool {
    matches!(
        lower,
        "directx" | "manual" | "savedata" | "save" | "screenshot" | "screenshots" | "マニュアル"
    )
}

impl NexasVfs {
    pub fn open<P: AsRef<Path>>(
        root: P,
        requested_encoding: TextEncoding,
        preferred_script_pack: Option<&str>,
    ) -> Result<Self> {
        let root_dir = root.as_ref().to_path_buf();
        let root_name = root_dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "NeXAS".into());

        let mut vfs = Self {
            root_dir,
            root_name,
            requested_encoding,
            preferred_script_pack: preferred_script_pack
                .filter(|s| !s.trim().is_empty())
                .map(|s| to_lower_ascii(strip_path(s))),
            archives: Vec::new(),
            index: HashMap::new(),
            orig_names: HashMap::new(),
            available_script_packs: Vec::new(),
            uses_u8_format: false,
        };

        vfs.scan_directory()?;
        Ok(vfs)
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn root_dir_name(&self) -> &str {
        &self.root_name
    }

    pub fn encoding(&self) -> TextEncoding {
        self.requested_encoding
    }

    pub fn available_script_packs(&self) -> &[String] {
        &self.available_script_packs
    }

    pub fn pac_count(&self) -> usize {
        self.archives.len()
    }

    pub fn entry_count(&self) -> usize {
        self.index.len()
    }

    fn insert_if_absent(&mut self, orig_name: String, loc: VfsLocation) {
        let key = to_lower_ascii(strip_path(&orig_name));
        if key.ends_with(".datu8") || key.ends_with(".binu8") {
            self.uses_u8_format = true;
        }
        if !self.index.contains_key(&key) {
            self.index.insert(key.clone(), loc);
            self.orig_names.insert(key, strip_path(&orig_name).to_owned());
        }
    }

    fn scan_directory(&mut self) -> Result<()> {
        let mut root_pacs: HashMap<String, PathBuf> = HashMap::new();
        let mut loose_files: Vec<(String, PathBuf)> = Vec::new();

        self.collect_dir(&self.root_dir.clone(), 0, &mut root_pacs, &mut loose_files);

        // Identify all Script*.pac variants for multi-language patch switching
        let mut spacks: Vec<String> = root_pacs
            .values()
            .filter_map(|p| {
                let name = p.file_name()?.to_string_lossy().into_owned();
                let low = to_lower_ascii(&name);
                if low.starts_with("script") && low.ends_with(".pac") {
                    Some(name)
                } else {
                    None
                }
            })
            .collect();
        spacks.sort();
        self.available_script_packs = spacks;

        // 1. Loose files have highest priority (override PAC archives, matching native NeXAS)
        for (name, path) in loose_files {
            self.insert_if_absent(name, VfsLocation::Loose(path));
        }

        // 2. Discover PackList.dat / PackList.datu8 priority order (bootstrap from Config.pac / Update*.pac first.)
        let pack_order = self.discover_pack_order(&root_pacs);

        // Build final ordered archive list:
        //   preferred_script_pack (if requested) -> PackList order -> remaining PACs (Update* first)
        let mut ordered_keys: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        if let Some(pref) = &self.preferred_script_pack {
            let pref_pac = if pref.ends_with(".pac") {
                pref.clone()
            } else {
                format!("{pref}.pac")
            };
            if root_pacs.contains_key(&pref_pac) && seen.insert(pref_pac.clone()) {
                ordered_keys.push(pref_pac);
            }
        }

        for p in pack_order {
            let low = to_lower_ascii(&p);
            let pac_key = if low.ends_with(".pac") {
                low
            } else {
                format!("{low}.pac")
            };
            if root_pacs.contains_key(&pac_key) && seen.insert(pac_key.clone()) {
                ordered_keys.push(pac_key);
            }
        }

        // Add any remaining PACs (putting Update* archives before normal ones, higher numbers first)
        let mut remaining: Vec<String> = root_pacs
            .keys()
            .filter(|k| !seen.contains(*k))
            .cloned()
            .collect();
        remaining.sort_by(|a, b| {
            let au = a.starts_with("update");
            let bu = b.starts_with("update");
            match (au, bu) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                (true, true) => b.cmp(a), // Update8 > Update3 > Update2 > Update
                (false, false) => a.cmp(b),
            }
        });
        for k in remaining {
            if seen.insert(k.clone()) {
                ordered_keys.push(k);
            }
        }

        // 3. Open archives in strict priority order and index entries
        for key in ordered_keys {
            if let Some(path) = root_pacs.get(&key) {
                match PacArchive::open(path, self.requested_encoding) {
                    Ok(arc) => {
                        let arc_idx = self.archives.len();
                        let arc = Arc::new(arc);
                        for (ei, entry) in arc.entries.iter().enumerate() {
                            self.insert_if_absent(
                                entry.name.clone(),
                                VfsLocation::Pac {
                                    archive_idx: arc_idx,
                                    entry_idx: ei,
                                },
                            );
                        }
                        self.archives.push(arc);
                    }
                    Err(e) => {
                        log::warn!("Skipping PAC {}: {e}", path.display());
                    }
                }
            }
        }

        Ok(())
    }

    fn collect_dir(
        &self,
        dir: &Path,
        depth: usize,
        root_pacs: &mut HashMap<String, PathBuf>,
        loose_files: &mut Vec<(String, PathBuf)>,
    ) {
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let fname = entry.file_name().to_string_lossy().into_owned();
            let low = to_lower_ascii(&fname);
            if path.is_dir() {
                if depth < 2 && !is_ignored_dir(&low) {
                    self.collect_dir(&path, depth + 1, root_pacs, loose_files);
                }
            } else if path.is_file() {
                if depth == 0 && low.ends_with(".pac") {
                    root_pacs.insert(low, path);
                } else if !low.ends_with(".exe")
                    && !low.ends_with(".dll")
                    && !low.ends_with(".pac")
                    && !low.ends_with(".lnk")
                {
                    loose_files.push((fname, path));
                }
            }
        }
    }

    fn discover_pack_order(&self, root_pacs: &HashMap<String, PathBuf>) -> Vec<String> {
        // First check loose PackList.datu8 / PackList.dat, then Config.pac / Update*.pac
        let try_parse = |bytes: &[u8], is_u8: bool| -> Option<Vec<String>> {
            let tab = DatTable::parse(bytes, is_u8, self.requested_encoding).ok()?;
            let mut out = Vec::new();
            for r in 0..tab.row_count() {
                let name = tab.get_string(r, 0, "").trim().to_owned();
                if !name.is_empty() {
                    out.push(name);
                }
            }
            if out.is_empty() {
                None
            } else {
                Some(out)
            }
        };

        for cand in ["packlist.datu8", "packlist.dat"] {
            if let Some(VfsLocation::Loose(p)) = self.index.get(cand) {
                if let Ok(bytes) = fs::read(p) {
                    if let Some(list) = try_parse(&bytes, cand.ends_with(".datu8")) {
                        return list;
                    }
                }
            }
        }

        // Check Update*.pac (highest first) then Config.pac
        let mut bootstrap: Vec<(&String, &PathBuf)> = root_pacs
            .iter()
            .filter(|(k, _)| k.starts_with("update") || *k == "config.pac")
            .collect();
        bootstrap.sort_by(|(a, _), (b, _)| {
            let au = a.starts_with("update");
            let bu = b.starts_with("update");
            match (au, bu) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                (true, true) => b.cmp(a),
                (false, false) => a.cmp(b),
            }
        });

        for (_, p) in bootstrap {
            if let Ok(arc) = PacArchive::open(p, self.requested_encoding) {
                for entry in &arc.entries {
                    if entry.lower_name == "packlist.datu8" || entry.lower_name == "packlist.dat" {
                        if let Ok(bytes) = arc.read_entry(entry) {
                            if let Some(list) =
                                try_parse(&bytes, entry.lower_name.ends_with(".datu8"))
                            {
                                return list;
                            }
                        }
                    }
                }
            }
        }

        Vec::new()
    }

    pub fn exists(&self, name: &str) -> bool {
        let key = to_lower_ascii(strip_path(name));
        self.index.contains_key(&key)
    }

    pub fn file_size(&self, name: &str) -> Option<u64> {
        let key = to_lower_ascii(strip_path(name));
        match self.index.get(&key)? {
            VfsLocation::Loose(p) => fs::metadata(p).ok().map(|m| m.len()),
            VfsLocation::Pac {
                archive_idx,
                entry_idx,
            } => Some(self.archives[*archive_idx].entries[*entry_idx].orig_size as u64),
        }
    }

    pub fn read_exact(&self, name: &str) -> Option<NamedBytes> {
        let key = to_lower_ascii(strip_path(name));
        let loc = self.index.get(&key)?;
        let resolved_name = self
            .orig_names
            .get(&key)
            .cloned()
            .unwrap_or_else(|| strip_path(name).to_owned());
        let data = match loc {
            VfsLocation::Loose(path) => fs::read(path).ok()?,
            VfsLocation::Pac {
                archive_idx,
                entry_idx,
            } => {
                let arc = &self.archives[*archive_idx];
                arc.read_entry(&arc.entries[*entry_idx]).ok()?
            }
        };
        Some(NamedBytes {
            resolved_name,
            data,
        })
    }

    pub fn read_with_exts(&self, base_name: &str, exts: &[&str]) -> Option<NamedBytes> {
        let trimmed = strip_path(base_name.trim());
        if trimmed.is_empty() {
            return None;
        }
        if let Some(res) = self.read_exact(trimmed) {
            return Some(res);
        }
        let stem = strip_extension(trimmed);
        for ext in exts {
            let cand = format!("{stem}{ext}");
            if let Some(res) = self.read_exact(&cand) {
                return Some(res);
            }
        }
        None
    }

    pub fn read_config(&self, name: &str) -> Option<NamedBytes> {
        self.read_with_exts(name, &[".datu8", ".dat"])
    }

    pub fn read_script(&self, name: &str) -> Option<NamedBytes> {
        self.read_with_exts(name, &[".binu8", ".bin"])
    }

    pub fn read_spm(&self, name: &str) -> Option<NamedBytes> {
        self.read_with_exts(name, &[".spm"])
    }

    pub fn read_image(&self, name: &str) -> Option<NamedBytes> {
        self.read_with_exts(name, &[".png", ".bmp", ".jpg", ".jpeg", ".tga"])
    }

    pub fn read_audio(&self, name: &str) -> Option<NamedBytes> {
        self.read_with_exts(name, &[".ogg", ".wav"])
    }

    pub fn read_rule(&self, name: &str) -> Option<NamedBytes> {
        self.read_with_exts(name, &[".fil", ".png", ".bmp"])
    }

    /// Resolve a movie asset by name (loose file in root/Movie/ or entry inside Movie.pac / any PAC)
    /// without eagerly reading or decompressing 100+ MB files on the caller's thread.
    pub fn locate_movie(&self, name: &str) -> Option<MovieLocator> {
        let trimmed = strip_path(name.trim());
        if trimmed.is_empty() {
            return None;
        }
        let stem = strip_extension(trimmed);
        let mut candidates = Vec::with_capacity(11);
        candidates.push(to_lower_ascii(trimmed));
        for ext in [
            ".wmv", ".mpg", ".mpeg", ".dat", ".mp4", ".ogv", ".webm", ".avi", ".mov", ".nmv",
        ] {
            candidates.push(to_lower_ascii(&format!("{stem}{ext}")));
        }
        for key in candidates {
            if let Some(loc) = self.index.get(&key) {
                let resolved_name = self
                    .orig_names
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| key.clone());
                return Some(match loc {
                    VfsLocation::Loose(path) => MovieLocator::LooseFile {
                        resolved_name,
                        path: path.clone(),
                    },
                    VfsLocation::Pac {
                        archive_idx,
                        entry_idx,
                    } => {
                        let arc = &self.archives[*archive_idx];
                        let ent = &arc.entries[*entry_idx];
                        if arc.comp_type == 0 || ent.comp_size == ent.orig_size {
                            MovieLocator::PacSlice {
                                resolved_name,
                                pac_path: arc.file_path.clone(),
                                offset: ent.offset,
                                len: ent.orig_size as u64,
                            }
                        } else {
                            MovieLocator::PacCompressed {
                                resolved_name,
                                archive: Arc::clone(arc),
                                entry_idx: *entry_idx,
                            }
                        }
                    }
                });
            }
        }
        None
    }

    pub fn list_all_scripts(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .orig_names
            .iter()
            .filter_map(|(low, orig)| {
                if (low.ends_with(".bin") || low.ends_with(".binu8")) && !low.starts_with("__") {
                    Some(orig.clone())
                } else {
                    None
                }
            })
            .collect();
        out.sort();
        out
    }

    pub fn list_files_with_ext(&self, ext_lower: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .orig_names
            .iter()
            .filter_map(|(low, orig)| {
                if low.ends_with(ext_lower) {
                    Some(orig.clone())
                } else {
                    None
                }
            })
            .collect();
        out.sort();
        out
    }
}
