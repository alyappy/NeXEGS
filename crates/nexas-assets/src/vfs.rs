use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::dat_table::DatTable;
use crate::encoding::{strip_extension, strip_path, to_lower_ascii, TextEncoding};
use crate::error::Result;
use crate::pac::PacArchive;

/// Native NeXAS `ScriptLanguageType` constants (`Script/script.h`).
pub const LANGUAGE_NONE: i32 = 0;
pub const LANGUAGE_JP: i32 = 1;
pub const LANGUAGE_EN: i32 = 2;
pub const LANGUAGE_CN_CN: i32 = 3;
pub const LANGUAGE_CN_TW: i32 = 4;

/// Official fallback pack mount order from `Config/packlist.txt`.
const DEFAULT_PACK_ORDER: &[&str] = &[
    "Update8",
    "Update7",
    "Update6",
    "Update5",
    "Update4",
    "Update3",
    "Update2",
    "Update",
    "Config",
    "System",
    "Script",
    "Voice",
    "Stand",
    "Face",
    "Thumbnail",
    "Bgm",
    "Visual",
    "Se",
    "Movie",
];

/// Additional legacy archive names used by 2005–2012 NeXAS titles before `PackList.dat` existed.
const LEGACY_EXTRA_PACKS: &[&str] = &["Grp", "Data", "Rule"];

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
            Self::PacCompressed {
                archive, entry_idx, ..
            } => archive.entries[*entry_idx].orig_size as u64,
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
    pub pac_count: usize,
    pub total_entries: usize,
}

pub struct NexasVfs {
    root_dir: PathBuf,
    root_name: String,
    requested_encoding: TextEncoding,
    ui_language: i32,
    exe_files: Vec<PathBuf>,
    archives: Vec<Arc<PacArchive>>,
    index: HashMap<String, VfsLocation>,
    orig_names: HashMap<String, String>,
    pub uses_u8_format: bool,
}

fn is_non_game_exe(stem_low: &str) -> bool {
    matches!(
        stem_low,
        "unins000"
            | "uninstall"
            | "uninstaller"
            | "setup"
            | "autoupdate"
            | "filecheck"
            | "filechk"
            | "startuptool"
            | "launcher"
            | "dxsetup"
            | "vcredist_x86"
            | "vcredist_x64"
            | "unitycrashhandler32"
            | "unitycrashhandler64"
    )
}

fn is_standard_non_config_pack(stem_low: &str) -> bool {
    stem_low.starts_with("update")
        || matches!(
            stem_low,
            "config"
                | "system"
                | "script"
                | "voice"
                | "stand"
                | "face"
                | "thumbnail"
                | "bgm"
                | "visual"
                | "se"
                | "movie"
                | "language"
                | "grp"
                | "data"
                | "rule"
                | "steam"
        )
        || stem_low.ends_with("-en")
        || stem_low.ends_with("-cn")
        || stem_low.ends_with("-tw")
}

fn lang_pack_suffixes(ui_language: i32) -> &'static [&'static str] {
    match ui_language {
        LANGUAGE_EN => &["-en"],
        LANGUAGE_CN_CN => &["-cn", "-chs", "-sc"],
        LANGUAGE_CN_TW => &["-tw", "-cht", "-tc"],
        _ => &[],
    }
}

impl NexasVfs {
    pub fn open<P: AsRef<Path>>(root: P, requested_encoding: TextEncoding) -> Result<Self> {
        Self::open_with_language(root, requested_encoding, LANGUAGE_JP)
    }

    pub fn open_with_language<P: AsRef<Path>>(
        root: P,
        requested_encoding: TextEncoding,
        ui_language: i32,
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
            ui_language: if ui_language <= 0 {
                LANGUAGE_JP
            } else {
                ui_language
            },
            exe_files: Vec::new(),
            archives: Vec::new(),
            index: HashMap::new(),
            orig_names: HashMap::new(),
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

    pub fn ui_language(&self) -> i32 {
        self.ui_language
    }

    pub fn exe_files(&self) -> &[PathBuf] {
        &self.exe_files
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
            self.orig_names
                .insert(key, strip_path(&orig_name).to_owned());
        }
    }

    fn mount_pack_dir(&mut self, dir: &Path, depth: usize) {
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let fname = entry.file_name().to_string_lossy().into_owned();
            let low = to_lower_ascii(&fname);
            if path.is_dir() {
                if depth < 2 {
                    self.mount_pack_dir(&path, depth + 1);
                }
            } else if path.is_file()
                && !low.ends_with(".exe")
                && !low.ends_with(".dll")
                && !low.ends_with(".pac")
                && !low.ends_with(".lnk")
                && !low.ends_with(".pdb")
            {
                self.insert_if_absent(fname, VfsLocation::Loose(path));
            }
        }
    }

    fn mount_pac_file(&mut self, path: &Path, mounted_pacs: &mut HashSet<PathBuf>) {
        let key_path = path.to_path_buf();
        if !mounted_pacs.insert(key_path) {
            return;
        }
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

    fn scan_directory(&mut self) -> Result<()> {
        let mut root_pacs: HashMap<String, PathBuf> = HashMap::new();
        let mut root_dirs: HashMap<String, PathBuf> = HashMap::new();
        let mut root_loose_files: Vec<(String, PathBuf)> = Vec::new();
        let mut exe_stems: Vec<String> = Vec::new();

        if let Ok(rd) = fs::read_dir(&self.root_dir) {
            let mut entries: Vec<_> = rd.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                let fname = entry.file_name().to_string_lossy().into_owned();
                let low = to_lower_ascii(&fname);
                if path.is_dir() {
                    root_dirs.insert(low, path);
                } else if path.is_file() {
                    if low.ends_with(".pac") {
                        root_pacs.insert(low, path);
                    } else if low.ends_with(".exe") {
                        let stem = to_lower_ascii(strip_extension(&fname));
                        if !stem.is_empty() && !is_non_game_exe(&stem) {
                            exe_stems.push(stem);
                            self.exe_files.push(path);
                        }
                    } else if low.ends_with(".log") {
                        // Some unpacked development dumps store the unpacked PE image next to the
                        // DRM-wrapped .exe with a .log extension; peek 2 bytes for MZ magic.
                        let mut mz = [0u8; 2];
                        if fs::File::open(&path)
                            .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut mz))
                            .is_ok()
                            && &mz == b"MZ"
                        {
                            self.exe_files.push(path);
                        }
                    } else if !low.ends_with(".dll")
                        && !low.ends_with(".lnk")
                        && !low.ends_with(".pdb")
                    {
                        root_loose_files.push((fname, path));
                    }
                }
            }
        }

        // Discover PackList.dat / PackList.datu8 priority order strictly per Config/packlist.txt.
        let discovered_order =
            self.discover_pack_order(&root_dirs, &root_pacs, &exe_stems, &root_loose_files);
        let has_explicit_packlist = !discovered_order.is_empty();
        let pack_order: Vec<String> = if has_explicit_packlist {
            discovered_order
        } else {
            let mut fallback: Vec<String> =
                DEFAULT_PACK_ORDER.iter().map(|s| (*s).to_owned()).collect();
            for &legacy in LEGACY_EXTRA_PACKS {
                let low = to_lower_ascii(legacy);
                if root_dirs.contains_key(&low) || root_pacs.contains_key(&format!("{low}.pac")) {
                    fallback.push(legacy.to_owned());
                }
            }
            fallback
        };

        let mut mounted_pacs: HashSet<PathBuf> = HashSet::new();
        let mut mounted_dirs: HashSet<String> = HashSet::new();
        let suffixes = lang_pack_suffixes(self.ui_language);

        // Mount ONLY packs declared in PackList in exact row priority order.
        // For each pack row: optional <Pack>-<lang> overlay -> <Pack>/ folder -> <Pack>.pac archive.
        for pack_raw in &pack_order {
            let base = to_lower_ascii(strip_extension(pack_raw.trim()));
            if base.is_empty() {
                continue;
            }

            // 1. Official multi-language pack overlay (<Pack>-en, <Pack>-cn, <Pack>-tw) when active
            for sfx in suffixes {
                let lang_key = format!("{base}{sfx}");
                if let Some(dpath) = root_dirs.get(&lang_key) {
                    if mounted_dirs.insert(lang_key.clone()) {
                        self.mount_pack_dir(dpath, 0);
                    }
                }
                if let Some(ppath) = root_pacs.get(&format!("{lang_key}.pac")) {
                    self.mount_pac_file(ppath, &mut mounted_pacs);
                }
            }

            // 2. Official loose pack directory (<GameDir>/<Pack>/)
            if let Some(dpath) = root_dirs.get(&base) {
                if mounted_dirs.insert(base.clone()) {
                    self.mount_pack_dir(dpath, 0);
                }
            }

            // 3. Config/packlist.txt rule: "Config" switches to <ExeName>.pac when present
            if base == "config" {
                for stem in &exe_stems {
                    if !is_standard_non_config_pack(stem) {
                        if let Some(ppath) = root_pacs.get(&format!("{stem}.pac")) {
                            self.mount_pac_file(ppath, &mut mounted_pacs);
                        }
                    }
                }
            }

            // 4. Official pack archive (<GameDir>/<Pack>.pac)
            if let Some(ppath) = root_pacs.get(&format!("{base}.pac")) {
                self.mount_pac_file(ppath, &mut mounted_pacs);
            }
        }

        // Mount official Language/ directory and Language.pac for .lngt string tables (2022+ NeXAS).
        if let Some(ldir) = root_dirs.get("language") {
            if mounted_dirs.insert("language".into()) {
                self.mount_pack_dir(ldir, 0);
            }
        }
        if let Some(lpac) = root_pacs.get("language.pac") {
            self.mount_pac_file(lpac, &mut mounted_pacs);
        }

        // Depth-0 loose files directly in <GameDir> (supports flat unpacked test directories
        // without indexing unlisted backup subfolders like scriptj/, Configj/, or romfs/).
        for (fname, path) in root_loose_files {
            self.insert_if_absent(fname, VfsLocation::Loose(path));
        }

        Ok(())
    }

    fn discover_pack_order(
        &self,
        root_dirs: &HashMap<String, PathBuf>,
        root_pacs: &HashMap<String, PathBuf>,
        exe_stems: &[String],
        root_loose_files: &[(String, PathBuf)],
    ) -> Vec<String> {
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

        let check_dir_for_packlist = |dir: &Path| -> Option<Vec<String>> {
            let Ok(rd) = fs::read_dir(dir) else {
                return None;
            };
            let mut found_u8 = None;
            let mut found_dat = None;
            for ent in rd.flatten() {
                let low = to_lower_ascii(&ent.file_name().to_string_lossy());
                if low == "packlist.datu8" {
                    found_u8 = Some(ent.path());
                } else if low == "packlist.dat" {
                    found_dat = Some(ent.path());
                }
            }
            if let Some(p) = found_u8 {
                if let Ok(b) = fs::read(p) {
                    if let Some(list) = try_parse(&b, true) {
                        return Some(list);
                    }
                }
            }
            if let Some(p) = found_dat {
                if let Ok(b) = fs::read(p) {
                    if let Some(list) = try_parse(&b, false) {
                        return Some(list);
                    }
                }
            }
            None
        };

        let check_pac_for_packlist = |pac_path: &Path| -> Option<Vec<String>> {
            let arc = PacArchive::open(pac_path, self.requested_encoding).ok()?;
            for target in ["packlist.datu8", "packlist.dat"] {
                if let Some(ent) = arc.entries.iter().find(|e| e.lower_name == target) {
                    if let Ok(bytes) = arc.read_entry(ent) {
                        if let Some(list) = try_parse(&bytes, target.ends_with(".datu8")) {
                            return Some(list);
                        }
                    }
                }
            }
            None
        };

        // 1. Update8 .. Update (loose folder then .pac, highest update number first)
        for upd in [
            "update8", "update7", "update6", "update5", "update4", "update3", "update2", "update",
        ] {
            if let Some(d) = root_dirs.get(upd) {
                if let Some(list) = check_dir_for_packlist(d) {
                    return list;
                }
            }
            if let Some(p) = root_pacs.get(&format!("{upd}.pac")) {
                if let Some(list) = check_pac_for_packlist(p) {
                    return list;
                }
            }
        }

        // 2. Config/ loose folder, <ExeStem>.pac alias, and Config.pac
        if let Some(d) = root_dirs.get("config") {
            if let Some(list) = check_dir_for_packlist(d) {
                return list;
            }
        }
        for stem in exe_stems {
            if !is_standard_non_config_pack(stem) {
                if let Some(p) = root_pacs.get(&format!("{stem}.pac")) {
                    if let Some(list) = check_pac_for_packlist(p) {
                        return list;
                    }
                }
            }
        }
        if let Some(p) = root_pacs.get("config.pac") {
            if let Some(list) = check_pac_for_packlist(p) {
                return list;
            }
        }

        // 3. Direct depth-0 PackList.datu8 / PackList.dat
        for target in ["packlist.datu8", "packlist.dat"] {
            if let Some((_, p)) = root_loose_files
                .iter()
                .find(|(n, _)| to_lower_ascii(n) == target)
            {
                if let Ok(b) = fs::read(p) {
                    if let Some(list) = try_parse(&b, target.ends_with(".datu8")) {
                        return list;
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

    /// Resolve a movie asset by name (loose file in Movie/ or entry inside Movie.pac / any mounted PAC)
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
