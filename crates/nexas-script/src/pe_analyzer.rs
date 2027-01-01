use std::path::Path;

use nexas_assets::NexasVfs;

#[derive(Debug, Clone, Default)]
pub struct BuiltinThunkSig {
    pub fn_va: u32,
    pub is_noop: bool,
    pub min_argc: u8,
    pub str_mask: u32,
}

#[derive(Debug, Clone, Default)]
pub struct PeAnalysis {
    pub exe_name: String,
    pub vm_opcode_count: Option<usize>,
    pub vm_opcode_noops: Vec<bool>,
    pub builtin_count: Option<usize>,
    pub builtin_thunks: Vec<BuiltinThunkSig>,
}

#[derive(Clone, Copy)]
struct PeSection {
    rva: u32,
    vsize: u32,
    raw_off: usize,
    raw_size: usize,
}

fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    let b = data.get(off..off + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let b = data.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn is_aux_helper_exe(stem_lower: &str) -> bool {
    matches!(
        stem_lower,
        "autoupdate"
            | "filechk"
            | "launcher"
            | "setup"
            | "startuptool"
            | "uninstall"
            | "dxsetup"
            | "vcredist_x86"
            | "vcredist_x64"
    ) || stem_lower.starts_with("unins")
}

impl PeAnalysis {
    pub fn analyze_vfs(vfs: &NexasVfs) -> Option<Self> {
        let mut candidates: Vec<&Path> = vfs
            .exe_files()
            .iter()
            .map(|p| p.as_path())
            .filter(|p| {
                let stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                !stem.is_empty() && !is_aux_helper_exe(&stem)
            })
            .collect();

        // Prefer .exe files first, then unpacked .log PE dumps when main .exe is DRM-wrapped.
        candidates.sort_by_key(|p| {
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "exe" { 0 } else { 1 }
        });

        for path in candidates {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            if let Some(mut res) = Self::parse_pe_bytes(&bytes) {
                res.exe_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_owned();
                if res.builtin_count.is_some() || res.vm_opcode_count.is_some() {
                    return Some(res);
                }
            }
        }
        None
    }

    pub fn parse_pe_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 0x100 || &data[0..2] != b"MZ" {
            return None;
        }
        let e_lfanew = read_u32_le(data, 0x3C)? as usize;
        if data.get(e_lfanew..e_lfanew + 4)? != b"PE\0\0" {
            return None;
        }
        let num_sections = read_u16_le(data, e_lfanew + 6)? as usize;
        let opt_size = read_u16_le(data, e_lfanew + 20)? as usize;
        let opt_off = e_lfanew + 24;
        let magic = read_u16_le(data, opt_off)?;
        // NeXAS Windows binaries are 32-bit x86 PE32 (0x10B).
        if magic != 0x010B {
            return None;
        }
        let image_base = read_u32_le(data, opt_off + 28)?;
        let sec_table_off = opt_off + opt_size;
        if sec_table_off + num_sections * 40 > data.len() {
            return None;
        }

        let mut sections = Vec::with_capacity(num_sections);
        let mut text_sec: Option<PeSection> = None;
        for i in 0..num_sections {
            let soff = sec_table_off + i * 40;
            let name = &data[soff..soff + 8];
            let vsize = read_u32_le(data, soff + 8)?;
            let rva = read_u32_le(data, soff + 12)?;
            let raw_size = read_u32_le(data, soff + 16)? as usize;
            let raw_off = read_u32_le(data, soff + 20)? as usize;
            let chars = read_u32_le(data, soff + 36)?;
            if raw_size == 0 || raw_off.saturating_add(raw_size) > data.len() {
                continue;
            }
            let sec = PeSection {
                rva,
                vsize: vsize.max(raw_size as u32),
                raw_off,
                raw_size,
            };
            if name.starts_with(b".text") || ((chars & 0x2000_0000) != 0 && text_sec.is_none()) {
                text_sec = Some(sec);
            }
            sections.push(sec);
        }
        let text = text_sec?;
        let text_va_start = image_base.checked_add(text.rva)?;
        let text_va_end = text_va_start.checked_add(text.vsize)?;
        let code = &data[text.raw_off..text.raw_off + text.raw_size];

        let va_to_off = |va: u32| -> Option<usize> {
            let rva = va.checked_sub(image_base)?;
            for s in &sections {
                if rva >= s.rva && rva < s.rva.saturating_add(s.raw_size as u32) {
                    return Some(s.raw_off + (rva - s.rva) as usize);
                }
            }
            None
        };

        let mut builtin_table: Option<(usize, Vec<u32>)> = None;
        let mut best_builtin_score = 0usize;
        let mut vm_table: Option<(usize, Vec<u32>)> = None;

        for pos in 0..code.len().saturating_sub(7) {
            // Indirect switch jump: ff 24 XX <table_va> where (sib & 0xC7) == 0x85 (`jmp dword ptr [reg*4 + disp32]`)
            if code[pos] != 0xFF || code[pos + 1] != 0x24 || (code[pos + 2] & 0xC7) != 0x85 {
                continue;
            }
            let Some(table_va) = read_u32_le(code, pos + 3) else {
                continue;
            };
            let Some(table_off) = va_to_off(table_va) else {
                continue;
            };

            // Inspect preceding 48 bytes for switch bound check (`cmp reg, imm8/imm32` -> bound = imm + 1)
            let win_start = pos.saturating_sub(48);
            let window = &code[win_start..pos];
            let mut bound: Option<usize> = None;
            let mut k = 0usize;
            while k < window.len() {
                if k + 6 <= window.len() && window[k] == 0x81 && (window[k + 1] & 0xF8) == 0xF8 {
                    let v = u32::from_le_bytes([
                        window[k + 2],
                        window[k + 3],
                        window[k + 4],
                        window[k + 5],
                    ]) as usize;
                    if (20..=800).contains(&v) {
                        bound = Some(v + 1);
                    }
                    k += 6;
                    continue;
                }
                if k + 5 <= window.len() && window[k] == 0x3D {
                    let v = u32::from_le_bytes([
                        window[k + 1],
                        window[k + 2],
                        window[k + 3],
                        window[k + 4],
                    ]) as usize;
                    if (20..=800).contains(&v) {
                        bound = Some(v + 1);
                    }
                    k += 5;
                    continue;
                }
                if k + 3 <= window.len() && window[k] == 0x83 && (window[k + 1] & 0xF8) == 0xF8 {
                    let v = window[k + 2] as usize;
                    if (20..=127).contains(&v) {
                        bound = Some(v + 1);
                    }
                    k += 3;
                    continue;
                }
                k += 1;
            }

            let Some(bnd) = bound else {
                continue;
            };
            if table_off.saturating_add(bnd * 4) > data.len() {
                continue;
            }

            let mut ptrs = Vec::with_capacity(bnd);
            let mut all_valid = true;
            for idx in 0..bnd {
                let Some(ptr) = read_u32_le(data, table_off + idx * 4) else {
                    all_valid = false;
                    break;
                };
                if ptr < text_va_start || ptr >= text_va_end {
                    all_valid = false;
                    break;
                }
                ptrs.push(ptr);
            }
            if !all_valid {
                continue;
            }

            // Builtin function table: 110..=720 entries where entries are distinct function thunks
            if (110..=720).contains(&bnd) {
                let mut distinct = ptrs.clone();
                distinct.sort_unstable();
                distinct.dedup();
                if distinct.len() * 2 >= bnd && bnd > best_builtin_score {
                    best_builtin_score = bnd;
                    builtin_table = Some((bnd, ptrs));
                }
            } else if matches!(bnd, 25 | 41 | 60 | 67 | 69 | 73 | 74) {
                // VM opcode dispatch switch sits near the end of .text (CScript::Step)
                vm_table = Some((bnd, ptrs));
            }
        }

        let mut out = Self::default();
        if let Some((vm_cnt, ptrs)) = vm_table {
            out.vm_opcode_count = Some(vm_cnt);
            // In 67/69/73/74-opcode VMs, opcodes 1, 2, 3, 30, 31 all jump to the shared NOOP label.
            let noop_va = if vm_cnt >= 67 && ptrs[1] == ptrs[2] && ptrs[2] == ptrs[30] {
                Some(ptrs[1])
            } else {
                None
            };
            out.vm_opcode_noops = ptrs
                .iter()
                .map(|&va| noop_va.is_some_and(|nva| va == nva))
                .collect();
        }

        if let Some((b_cnt, ptrs)) = builtin_table {
            out.builtin_count = Some(b_cnt);
            let mut thunks = Vec::with_capacity(b_cnt);
            for &fn_va in &ptrs {
                thunks.push(Self::decode_thunk(data, fn_va, &va_to_off));
            }
            out.builtin_thunks = thunks;
        }

        Some(out)
    }

    fn decode_thunk<F: Fn(u32) -> Option<usize>>(
        data: &[u8],
        fn_va: u32,
        va_to_off: &F,
    ) -> BuiltinThunkSig {
        let Some(off) = va_to_off(fn_va) else {
            return BuiltinThunkSig {
                fn_va,
                ..Default::default()
            };
        };
        let end = (off + 192).min(data.len());
        let bytes = &data[off..end];
        if bytes.is_empty() {
            return BuiltinThunkSig {
                fn_va,
                ..Default::default()
            };
        }
        // Immediate NOOP stub: `ret` (0xC3) or `xor eax, eax; ret` (0x33 0xC0 0xC3)
        if bytes[0] == 0xC3 || (bytes.len() >= 3 && bytes[0..3] == [0x33, 0xC0, 0xC3]) {
            return BuiltinThunkSig {
                fn_va,
                is_noop: true,
                min_argc: 0,
                str_mask: 0,
            };
        }

        // Scan thunk body up to first `ret` (0xC3 / 0xC2) or `int3` (0xCC) padding
        let mut min_argc = 0u8;
        let mut str_mask = 0u32;
        let mut last_idx: Option<u32> = None;
        let mut i = 0usize;
        while i < bytes.len() {
            let b = bytes[i];
            if b == 0xC3 || b == 0xCC {
                break;
            }
            if b == 0xC2 && i + 2 < bytes.len() && bytes[i + 2] == 0x00 && bytes[i + 1] <= 0x20 {
                break;
            }
            // `mov dword ptr [ebp - disp8], imm32` (c7 45 disp8 imm32), excluding SEH state [ebp - 4] (0xFC)
            if i + 7 <= bytes.len() && bytes[i] == 0xC7 && bytes[i + 1] == 0x45 && bytes[i + 2] != 0xFC
            {
                let disp = bytes[i + 2] as i8;
                let imm =
                    u32::from_le_bytes([bytes[i + 3], bytes[i + 4], bytes[i + 5], bytes[i + 6]]);
                if disp < 0 && imm < 20 {
                    let needed = (imm as u8).saturating_add(1);
                    if needed > min_argc {
                        min_argc = needed;
                    }
                    last_idx = Some(imm);
                }
                i += 7;
                continue;
            }
            // String argument fetch pattern immediately after setting param index:
            // `lea eax/ecx/edx, [ebp - str_buf]; push reg` (`8d 45/4d/55 disp8 50/51/52`)
            if let Some(pidx) = last_idx {
                if i + 4 <= bytes.len()
                    && bytes[i] == 0x8D
                    && matches!(bytes[i + 1], 0x45 | 0x4D | 0x55)
                    && (bytes[i + 2] as i8) <= -20
                    && matches!(bytes[i + 3], 0x50..=0x52)
                {
                    str_mask |= 1u32 << pidx;
                    last_idx = None;
                    i += 4;
                    continue;
                }
            }
            i += 1;
        }

        BuiltinThunkSig {
            fn_va,
            is_noop: false,
            min_argc,
            str_mask,
        }
    }
}
