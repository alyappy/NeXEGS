use std::collections::HashMap;

use nexas_assets::{decode_bytes, detect_table_encoding, AssetError, Result, TextEncoding};

#[derive(Debug, Clone, Default)]
pub struct BankDef {
    pub bank_no: i32,
    pub entry_pc: i32,
    pub param_var_slots: [i32; 8],
    pub defaults: [i32; 8],
}

#[derive(Debug, Clone, Default)]
pub struct ScriptModule {
    /// Pairs of (op, arg) for initialization code
    pub init_code: Vec<i32>,
    /// Pairs of (op, arg) for main bytecode
    pub code: Vec<i32>,
    pub strs: Vec<String>,
    pub int_var_names: Vec<String>,
    pub str_var_names: Vec<String>,
    pub banks: HashMap<i32, BankDef>,
}

impl ScriptModule {
    pub fn instruction_count(&self) -> usize {
        self.code.len() / 2
    }

    pub fn get_str(&self, idx: i32) -> &str {
        if idx >= 0 {
            self.strs.get(idx as usize).map(String::as_str).unwrap_or("")
        } else {
            ""
        }
    }

    pub fn bank_entry_pc(&self, bank_no: i32) -> Option<usize> {
        if let Some(bd) = self.banks.get(&bank_no) {
            if bd.entry_pc >= 0 && (bd.entry_pc as usize) * 2 < self.code.len() {
                return Some(bd.entry_pc as usize);
            }
        }
        for i in (0..self.code.len().saturating_sub(1)).step_by(2) {
            if self.code[i] == 27 && self.code[i + 1] == bank_no {
                return Some(i / 2);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Default)]
pub struct NexasScript {
    pub name: String,
    pub format_version: String,
    pub detected_encoding: TextEncoding,
    pub main: ScriptModule,
    pub user_funcs: HashMap<i32, ScriptModule>,
}

fn read_i32_le(p: &[u8]) -> i32 {
    i32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

fn detect_header(data: &[u8]) -> (usize, bool, &'static str) {
    if data.len() >= 21 && read_i32_le(&data[0..4]) == 9 && &data[4..13] == b"VER-1.00\0" {
        return (21, true, "u8");
    }
    if data.len() >= 17 && &data[0..9] == b"VER-1.00\0" {
        return (17, false, "ver100");
    }
    (0, false, "legacy")
}

fn read_raw_str_tab<'a>(
    data: &'a [u8],
    pos: &mut usize,
    is_u8: bool,
    collector: &mut Vec<&'a [u8]>,
) -> Option<Vec<&'a [u8]>> {
    if data.len() - *pos < 4 {
        return None;
    }
    let count = read_i32_le(&data[*pos..*pos + 4]);
    *pos += 4;
    if !(0..=200_000).contains(&count) {
        return None;
    }
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let sl = if is_u8 {
            if data.len() - *pos < 4 {
                return None;
            }
            let len = read_i32_le(&data[*pos..*pos + 4]);
            *pos += 4;
            if len < 0 || data.len() - *pos < len as usize {
                return None;
            }
            let s = &data[*pos..*pos + len as usize];
            *pos += len as usize;
            s
        } else {
            let start = *pos;
            while *pos < data.len() && data[*pos] != 0 {
                *pos += 1;
            }
            let s = &data[start..*pos];
            if *pos < data.len() {
                *pos += 1;
            }
            s
        };
        if !sl.is_empty() {
            collector.push(sl);
        }
        out.push(sl);
    }
    Some(out)
}

fn skip_str_tab(data: &[u8], pos: &mut usize, is_u8: bool) -> bool {
    if data.len() - *pos < 4 {
        return false;
    }
    let count = read_i32_le(&data[*pos..*pos + 4]);
    *pos += 4;
    if !(0..=200_000).contains(&count) {
        return false;
    }
    for _ in 0..count {
        if is_u8 {
            if data.len() - *pos < 4 {
                return false;
            }
            let len = read_i32_le(&data[*pos..*pos + 4]);
            *pos += 4;
            if len < 0 || data.len() - *pos < len as usize {
                return false;
            }
            *pos += len as usize;
        } else {
            while *pos < data.len() && data[*pos] != 0 {
                *pos += 1;
            }
            if *pos < data.len() {
                *pos += 1;
            }
        }
    }
    true
}

struct RawModule<'a> {
    init_code: Vec<i32>,
    code: Vec<i32>,
    raw_strs: Vec<&'a [u8]>,
    raw_int_vars: Vec<&'a [u8]>,
    raw_str_vars: Vec<&'a [u8]>,
    banks: HashMap<i32, BankDef>,
}

fn read_raw_module<'a>(
    data: &'a [u8],
    pos: &mut usize,
    is_u8: bool,
    all_raw: &mut Vec<&'a [u8]>,
) -> Option<RawModule<'a>> {
    if data.len() - *pos < 4 {
        return None;
    }
    let n_init = read_i32_le(&data[*pos..*pos + 4]);
    *pos += 4;
    if n_init < 0 || data.len() - *pos < (n_init as usize) * 8 {
        return None;
    }
    let mut init_code = Vec::with_capacity((n_init as usize) * 2);
    for _ in 0..(n_init as usize) * 2 {
        init_code.push(read_i32_le(&data[*pos..*pos + 4]));
        *pos += 4;
    }

    if data.len() - *pos < 4 {
        return None;
    }
    let n_code = read_i32_le(&data[*pos..*pos + 4]);
    *pos += 4;
    if n_code < 0 || data.len() - *pos < (n_code as usize) * 8 {
        return None;
    }
    let mut code = Vec::with_capacity((n_code as usize) * 2);
    let mut bank_entry_pcs: HashMap<i32, i32> = HashMap::new();
    for i in 0..n_code {
        let op = read_i32_le(&data[*pos..*pos + 4]);
        let arg = read_i32_le(&data[*pos + 4..*pos + 8]);
        *pos += 8;
        code.push(op);
        code.push(arg);
        if op == 27 {
            bank_entry_pcs.entry(arg).or_insert(i);
        }
    }

    let raw_strs = read_raw_str_tab(data, pos, is_u8, all_raw)?;
    let raw_int_vars = read_raw_str_tab(data, pos, is_u8, all_raw)?;
    let raw_str_vars = read_raw_str_tab(data, pos, is_u8, all_raw)?;

    if data.len() - *pos < 4 {
        return None;
    }
    let bcnt = read_i32_le(&data[*pos..*pos + 4]);
    *pos += 4;
    if bcnt < 0 || data.len() - *pos < (bcnt as usize) * 68 {
        return None;
    }
    let mut banks = HashMap::with_capacity(bcnt as usize);
    for _ in 0..bcnt {
        let bank_no = read_i32_le(&data[*pos..*pos + 4]);
        *pos += 4;
        let mut param_var_slots = [0i32; 8];
        for slot in &mut param_var_slots {
            *slot = read_i32_le(&data[*pos..*pos + 4]);
            *pos += 4;
        }
        let mut defaults = [0i32; 8];
        for def in &mut defaults {
            *def = read_i32_le(&data[*pos..*pos + 4]);
            *pos += 4;
        }
        let entry_pc = *bank_entry_pcs.get(&bank_no).unwrap_or(&0);
        banks.insert(
            bank_no,
            BankDef {
                bank_no,
                entry_pc,
                param_var_slots,
                defaults,
            },
        );
    }

    Some(RawModule {
        init_code,
        code,
        raw_strs,
        raw_int_vars,
        raw_str_vars,
        banks,
    })
}

fn materialize(raw: RawModule<'_>, enc: TextEncoding, strict_override: bool) -> ScriptModule {
    ScriptModule {
        init_code: raw.init_code,
        code: raw.code,
        strs: raw
            .raw_strs
            .into_iter()
            .map(|s| decode_bytes(s, enc, strict_override))
            .collect(),
        int_var_names: raw
            .raw_int_vars
            .into_iter()
            .map(|s| decode_bytes(s, enc, strict_override))
            .collect(),
        str_var_names: raw
            .raw_str_vars
            .into_iter()
            .map(|s| decode_bytes(s, enc, strict_override))
            .collect(),
        banks: raw.banks,
    }
}

impl NexasScript {
    /// Normalize legacy NeXAS VM opcodes (`vm_opcode_count <= 67`) into the canonical 74-opcode ISA.
    /// Modern 69/73/74-opcode scripts are untouched (zero-cost no-op).
    pub fn normalize_legacy_opcodes(&mut self, vm_opcode_count: usize) {
        if vm_opcode_count >= 69 {
            return;
        }
        Self::normalize_module_opcodes(&mut self.main, vm_opcode_count);
        for uf in self.user_funcs.values_mut() {
            Self::normalize_module_opcodes(uf, vm_opcode_count);
        }
    }

    fn normalize_module_opcodes(mod_: &mut ScriptModule, vm_opcode_count: usize) {
        Self::normalize_code_slice(&mut mod_.init_code, vm_opcode_count);
        Self::normalize_code_slice(&mut mod_.code, vm_opcode_count);
    }

    fn normalize_code_slice(code: &mut [i32], vm_opcode_count: usize) {
        if vm_opcode_count == 67 {
            // 67-opcode VM omitted op 47 (ShrUnsigned) and op 58 (ShrUnsignedVar),
            // shifting IntToStr..StrToInt from 63..68 down to 61..66.
            for chunk in code.chunks_exact_mut(2) {
                let op = chunk[0];
                if (47..=56).contains(&op) {
                    chunk[0] = op + 1;
                } else if (61..=66).contains(&op) {
                    chunk[0] = op + 2;
                }
            }
            return;
        }
        if vm_opcode_count <= 60 {
            // 60-opcode legacy VM uses label-based control flow (op 30..33 label defs, op 1/2/3/36..42 jumps)
            // and shifts IntToStr..Return to 57..59. Collect label positions first.
            let mut label_pcs: HashMap<i32, i32> = HashMap::new();
            for (pc, chunk) in code.chunks_exact(2).enumerate() {
                if matches!(chunk[0], 30..=33) {
                    label_pcs.entry(chunk[1]).or_insert(pc as i32);
                }
            }
            for chunk in code.chunks_exact_mut(2) {
                let op = chunk[0];
                let arg = chunk[1];
                match op {
                    1 => {
                        if let Some(&target_pc) = label_pcs.get(&arg) {
                            chunk[0] = 65;
                            chunk[1] = target_pc;
                        }
                    }
                    2 => {
                        if let Some(&target_pc) = label_pcs.get(&arg) {
                            chunk[0] = 66;
                            chunk[1] = target_pc;
                        }
                    }
                    3 => {
                        if let Some(&target_pc) = label_pcs.get(&arg) {
                            chunk[0] = 67;
                            chunk[1] = target_pc;
                        }
                    }
                    57 => chunk[0] = 63,
                    58 => chunk[0] = 64,
                    59 => chunk[0] = 68,
                    _ => {}
                }
            }
        }
    }

    pub fn parse(name: &str, data: &[u8], requested_enc: TextEncoding) -> Result<Self> {
        if data.len() < 16 {
            return Err(AssetError::InvalidFormat(
                name.into(),
                "script < 16 bytes".into(),
            ));
        }
        let (mut pos, is_u8, ver) = detect_header(data);
        let mut all_raw = Vec::new();
        let raw_main = read_raw_module(data, &mut pos, is_u8, &mut all_raw).ok_or_else(|| {
            AssetError::InvalidFormat(name.into(), "failed to parse main module".into())
        })?;

        let mut raw_ufs = Vec::new();
        while pos < data.len() {
            if data.len() - pos == 8
                && read_i32_le(&data[pos..pos + 4]) == 0
                && read_i32_le(&data[pos + 4..pos + 8]) == 0
            {
                break;
            }
            if data.len() - pos < 4 {
                break;
            }
            let fid = read_i32_le(&data[pos..pos + 4]);
            pos += 4;
            let Some(uf) = read_raw_module(data, &mut pos, is_u8, &mut all_raw) else {
                break;
            };
            raw_ufs.push((fid, uf));
        }

        let strict_override = requested_enc != TextEncoding::Auto;
        let detected_encoding = detect_table_encoding(&all_raw, requested_enc, is_u8);
        let main = materialize(raw_main, detected_encoding, strict_override);
        let mut user_funcs = HashMap::with_capacity(raw_ufs.len());
        for (fid, uf) in raw_ufs {
            user_funcs.insert(fid, materialize(uf, detected_encoding, strict_override));
        }

        Ok(Self {
            name: name.to_owned(),
            format_version: ver.to_owned(),
            detected_encoding,
            main,
            user_funcs,
        })
    }

    pub fn parse_global(
        data: &[u8],
        is_u8: bool,
        requested_enc: TextEncoding,
    ) -> Result<ScriptModule> {
        if data.len() < 8 {
            return Err(AssetError::InvalidFormat(
                "__global".into(),
                "file < 8 bytes".into(),
            ));
        }
        let mut pos = 0usize;
        let mut all_raw = Vec::new();
        let int_vars = read_raw_str_tab(data, &mut pos, is_u8, &mut all_raw).ok_or_else(|| {
            AssetError::InvalidFormat("__global".into(), "invalid int var table".into())
        })?;
        let str_vars = read_raw_str_tab(data, &mut pos, is_u8, &mut all_raw).ok_or_else(|| {
            AssetError::InvalidFormat("__global".into(), "invalid str var table".into())
        })?;
        let strs = if data.len() - pos >= 4 {
            read_raw_str_tab(data, &mut pos, is_u8, &mut all_raw).unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut init_code = Vec::new();
        if data.len() - pos >= 4 {
            let n_init = read_i32_le(&data[pos..pos + 4]);
            pos += 4;
            if n_init > 0 && data.len() - pos >= (n_init as usize) * 8 {
                init_code.reserve((n_init as usize) * 2);
                for _ in 0..(n_init as usize) * 2 {
                    init_code.push(read_i32_le(&data[pos..pos + 4]));
                    pos += 4;
                }
            }
        }
        let strict_override = requested_enc != TextEncoding::Auto;
        let ep = detect_table_encoding(&all_raw, requested_enc, is_u8);
        Ok(ScriptModule {
            init_code,
            code: Vec::new(),
            strs: strs
                .into_iter()
                .map(|s| decode_bytes(s, ep, strict_override))
                .collect(),
            int_var_names: int_vars
                .into_iter()
                .map(|s| decode_bytes(s, ep, strict_override))
                .collect(),
            str_var_names: str_vars
                .into_iter()
                .map(|s| decode_bytes(s, ep, strict_override))
                .collect(),
            banks: HashMap::new(),
        })
    }

    /// Ultra-fast bytecode-only scan across main + user functions (skips string decoding).
    pub fn scan_all_code_blocks<F: FnMut(&[i32])>(data: &[u8], mut cb: F) {
        if data.len() < 16 {
            return;
        }
        let (mut pos, is_u8, _) = detect_header(data);
        let mut scratch: Vec<i32> = Vec::new();

        let read_one = |pos: &mut usize, scratch: &mut Vec<i32>| -> bool {
            if data.len() - *pos < 4 {
                return false;
            }
            let n_init = read_i32_le(&data[*pos..*pos + 4]);
            *pos += 4;
            if n_init < 0 || data.len() - *pos < (n_init as usize) * 8 {
                return false;
            }
            *pos += (n_init as usize) * 8;

            if data.len() - *pos < 4 {
                return false;
            }
            let n_code = read_i32_le(&data[*pos..*pos + 4]);
            *pos += 4;
            if n_code < 0 || data.len() - *pos < (n_code as usize) * 8 {
                return false;
            }
            scratch.clear();
            scratch.reserve((n_code as usize) * 2);
            for _ in 0..(n_code as usize) * 2 {
                scratch.push(read_i32_le(&data[*pos..*pos + 4]));
                *pos += 4;
            }

            if !skip_str_tab(data, pos, is_u8) {
                return false;
            }
            if !skip_str_tab(data, pos, is_u8) {
                return false;
            }
            if !skip_str_tab(data, pos, is_u8) {
                return false;
            }

            if data.len() - *pos < 4 {
                return false;
            }
            let bcnt = read_i32_le(&data[*pos..*pos + 4]);
            *pos += 4;
            if bcnt < 0 || data.len() - *pos < (bcnt as usize) * 68 {
                return false;
            }
            *pos += (bcnt as usize) * 68;
            true
        };

        if !read_one(&mut pos, &mut scratch) {
            return;
        }
        cb(&scratch);
        while pos < data.len() {
            if data.len() - pos == 8
                && read_i32_le(&data[pos..pos + 4]) == 0
                && read_i32_le(&data[pos + 4..pos + 8]) == 0
            {
                break;
            }
            if data.len() - pos < 4 {
                break;
            }
            pos += 4; // fid
            if !read_one(&mut pos, &mut scratch) {
                break;
            }
            cb(&scratch);
        }
    }
}
