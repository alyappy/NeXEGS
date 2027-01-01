use std::collections::HashMap;

use nexas_assets::{strip_extension, GameDatabase, NexasVfs};

use crate::func_id::FuncId;
use crate::pe_analyzer::PeAnalysis;
use crate::script::{NexasScript, ScriptModule};

#[derive(Debug, Default, Clone)]
struct CallSig {
    argc_bitmask: u32,
    str_mask: u32,
    call_count: u32,
    ret_str_count: u32,
    ret_val_count: u32,
}

impl CallSig {
    fn has_argc(&self, n: usize) -> bool {
        n < 32 && ((self.argc_bitmask & (1u32 << n)) != 0)
    }
}

fn load_script_full(vfs: &NexasVfs, name: &str) -> Option<NexasScript> {
    let nb = vfs.read_script(name)?;
    NexasScript::parse(strip_extension(&nb.resolved_name), &nb.data, vfs.encoding()).ok()
}

fn extract_bank_calls(mod_: &ScriptModule, bank_no: i32) -> Vec<i32> {
    let mut calls = Vec::new();
    let code = &mod_.code;
    let Some(entry_pc) = mod_.bank_entry_pc(bank_no) else {
        return calls;
    };
    let mut i = entry_pc * 2;
    if i + 1 < code.len() && code[i] == 27 && code[i + 1] == bank_no {
        i += 2;
    }
    while i + 1 < code.len() {
        let op = code[i];
        let arg = code[i + 1];
        if op == 27 {
            break;
        }
        if op == 7 && (arg & 0x8000) == 0 {
            calls.push(arg & 0xFFFF);
        }
        i += 2;
    }
    calls
}

fn scan_code_signatures(code: &[i32], sigs: &mut HashMap<i32, CallSig>) -> i32 {
    let mut max_id = 0i32;
    let mut param_types = [0i32; 32];
    let mut p_depth = 0usize;
    let mut i = 0usize;
    while i + 1 < code.len() {
        let op = code[i];
        let arg = code[i + 1];
        if op == 5 {
            if p_depth < 32 {
                param_types[p_depth] = arg;
            }
            p_depth += 1;
        } else if op == 7 {
            let argc = ((arg as u32) >> 16) as usize;
            let raw_id = arg & 0xFFFF;
            if (raw_id & 0x8000) == 0 {
                if raw_id > max_id {
                    max_id = raw_id;
                }
                let cs = sigs.entry(raw_id).or_default();
                cs.call_count += 1;
                if argc < 32 {
                    cs.argc_bitmask |= 1u32 << argc;
                }
                let mut mask = 0u32;
                let p_start = p_depth.saturating_sub(argc);
                for p in 0..argc {
                    if p_start + p < p_depth && p_start + p < 32 && param_types[p_start + p] == 1 {
                        mask |= 1u32 << p;
                    }
                }
                cs.str_mask |= mask;

                if i + 3 < code.len() {
                    let next_op = code[i + 2];
                    let next_arg = code[i + 3] as u32;
                    if next_op == 4
                        || next_op == 5
                        || next_op == 14
                        || next_op == 66
                        || next_op == 67
                        || (9..=26).contains(&next_op)
                        || next_op == 43
                        || next_op == 48
                        || next_op == 63
                    {
                        cs.ret_val_count += 1;
                        if (next_op == 5 && next_arg == 1)
                            || (next_op == 14 && (next_arg & 0x8000_0000) != 0)
                            || (next_op == 9 && next_arg == 1)
                            || ((next_op == 25 || next_op == 26) && next_arg == 1)
                            || (next_op == 48 && (next_arg & 0x8000_0000) != 0)
                        {
                            cs.ret_str_count += 1;
                        }
                    }
                }
            }
            p_depth = p_depth.saturating_sub(argc);
        } else if op == 27 || op == 28 || op == 29 {
            p_depth = 0;
        }
        i += 2;
    }
    max_id
}

fn find_first<F: Fn(&CallSig) -> bool>(
    sigs: &HashMap<i32, CallSig>,
    from_inc: i32,
    to_inc: i32,
    pred: F,
    fallback: i32,
) -> i32 {
    for id in from_inc..=to_inc {
        if let Some(cs) = sigs.get(&id) {
            if pred(cs) {
                return id;
            }
        }
    }
    fallback
}

fn find_highest_calls<F: Fn(&CallSig) -> bool>(
    sigs: &HashMap<i32, CallSig>,
    from_inc: i32,
    to_inc: i32,
    pred: F,
    fallback: i32,
) -> i32 {
    let mut best_id = fallback;
    let mut best_calls = 0u32;
    for id in from_inc..=to_inc {
        if let Some(cs) = sigs.get(&id) {
            if pred(cs) && cs.call_count > best_calls {
                best_calls = cs.call_count;
                best_id = id;
            }
        }
    }
    best_id
}

#[inline]
fn bind(map: &mut [FuncId], raw_id: i32, canon: FuncId) {
    if raw_id >= 0 && (raw_id as usize) < map.len() {
        map[raw_id as usize] = canon;
    }
}

#[derive(Debug, Clone)]
pub struct FuncMapper {
    raw_to_canonical: Vec<FuncId>,
    calibrated: bool,
    pub profile_name: String,
    pub vm_opcode_count: usize,
    pub pe_analysis: Option<PeAnalysis>,
}

impl Default for FuncMapper {
    fn default() -> Self {
        Self {
            raw_to_canonical: Vec::new(),
            calibrated: false,
            profile_name: "Uncalibrated".into(),
            vm_opcode_count: 74,
            pe_analysis: None,
        }
    }
}

impl FuncMapper {
    pub fn calibrate(vfs: &NexasVfs, db: &GameDatabase) -> Self {
        let mut mapper = Self::default();

        let ev_name = if db.event_mode_script.is_empty() {
            "eventmode"
        } else {
            &db.event_mode_script
        };
        let Some(ev_script) = load_script_full(vfs, ev_name) else {
            return mapper;
        };
        let ev_bank0 = extract_bank_calls(&ev_script.main, 0);
        let ev_bank1 = extract_bank_calls(&ev_script.main, 1);
        if ev_bank0.len() < 6 || ev_bank1.len() < 9 {
            return mapper;
        }

        let raw_init_status = ev_bank0[0];
        let raw_add_back_status = ev_bank0[1];
        let raw_disable_save = ev_bank0[2];
        let raw_set_flg = ev_bank0[3];
        let raw_show_menu = ev_bank0[4];
        let raw_load_event = ev_bank0[5];

        let raw_del_stand = ev_bank1[0];
        let raw_del_visual = ev_bank1[1];
        let raw_del_object = ev_bank1[2];
        let raw_del_obj_group = ev_bank1[3];
        let raw_bgm_fade_out = ev_bank1[4];
        let raw_wait_bgm = ev_bank1[5];
        let raw_se_stop = ev_bank1[6];
        let raw_extra_mode = ev_bank1[7];
        let raw_load_script = ev_bank1[8];

        let pe = PeAnalysis::analyze_vfs(vfs);
        let pe_builtin_count = pe.as_ref().and_then(|p| p.builtin_count).unwrap_or(0);

        // Scan every script in VFS to collect call-site signatures (argc, string arg mask, return type)
        let mut sigs: HashMap<i32, CallSig> = HashMap::with_capacity(650);
        let mut max_raw_id = (raw_se_stop + 64).max(pe_builtin_count as i32);
        for sname in vfs.list_all_scripts() {
            if let Some(nb) = vfs.read_script(&sname) {
                NexasScript::scan_all_code_blocks(&nb.data, |code| {
                    let m = scan_code_signatures(code, &mut sigs);
                    if m > max_raw_id {
                        max_raw_id = m;
                    }
                });
            }
        }

        let mut map = vec![FuncId::Unmapped; (max_raw_id + 64).max(750) as usize];

        // 1. System (0..21)
        bind(&mut map, raw_init_status - 1, FuncId::InitSystem);
        bind(&mut map, raw_init_status, FuncId::InitStatus);
        bind(&mut map, raw_init_status + 1, FuncId::Exit);
        bind(&mut map, raw_init_status + 2, FuncId::PlayMovie);
        bind(&mut map, raw_init_status + 3, FuncId::Random);
        bind(&mut map, raw_init_status + 4, FuncId::Wait);
        bind(&mut map, raw_init_status + 5, FuncId::Loading);
        bind(&mut map, raw_init_status + 6, FuncId::EnableEffectSpeed);
        bind(&mut map, raw_init_status + 7, FuncId::DisableEffectSpeed);
        bind(&mut map, raw_init_status + 8, FuncId::GetSystemTime);
        bind(&mut map, raw_init_status + 9, FuncId::IsAuth);
        bind(&mut map, raw_init_status + 10, FuncId::IsUseDirectX);
        bind(&mut map, raw_init_status + 11, FuncId::DebugOut);

        let sj_name = if db.script_jump_script.is_empty() {
            "scriptjump"
        } else {
            &db.script_jump_script
        };
        if let Some(sj_script) = load_script_full(vfs, sj_name) {
            let sj_calls = extract_bank_calls(&sj_script.main, 0);
            if sj_calls.len() >= 2 {
                bind(&mut map, sj_calls[0], FuncId::GetScriptJumpFileName);
                bind(&mut map, sj_calls[1], FuncId::GetScriptJumpBankNo);
            }
        }

        // 2. Menus / Save / Config / Files / Mouse & Input
        bind(&mut map, raw_show_menu, FuncId::ShowMenu);
        bind(&mut map, raw_show_menu + 1, FuncId::HideMenu);
        bind(&mut map, raw_disable_save - 1, FuncId::EnableSave);
        bind(&mut map, raw_disable_save, FuncId::DisableSave);
        bind(&mut map, raw_disable_save + 1, FuncId::EnableReturnTitle);
        bind(&mut map, raw_disable_save + 2, FuncId::DisableReturnTitle);
        bind(&mut map, raw_extra_mode, FuncId::ExtraMode);
        bind(&mut map, raw_add_back_status, FuncId::AddBackStatus);
        bind(&mut map, raw_add_back_status + 1, FuncId::IsEnableAutoSave);
        bind(&mut map, raw_add_back_status + 2, FuncId::IsExistSave);

        let boot_name = if db.boot_script.is_empty() {
            "system"
        } else {
            &db.boot_script
        };
        let mut raw_set_config_data = -1;
        let mut raw_show_cursor = -1;
        let mut raw_set_select_menu = -1;

        if let Some(sys_script) = load_script_full(vfs, boot_name) {
            let sys_b0 = extract_bank_calls(&sys_script.main, db.boot_bank);
            if sys_b0.len() >= 5 {
                raw_set_config_data = sys_b0[2];
                raw_show_cursor = sys_b0[3];
                let raw_auto_load = sys_b0[4];
                bind(&mut map, raw_auto_load - 3, FuncId::SaveGame);
                bind(&mut map, raw_auto_load - 2, FuncId::LoadGame);
                bind(&mut map, raw_auto_load - 1, FuncId::AutoSave);
                bind(&mut map, raw_auto_load, FuncId::AutoLoad);
                bind(&mut map, raw_auto_load + 1, FuncId::CanAutoLoad);
                bind(&mut map, raw_auto_load + 2, FuncId::SetSaveMessage);
                bind(&mut map, raw_auto_load + 3, FuncId::SetSaveTag);
                bind(&mut map, raw_auto_load + 4, FuncId::SetSaveThumbnail);
            }
            let sys_cfg = extract_bank_calls(&sys_script.main, db.config_bank);
            if sys_cfg.len() >= 5 {
                let raw_cfg_menu = sys_cfg[4];
                bind(&mut map, raw_cfg_menu - 2, FuncId::SaveMenu);
                bind(&mut map, raw_cfg_menu - 1, FuncId::LoadMenu);
                bind(&mut map, raw_cfg_menu, FuncId::ConfigMenu);
                if raw_cfg_menu + 1 < raw_extra_mode {
                    bind(&mut map, raw_cfg_menu + 1, FuncId::BackLogMenu);
                }
            }
            let sys_b100 = extract_bank_calls(&sys_script.main, 100);
            for &cid in &sys_b100 {
                if cid >= raw_set_flg + 10
                    && cid <= raw_set_flg + 20
                    && sigs
                        .get(&cid)
                        .is_some_and(|cs| cs.has_argc(3) && cs.str_mask == 0x002)
                {
                    raw_set_select_menu = cid;
                    break;
                }
            }
        }

        if raw_set_config_data < 0 {
            raw_set_config_data = find_first(
                &sigs,
                raw_add_back_status + 1,
                raw_add_back_status + 5,
                |cs| cs.has_argc(2) && cs.str_mask == 0x002,
                raw_add_back_status + 3,
            );
        }
        bind(&mut map, raw_set_config_data, FuncId::SetConfigData);
        bind(&mut map, raw_set_config_data + 1, FuncId::DelConfigData);
        bind(&mut map, raw_set_config_data + 2, FuncId::GetConfigDataInt);
        bind(
            &mut map,
            raw_set_config_data + 3,
            FuncId::GetConfigDataString,
        );
        bind(
            &mut map,
            raw_set_config_data + 4,
            FuncId::GetConfigDataCount,
        );
        bind(&mut map, raw_set_config_data + 5, FuncId::ShellExecute);
        bind(&mut map, raw_set_config_data + 6, FuncId::IsExistFile);
        bind(&mut map, raw_set_config_data + 7, FuncId::GetFileSize);

        let raw_exe_fn = find_first(
            &sigs,
            raw_set_config_data + 5,
            raw_load_script - 5,
            |cs| cs.has_argc(0) && cs.ret_str_count > 0,
            raw_set_config_data + 9,
        );
        bind(&mut map, raw_exe_fn, FuncId::GetExeFileName);

        if raw_show_cursor >= 0 {
            bind(&mut map, raw_show_cursor - 4, FuncId::GetCharCode);
            bind(&mut map, raw_show_cursor - 3, FuncId::GetFontColorR);
            bind(&mut map, raw_show_cursor - 2, FuncId::GetFontColorG);
            bind(&mut map, raw_show_cursor - 1, FuncId::GetFontColorB);
            bind(&mut map, raw_show_cursor, FuncId::ShowCursor);
            bind(&mut map, raw_show_cursor + 1, FuncId::HideCursor);
        }

        let in_search_start = if raw_show_cursor >= 0 {
            raw_show_cursor + 1
        } else {
            raw_set_config_data + 12
        };
        let mut raw_enable_input = -1;
        for id in in_search_start..(raw_load_script - 2) {
            if let (Some(c0), Some(c1)) = (sigs.get(&id), sigs.get(&(id + 1))) {
                if c0.has_argc(0) && c1.has_argc(2) && c1.str_mask == 0 {
                    raw_enable_input = id;
                    break;
                }
            }
        }
        if raw_enable_input < 0 && raw_show_cursor >= 0 {
            raw_enable_input = raw_show_cursor + 3;
        }
        if raw_enable_input >= 0 {
            if raw_show_cursor >= 0 && raw_enable_input - raw_show_cursor >= 3 {
                bind(&mut map, raw_show_cursor + 2, FuncId::SetFixCursorType);
            }
            bind(&mut map, raw_enable_input, FuncId::EnableInput);
            bind(&mut map, raw_enable_input + 1, FuncId::DisableInput);

            // Detect SetMousePos (2-arg non-string) or IsClick (1-arg value-returning) between
            // DisableInput and LoadScript so we handle all NeXAS generations (legacy, Seifuku 13-slot,
            // Nekura 15-slot with CrossKey + GamePadVibration).
            let mut raw_set_mouse_pos = -1;
            let mut raw_is_click = -1;
            for id in (raw_enable_input + 2)..raw_load_script {
                if let Some(cs) = sigs.get(&id) {
                    if cs.has_argc(1) && cs.str_mask == 0 && cs.ret_val_count > 0 {
                        raw_is_click = id;
                    }
                    if cs.has_argc(2) && cs.str_mask == 0 && cs.ret_val_count == 0 {
                        // In Seifuku/Seifuku2.5 SetMousePos sits at raw_enable_input+7 (82),
                        // while StartGamePadVibration sits at raw_load_script-2.
                        if raw_set_mouse_pos < 0 && id + 3 < raw_load_script {
                            raw_set_mouse_pos = id;
                        }
                    }
                }
            }
            let input_span = raw_load_script - raw_enable_input;
            if raw_is_click < 0 && raw_set_mouse_pos >= raw_enable_input + 3 {
                raw_is_click = raw_set_mouse_pos + 3;
            }
            if raw_is_click < 0 && input_span >= 10 {
                // SDK layout: EnableInput(0), DisableInput(1), PaperTeater(2,3), MouseGesture(4,5),
                // [CrossKey(6,7)], GetMouseMoveFlg, SetMousePos, GetMouseX, GetMouseY, IsClick,
                // [StartGamePadVibration, StopGamePadVibration], LoadScript
                raw_is_click = if input_span >= 13 {
                    raw_load_script - 3
                } else {
                    raw_load_script - 1
                };
            }
            if raw_is_click >= raw_enable_input + 5 {
                let raw_get_mouse_move = raw_is_click - 4;
                bind(&mut map, raw_get_mouse_move, FuncId::GetMouseMoveFlg);
                bind(&mut map, raw_is_click - 3, FuncId::SetMousePos);
                bind(&mut map, raw_is_click - 2, FuncId::GetMouseX);
                bind(&mut map, raw_is_click - 1, FuncId::GetMouseY);
                bind(&mut map, raw_is_click, FuncId::IsClick);
                if raw_is_click + 2 < raw_load_script {
                    bind(&mut map, raw_is_click + 1, FuncId::StartGamePadVibration);
                    bind(&mut map, raw_is_click + 2, FuncId::StopGamePadVibration);
                }
                let mid_span = raw_get_mouse_move - (raw_enable_input + 2);
                if mid_span >= 2 {
                    bind(&mut map, raw_enable_input + 2, FuncId::EnablePaperTeaterMode);
                    bind(&mut map, raw_enable_input + 3, FuncId::DisablePaperTeaterMode);
                }
                if mid_span >= 4 {
                    bind(&mut map, raw_enable_input + 4, FuncId::EnableMouseGesture);
                    bind(&mut map, raw_enable_input + 5, FuncId::DisableMouseGesture);
                }
                if mid_span >= 6 {
                    bind(&mut map, raw_enable_input + 6, FuncId::StartMouseCrossKey);
                    bind(&mut map, raw_enable_input + 7, FuncId::EndMouseCrossKey);
                }
            }
        }

        // 3. Script control & Events & Flags
        bind(&mut map, raw_load_script, FuncId::LoadScript);
        bind(&mut map, raw_load_event, FuncId::LoadEvent);
        bind(&mut map, raw_load_script + 2, FuncId::ChangeBank);
        bind(&mut map, raw_load_script + 3, FuncId::CallScript);
        bind(&mut map, raw_load_script + 4, FuncId::CallBank);
        bind(&mut map, raw_load_script + 5, FuncId::Return);
        bind(&mut map, raw_load_script + 6, FuncId::SetEventNo);
        bind(&mut map, raw_load_script + 7, FuncId::GetEventNo);
        bind(&mut map, raw_load_script + 8, FuncId::GetEventAreaNo);
        bind(&mut map, raw_load_script + 9, FuncId::GetEventCharNo);
        bind(&mut map, raw_load_script + 10, FuncId::SetEventName);
        bind(&mut map, raw_load_script + 11, FuncId::SetEventInfo);
        bind(&mut map, raw_load_script + 12, FuncId::DelEventInfo);

        bind(&mut map, raw_set_flg, FuncId::SetFlg);
        bind(&mut map, raw_set_flg + 1, FuncId::GetFlg);
        bind(&mut map, raw_set_flg + 2, FuncId::SetSystemFlg);
        bind(&mut map, raw_set_flg + 3, FuncId::GetSystemFlg);
        bind(&mut map, raw_set_flg + 4, FuncId::SetCGFlg);
        bind(&mut map, raw_set_flg + 5, FuncId::GetCGFlg);
        bind(&mut map, raw_set_flg + 6, FuncId::SetBGMFlg);
        bind(&mut map, raw_set_flg + 7, FuncId::GetBGMFlg);
        bind(&mut map, raw_set_flg + 8, FuncId::SetReplayFlg);
        bind(&mut map, raw_set_flg + 9, FuncId::GetReplayFlg);
        bind(&mut map, raw_set_flg + 10, FuncId::SetEventFlg);
        bind(&mut map, raw_set_flg + 11, FuncId::GetEventFlg);

        // 4. Choice / Window / Message
        if raw_set_select_menu < 0 {
            raw_set_select_menu = find_first(
                &sigs,
                raw_set_flg + 12,
                raw_set_flg + 18,
                |cs| cs.has_argc(3) && cs.str_mask == 0x002,
                raw_set_flg + 14,
            );
        }
        if raw_set_select_menu - raw_set_flg >= 14 {
            bind(&mut map, raw_set_flg + 12, FuncId::SetVoiceCharFlg);
            bind(&mut map, raw_set_flg + 13, FuncId::GetVoiceCharFlg);
        }
        bind(&mut map, raw_set_select_menu, FuncId::SetSelectMenu);
        bind(&mut map, raw_set_select_menu + 1, FuncId::SelectMenu);
        bind(&mut map, raw_set_select_menu + 2, FuncId::SelectButton);
        bind(&mut map, raw_set_select_menu + 3, FuncId::ExitSelectButton);

        let raw_set_window = raw_set_select_menu + 4;
        let raw_del_window = raw_set_select_menu + 5;
        bind(&mut map, raw_set_window, FuncId::SetWindow);
        bind(&mut map, raw_del_window, FuncId::DelWindow);

        let raw_set_visual = raw_del_visual - 1;
        let raw_set_message = find_highest_calls(
            &sigs,
            raw_del_window + 1,
            raw_set_visual - 5,
            |cs| cs.has_argc(4) && (cs.str_mask & 0x008) != 0,
            raw_del_window + 6,
        );
        if raw_set_message - raw_del_window >= 5 {
            bind(&mut map, raw_del_window + 1, FuncId::ShowWindow);
            bind(&mut map, raw_del_window + 2, FuncId::HideWindow);
            bind(&mut map, raw_del_window + 3, FuncId::SetWindowFadeSpeed);
            bind(&mut map, raw_del_window + 4, FuncId::GetWindowFadeSpeed);
        }
        if raw_set_message - 1 > raw_del_window {
            bind(&mut map, raw_set_message - 1, FuncId::SetCheckWindow);
        }
        bind(&mut map, raw_set_message, FuncId::SetMessage);

        let raw_add_message = find_first(
            &sigs,
            raw_set_message + 1,
            raw_set_message + 4,
            |cs| cs.has_argc(1) && cs.str_mask == 0x001,
            raw_set_message + 3,
        );
        if raw_add_message >= raw_set_message + 3 {
            bind(&mut map, raw_set_message + 1, FuncId::SetEndMessage);
            bind(&mut map, raw_set_message + 2, FuncId::SetMessageBackLogFace);
        }
        bind(&mut map, raw_add_message, FuncId::AddMessage);
        bind(&mut map, raw_add_message + 1, FuncId::DelMessage);
        bind(&mut map, raw_add_message + 2, FuncId::WaitMessage);
        if raw_add_message + 5 < raw_set_visual {
            bind(&mut map, raw_add_message + 3, FuncId::MessagePos);
            bind(&mut map, raw_add_message + 4, FuncId::MessageBox);
            bind(&mut map, raw_add_message + 5, FuncId::SetInfoMessage);
            bind(&mut map, raw_add_message + 6, FuncId::EnableCheckAlready);
            bind(&mut map, raw_add_message + 7, FuncId::DisableCheckAlready);
            bind(&mut map, raw_add_message + 8, FuncId::EnableSkip);
            bind(&mut map, raw_add_message + 9, FuncId::DisableSkip);
        }

        let raw_cancel_next_jump = find_first(
            &sigs,
            raw_add_message + 5,
            raw_set_visual - 1,
            |cs| cs.has_argc(1) && cs.str_mask == 0x001 && cs.ret_str_count == 0,
            -1,
        );
        if raw_cancel_next_jump > 0 {
            let raw_cancel_auto = raw_cancel_next_jump - 2;
            let raw_disable_skip = raw_add_message + 9;
            if raw_cancel_auto - raw_disable_skip >= 5 {
                bind(&mut map, raw_disable_skip + 1, FuncId::EnableJumpBack);
                bind(&mut map, raw_disable_skip + 2, FuncId::DisableJumpBack);
                bind(&mut map, raw_disable_skip + 3, FuncId::EnableJumpNext);
                bind(&mut map, raw_disable_skip + 4, FuncId::DisableJumpNext);
                if raw_cancel_auto - raw_disable_skip >= 6 {
                    bind(&mut map, raw_disable_skip + 5, FuncId::WarningSkipScenarioEnd);
                }
            }
            bind(&mut map, raw_cancel_auto, FuncId::CancelAutoMode);
            bind(&mut map, raw_cancel_next_jump - 1, FuncId::CancelSkipMode);
            bind(&mut map, raw_cancel_next_jump, FuncId::CancelNextJump);
            if raw_cancel_next_jump + 3 < raw_set_visual {
                bind(&mut map, raw_cancel_next_jump + 1, FuncId::IsSkip);
                bind(&mut map, raw_cancel_next_jump + 2, FuncId::IsNextJump);
                bind(&mut map, raw_cancel_next_jump + 3, FuncId::IsQuickJump);
            }
            if raw_set_visual - raw_cancel_next_jump >= 5 {
                bind(&mut map, raw_set_visual - 2, FuncId::ReserveNovelNewLine);
                bind(&mut map, raw_set_visual - 1, FuncId::CreateMessageString);
            }
        }

        // 5. Visual CG / Transitions / Post-FX
        bind(&mut map, raw_set_visual, FuncId::SetVisual);
        bind(&mut map, raw_del_visual, FuncId::DelVisual);
        bind(&mut map, raw_del_visual + 1, FuncId::MoveVisual);
        bind(&mut map, raw_del_visual + 2, FuncId::ZoomVisual);
        bind(&mut map, raw_del_visual + 3, FuncId::ZoomExVisual);
        bind(&mut map, raw_del_visual + 4, FuncId::PinbokeVisual);
        bind(&mut map, raw_del_visual + 5, FuncId::FadeVisual);
        bind(&mut map, raw_del_visual + 6, FuncId::FlashVisual);
        bind(&mut map, raw_del_visual + 7, FuncId::FadeExVisual);
        bind(&mut map, raw_del_visual + 8, FuncId::MosaicVisual);
        bind(&mut map, raw_del_visual + 9, FuncId::ChangeFilterVisual);

        // Anchor on LAST 0-arg value-returning query in [rawDelVisual+10..rawDelVisual+26] = GETVISUALHEIGHT
        let mut raw_get_vis_height = -1;
        for id in (raw_del_visual + 10)..=(raw_del_visual + 26) {
            if let Some(cs) = sigs.get(&id) {
                if cs.has_argc(0) && cs.ret_val_count > 0 {
                    raw_get_vis_height = id;
                }
            }
        }
        let raw_get_vis_no = if raw_get_vis_height >= raw_del_visual + 12 {
            raw_get_vis_height - 2
        } else {
            raw_del_visual + 18
        };
        bind(&mut map, raw_get_vis_no - 8, FuncId::WaitVisual);
        bind(&mut map, raw_get_vis_no - 7, FuncId::WaitMoveVisual);
        bind(&mut map, raw_get_vis_no - 6, FuncId::WaitZoomVisual);
        bind(&mut map, raw_get_vis_no - 4, FuncId::WaitFadeVisual);
        bind(&mut map, raw_get_vis_no - 3, FuncId::WaitFlashVisual);
        bind(&mut map, raw_get_vis_no - 2, FuncId::WaitFadeExVisual);
        bind(&mut map, raw_get_vis_no - 1, FuncId::WaitMosaicVisual);
        bind(&mut map, raw_get_vis_no, FuncId::GetVisualNo);
        bind(&mut map, raw_get_vis_no + 1, FuncId::GetVisualWidth);
        bind(&mut map, raw_get_vis_no + 2, FuncId::GetVisualHeight);

        let raw_fade_in = raw_get_vis_no + 3;
        bind(&mut map, raw_fade_in, FuncId::FadeIn);
        bind(&mut map, raw_fade_in + 1, FuncId::FadeOut);
        bind(&mut map, raw_fade_in + 2, FuncId::FlashIn);
        bind(&mut map, raw_fade_in + 3, FuncId::FlashOut);
        bind(&mut map, raw_fade_in + 4, FuncId::AddIn);
        bind(&mut map, raw_fade_in + 5, FuncId::AddOut);
        bind(&mut map, raw_fade_in + 6, FuncId::CrossFade);
        bind(&mut map, raw_fade_in + 7, FuncId::ZoomFadeIn);
        bind(&mut map, raw_fade_in + 8, FuncId::ZoomFadeOut);
        bind(&mut map, raw_fade_in + 9, FuncId::ZoomFlashIn);
        bind(&mut map, raw_fade_in + 10, FuncId::ZoomFlashOut);
        bind(&mut map, raw_fade_in + 11, FuncId::ZoomAddIn);
        bind(&mut map, raw_fade_in + 12, FuncId::ZoomAddOut);
        bind(&mut map, raw_fade_in + 13, FuncId::ZoomCrossFade);
        bind(&mut map, raw_fade_in + 14, FuncId::RotateFadeIn);
        bind(&mut map, raw_fade_in + 15, FuncId::RotateFadeOut);
        bind(&mut map, raw_fade_in + 16, FuncId::RotateFlashIn);
        bind(&mut map, raw_fade_in + 17, FuncId::RotateFlashOut);
        bind(&mut map, raw_fade_in + 18, FuncId::RotateAddIn);
        bind(&mut map, raw_fade_in + 19, FuncId::RotateAddOut);
        bind(&mut map, raw_fade_in + 20, FuncId::RotateCrossFade);
        bind(&mut map, raw_fade_in + 21, FuncId::MosaicFadeIn);
        bind(&mut map, raw_fade_in + 22, FuncId::MosaicFadeOut);
        bind(&mut map, raw_fade_in + 23, FuncId::MosaicFlashIn);
        bind(&mut map, raw_fade_in + 24, FuncId::MosaicFlashOut);
        bind(&mut map, raw_fade_in + 25, FuncId::MosaicAddIn);
        bind(&mut map, raw_fade_in + 26, FuncId::MosaicAddOut);
        bind(&mut map, raw_fade_in + 27, FuncId::MosaicCrossFade);
        bind(&mut map, raw_fade_in + 28, FuncId::ScrollFadeIn);
        bind(&mut map, raw_fade_in + 29, FuncId::ScrollFadeOut);
        bind(&mut map, raw_fade_in + 30, FuncId::ScrollFlashIn);
        bind(&mut map, raw_fade_in + 31, FuncId::ScrollFlashOut);
        bind(&mut map, raw_fade_in + 32, FuncId::ScrollAddIn);
        bind(&mut map, raw_fade_in + 33, FuncId::ScrollAddOut);
        bind(&mut map, raw_fade_in + 34, FuncId::ScrollCrossFade);
        bind(&mut map, raw_fade_in + 35, FuncId::ScrollIn);
        bind(&mut map, raw_fade_in + 36, FuncId::ScrollOut);
        bind(&mut map, raw_fade_in + 37, FuncId::ScrollCross);

        let raw_set_stand = raw_del_stand - 2;
        let raw_get_scroll_x = raw_set_stand - 2;
        let raw_get_scroll_y = raw_set_stand - 1;
        bind(&mut map, raw_get_scroll_x, FuncId::GetScrollX);
        bind(&mut map, raw_get_scroll_y, FuncId::GetScrollY);

        let mut raw_wait_fade = find_first(
            &sigs,
            raw_fade_in + 30,
            raw_get_scroll_x - 20,
            |cs| cs.has_argc(0) && cs.ret_val_count == 0,
            -1,
        );
        let raw_fade = if raw_wait_fade > 0 {
            raw_wait_fade + 1
        } else {
            let rf = find_first(
                &sigs,
                raw_fade_in + 45,
                raw_get_scroll_x - 25,
                |cs| cs.has_argc(3) && cs.str_mask == 0,
                raw_get_scroll_x - 52,
            );
            raw_wait_fade = rf - 1;
            rf
        };
        bind(&mut map, raw_wait_fade - 1, FuncId::FadeOutAll);
        bind(&mut map, raw_wait_fade, FuncId::WaitFade);

        let fade_span = raw_wait_fade - raw_fade_in;
        if fade_span >= 55 {
            let raw_curtain = raw_fade_in + 38;
            let raw_rule = if fade_span >= 57 {
                raw_fade_in + 42
            } else {
                raw_fade_in + 40
            };
            bind(&mut map, raw_curtain, FuncId::CurtainFadeIn);
            bind(&mut map, raw_curtain + 1, FuncId::CurtainFadeOut);
            if fade_span >= 57 {
                bind(&mut map, raw_curtain + 2, FuncId::SideCurtainFadeIn);
                bind(&mut map, raw_curtain + 3, FuncId::SideCurtainFadeOut);
            }
            bind(&mut map, raw_rule, FuncId::RuleFadeIn);
            bind(&mut map, raw_rule + 1, FuncId::RuleFadeOut);
            bind(&mut map, raw_rule + 2, FuncId::RuleFlashIn);
            bind(&mut map, raw_rule + 3, FuncId::RuleFlashOut);
            bind(&mut map, raw_rule + 4, FuncId::RuleCrossFade);
            bind(&mut map, raw_rule + 5, FuncId::TurnFadeIn);
            bind(&mut map, raw_rule + 6, FuncId::TurnFlashOut);
            bind(&mut map, raw_rule + 7, FuncId::TurnFlashIn);
            bind(&mut map, raw_rule + 8, FuncId::TurnFadeOut);
            bind(&mut map, raw_rule + 9, FuncId::WaveFadeIn);
            bind(&mut map, raw_rule + 10, FuncId::WaveFadeOut);
            bind(&mut map, raw_rule + 11, FuncId::WaveFlashIn);
            bind(&mut map, raw_rule + 12, FuncId::WaveFlashOut);
            bind(&mut map, raw_rule + 13, FuncId::WaveCrossFade);
        }

        bind(&mut map, raw_fade, FuncId::Fade);
        bind(&mut map, raw_fade + 1, FuncId::Flash);
        bind(&mut map, raw_fade + 2, FuncId::FadeRGB);
        bind(&mut map, raw_fade + 3, FuncId::FlashRGB);
        bind(&mut map, raw_fade + 4, FuncId::Sepia);

        let raw_scroll = find_highest_calls(
            &sigs,
            raw_fade + 18,
            raw_get_scroll_x - 20,
            |cs| cs.has_argc(4) && cs.str_mask == 0,
            raw_get_scroll_x - 28,
        );
        // Anchor Shake..Blur backward from raw_scroll so legacy games without SepiaAlpha
        // (where raw_scroll - raw_fade == 23 instead of 24) never shift View/ViewCenter/Zoom.
        let has_sepia_alpha = (raw_scroll - raw_fade) >= 24;
        let raw_mono = if has_sepia_alpha {
            bind(&mut map, raw_fade + 5, FuncId::SepiaAlpha);
            raw_fade + 6
        } else {
            raw_fade + 5
        };
        bind(&mut map, raw_mono, FuncId::Mono);
        bind(&mut map, raw_mono + 1, FuncId::Negative);
        let raw_shake = raw_scroll - 16;
        bind(&mut map, raw_shake, FuncId::Shake);
        bind(&mut map, raw_shake + 1, FuncId::RasterX);
        bind(&mut map, raw_shake + 2, FuncId::RasterY);
        bind(&mut map, raw_shake + 3, FuncId::WaveX);
        bind(&mut map, raw_shake + 4, FuncId::WaveY);
        bind(&mut map, raw_shake + 5, FuncId::NoiseX);
        bind(&mut map, raw_shake + 6, FuncId::NoiseY);
        bind(&mut map, raw_scroll - 9, FuncId::Pinboke);
        bind(&mut map, raw_scroll - 8, FuncId::View);
        bind(&mut map, raw_scroll - 7, FuncId::ViewCenter);
        bind(&mut map, raw_scroll - 6, FuncId::Zoom);
        bind(&mut map, raw_scroll - 5, FuncId::Rotate);
        bind(&mut map, raw_scroll - 4, FuncId::Turn);
        bind(&mut map, raw_scroll - 3, FuncId::Blur);
        bind(&mut map, raw_scroll - 2, FuncId::BlurScroll);
        bind(&mut map, raw_scroll - 1, FuncId::BlurZoom);
        bind(&mut map, raw_scroll, FuncId::Scroll);
        bind(&mut map, raw_scroll + 1, FuncId::Mosaic);
        bind(&mut map, raw_scroll + 2, FuncId::SpeedLine);
        bind(&mut map, raw_scroll + 3, FuncId::RadialLine);
        bind(&mut map, raw_scroll + 4, FuncId::Clip);
        bind(&mut map, raw_scroll + 5, FuncId::BGColor);
        bind(&mut map, raw_scroll + 6, FuncId::ClearFilter);
        bind(&mut map, raw_scroll + 7, FuncId::WaitFilter);
        bind(&mut map, raw_scroll + 8, FuncId::WaitShake);
        bind(&mut map, raw_get_scroll_x - 13, FuncId::WaitPinboke);
        bind(&mut map, raw_get_scroll_x - 12, FuncId::WaitView);
        bind(&mut map, raw_get_scroll_x - 10, FuncId::WaitZoom);
        bind(&mut map, raw_get_scroll_x - 9, FuncId::WaitRotate);
        bind(&mut map, raw_get_scroll_x - 6, FuncId::WaitScroll);
        bind(&mut map, raw_get_scroll_x - 5, FuncId::WaitMosaic);

        // 6. Stands
        bind(&mut map, raw_set_stand, FuncId::SetStand);
        bind(&mut map, raw_del_stand - 1, FuncId::SetStandPos);
        bind(&mut map, raw_del_stand, FuncId::DelStand);
        bind(&mut map, raw_del_stand + 1, FuncId::ChangeStand);
        bind(&mut map, raw_del_stand + 2, FuncId::SetStandEx);
        bind(&mut map, raw_del_stand + 3, FuncId::SetStandPosEx);
        bind(&mut map, raw_del_stand + 4, FuncId::DelStandEx);
        let raw_move_stand = raw_del_stand + 5;
        bind(&mut map, raw_move_stand, FuncId::MoveStand);
        bind(&mut map, raw_del_stand + 6, FuncId::MoveAddStand);

        let raw_get_stand_no = find_first(
            &sigs,
            raw_move_stand + 30,
            raw_del_object - 10,
            |cs| cs.has_argc(1) && cs.ret_val_count > 0,
            raw_set_stand + 51,
        );
        bind(&mut map, raw_get_stand_no, FuncId::GetStandNo);
        bind(&mut map, raw_get_stand_no + 1, FuncId::GetStandCharNo);
        bind(&mut map, raw_get_stand_no + 2, FuncId::GetStandX);
        bind(&mut map, raw_get_stand_no + 3, FuncId::GetStandY);
        bind(&mut map, raw_get_stand_no + 4, FuncId::GetStandActX);
        bind(&mut map, raw_get_stand_no + 5, FuncId::GetStandActY);
        bind(&mut map, raw_get_stand_no + 6, FuncId::GetStandPosX);
        bind(&mut map, raw_get_stand_no + 7, FuncId::GetStandPosY);
        bind(&mut map, raw_get_stand_no + 8, FuncId::GetStandMoveX);
        bind(&mut map, raw_get_stand_no + 9, FuncId::GetStandMoveY);
        bind(&mut map, raw_get_stand_no + 12, FuncId::GetStandWidth);
        bind(&mut map, raw_get_stand_no + 13, FuncId::GetStandHeight);
        bind(&mut map, raw_get_stand_no + 14, FuncId::IsExistStand);

        let raw_wait_stand = find_first(
            &sigs,
            raw_move_stand + 20,
            raw_get_stand_no - 10,
            |cs| cs.has_argc(2) && cs.str_mask == 0,
            raw_get_stand_no - 18,
        );
        bind(&mut map, raw_wait_stand - 1, FuncId::ChangeFilterStand);
        bind(&mut map, raw_wait_stand, FuncId::WaitStand);
        bind(&mut map, raw_wait_stand + 1, FuncId::WaitMoveStand);
        bind(&mut map, raw_wait_stand + 2, FuncId::WaitMoveAddStand);
        bind(&mut map, raw_wait_stand + 3, FuncId::WaitZoomStand);
        bind(&mut map, raw_wait_stand + 5, FuncId::WaitRotateStand);
        bind(&mut map, raw_wait_stand + 9, FuncId::WaitShakeStand);
        bind(&mut map, raw_get_stand_no - 3, FuncId::WaitFadeStand);

        let raw_shake_stand = find_first(
            &sigs,
            raw_move_stand + 5,
            raw_wait_stand - 4,
            |cs| cs.has_argc(7) && cs.str_mask == 0,
            raw_move_stand + 11,
        );
        bind(&mut map, raw_shake_stand, FuncId::ShakeStand);

        let raw_zoom_stand = find_first(
            &sigs,
            raw_move_stand + 2,
            raw_shake_stand - 1,
            |cs| cs.has_argc(6) && cs.str_mask == 0,
            raw_move_stand + 3,
        );
        // Older NeXAS builds lack ViewStand right before ZoomStand; never overwrite MoveAddStand.
        if raw_zoom_stand - 1 > raw_move_stand + 1 {
            bind(&mut map, raw_zoom_stand - 1, FuncId::ViewStand);
        }
        bind(&mut map, raw_zoom_stand, FuncId::ZoomStand);
        if raw_zoom_stand + 1 < raw_shake_stand {
            bind(&mut map, raw_zoom_stand + 1, FuncId::ZoomCycleStand);
        }
        if raw_zoom_stand + 2 < raw_shake_stand {
            bind(&mut map, raw_zoom_stand + 2, FuncId::RotateStand);
        }
        if raw_zoom_stand + 3 < raw_shake_stand {
            bind(&mut map, raw_zoom_stand + 3, FuncId::RotateSpeedStand);
        }
        if raw_zoom_stand + 4 < raw_shake_stand {
            bind(&mut map, raw_zoom_stand + 4, FuncId::RotateCycleStand);
        }
        if raw_zoom_stand + 5 < raw_shake_stand {
            bind(&mut map, raw_zoom_stand + 5, FuncId::TurnStand);
        }
        if raw_zoom_stand + 6 < raw_shake_stand {
            bind(&mut map, raw_zoom_stand + 6, FuncId::TurnSpeedStand);
        }
        if raw_zoom_stand + 7 < raw_shake_stand {
            bind(&mut map, raw_zoom_stand + 7, FuncId::TurnCycleStand);
        }

        let raw_fade_stand = find_first(
            &sigs,
            raw_shake_stand + 1,
            raw_wait_stand - 1,
            |cs| cs.has_argc(6) && cs.str_mask == 0,
            raw_wait_stand - 6,
        );
        let stand_fx = [
            FuncId::RasterXStand,
            FuncId::RasterYStand,
            FuncId::WaveXStand,
            FuncId::WaveYStand,
            FuncId::NoiseXStand,
            FuncId::NoiseYStand,
            FuncId::PinbokeStand,
            FuncId::AfterimageStand,
        ];
        for (i, &fid) in stand_fx.iter().enumerate() {
            let id = raw_shake_stand + 1 + i as i32;
            if id < raw_fade_stand {
                bind(&mut map, id, fid);
            }
        }
        bind(&mut map, raw_fade_stand, FuncId::FadeStand);
        bind(&mut map, raw_fade_stand + 1, FuncId::BlinkStand);
        bind(&mut map, raw_fade_stand + 2, FuncId::MosaicStand);

        // 7. Face / Objects / ObjectGroups / CallObjects / Planes
        let raw_set_object = find_first(
            &sigs,
            raw_del_object - 16,
            raw_del_object - 10,
            |cs| cs.has_argc(9) && cs.str_mask == 0x002,
            raw_del_object - 14,
        );
        let raw_show_face = find_first(
            &sigs,
            raw_get_stand_no + 15,
            raw_set_object - 1,
            |cs| cs.has_argc(8) && cs.str_mask == 0,
            raw_set_object - 4,
        );
        let raw_async_stand = raw_get_stand_no + 15;
        let async_stand_span = raw_show_face - raw_async_stand;
        if async_stand_span >= 16 {
            bind(&mut map, raw_async_stand, FuncId::ClearAsyncStand);
            let s_off = if async_stand_span >= 17 {
                bind(&mut map, raw_async_stand + 1, FuncId::ClearTaskAsyncStand);
                2
            } else {
                1
            };
            let stand_tasks = [
                FuncId::StartAsyncStand,
                FuncId::EndAsyncStand,
                FuncId::MoveTaskAsyncStand,
                FuncId::MoveAddTaskAsyncStand,
                FuncId::ZoomTaskAsyncStand,
                FuncId::RotateTaskAsyncStand,
                FuncId::TurnTaskAsyncStand,
                FuncId::ShakeTaskAsyncStand,
                FuncId::FadeTaskAsyncStand,
                FuncId::SleepTaskAsyncStand,
                FuncId::SleepRandomTaskAsyncStand,
                FuncId::JumpTaskAsyncStand,
                FuncId::StopTaskAsyncStand,
                FuncId::DelTaskAsyncStand,
                FuncId::WaitEndAsyncStand,
            ];
            for (i, &fid) in stand_tasks.iter().enumerate() {
                let id = raw_async_stand + s_off + i as i32;
                if id < raw_show_face {
                    bind(&mut map, id, fid);
                }
            }
        }
        bind(&mut map, raw_show_face, FuncId::ShowFace);
        if raw_show_face + 1 < raw_set_object {
            bind(&mut map, raw_show_face + 1, FuncId::HideFace);
        }
        if raw_show_face + 2 < raw_set_object {
            bind(&mut map, raw_show_face + 2, FuncId::EnableFaceFilter);
        }
        if raw_show_face + 3 < raw_set_object {
            bind(&mut map, raw_show_face + 3, FuncId::DisableFaceFilter);
        }

        bind(&mut map, raw_set_object, FuncId::SetObject);
        bind(&mut map, raw_set_object + 1, FuncId::SetAnimeObject);
        bind(&mut map, raw_set_object + 2, FuncId::SetSpriteObject);
        bind(&mut map, raw_set_object + 3, FuncId::SetFontObject);
        bind(&mut map, raw_set_object + 4, FuncId::SetStringObject);
        bind(&mut map, raw_set_object + 5, FuncId::SetCharCodeObject);
        bind(&mut map, raw_set_object + 6, FuncId::SetFillObject);
        bind(&mut map, raw_set_object + 7, FuncId::SetCopyObject);
        bind(&mut map, raw_set_object + 8, FuncId::SetCopyStandObject);
        bind(&mut map, raw_set_object + 9, FuncId::SetCopyScreenObject);

        let raw_set_vis_obj = find_first(
            &sigs,
            raw_set_object + 7,
            raw_del_object - 2,
            |cs| cs.has_argc(9) && cs.str_mask == 0,
            if raw_del_object - raw_set_object >= 13 {
                raw_del_object - 4
            } else {
                raw_del_object - 3
            },
        );
        bind(&mut map, raw_set_vis_obj, FuncId::SetVisualObject);
        bind(&mut map, raw_set_vis_obj + 1, FuncId::SetStandObject);
        if raw_del_object - raw_set_vis_obj >= 4 {
            bind(&mut map, raw_set_vis_obj + 2, FuncId::SetFaceObject);
        }
        bind(&mut map, raw_del_object - 1, FuncId::SetMovieObject);
        bind(&mut map, raw_del_object, FuncId::DelObject);

        let raw_move_object = find_first(
            &sigs,
            raw_del_object + 1,
            raw_del_object + 4,
            |cs| cs.has_argc(6) && cs.str_mask == 0,
            raw_del_object + 3,
        );
        bind(&mut map, raw_move_object, FuncId::MoveObject);
        bind(&mut map, raw_move_object + 1, FuncId::MoveAddObject);

        let raw_rotate_object = find_first(
            &sigs,
            raw_move_object + 4,
            raw_move_object + 12,
            |cs| cs.has_argc(5) && cs.str_mask == 0,
            raw_move_object + 8,
        );
        let raw_zoom_object = raw_rotate_object - 2;
        if raw_zoom_object - raw_move_object >= 6 {
            bind(&mut map, raw_move_object + 2, FuncId::MoveAddExObject);
        }
        if raw_zoom_object - 1 > raw_move_object + 1 {
            bind(&mut map, raw_zoom_object - 1, FuncId::ViewObject);
        }
        bind(&mut map, raw_zoom_object, FuncId::ZoomObject);
        bind(&mut map, raw_zoom_object + 1, FuncId::ZoomCycleObject);
        if raw_zoom_object - 2 > raw_move_object + 1 {
            bind(&mut map, raw_zoom_object - 3, FuncId::MoveSpeedObject);
            bind(&mut map, raw_zoom_object - 2, FuncId::MoveVectorObject);
        }
        bind(&mut map, raw_rotate_object, FuncId::RotateObject);
        bind(&mut map, raw_rotate_object + 1, FuncId::RotateSpeedObject);

        let raw_button_object = find_first(
            &sigs,
            raw_rotate_object + 15,
            raw_del_obj_group - 25,
            |cs| cs.has_argc(5) && cs.str_mask == 0x002,
            raw_rotate_object + 34,
        );
        let raw_fade_object = find_highest_calls(
            &sigs,
            raw_rotate_object + 12,
            raw_button_object - 2,
            |cs| cs.has_argc(6) && cs.str_mask == 0,
            raw_rotate_object + 15,
        );
        let raw_shake_object = find_first(
            &sigs,
            raw_rotate_object + 3,
            raw_fade_object - 1,
            |cs| cs.has_argc(7) && cs.str_mask == 0,
            raw_rotate_object + 6,
        );
        if raw_rotate_object + 2 < raw_shake_object {
            bind(&mut map, raw_rotate_object + 2, FuncId::RotateCycleObject);
        }
        if raw_rotate_object + 3 < raw_shake_object {
            bind(&mut map, raw_rotate_object + 3, FuncId::TurnObject);
        }
        if raw_rotate_object + 4 < raw_shake_object {
            bind(&mut map, raw_rotate_object + 4, FuncId::TurnSpeedObject);
        }
        if raw_rotate_object + 5 < raw_shake_object {
            bind(&mut map, raw_rotate_object + 5, FuncId::TurnCycleObject);
        }
        bind(&mut map, raw_shake_object, FuncId::ShakeObject);
        let obj_fx = [
            FuncId::RasterXObject,
            FuncId::RasterYObject,
            FuncId::WaveXObject,
            FuncId::WaveYObject,
            FuncId::NoiseXObject,
            FuncId::NoiseYObject,
            FuncId::PinbokeObject,
            FuncId::AfterimageObject,
        ];
        for (i, &fid) in obj_fx.iter().enumerate() {
            let id = raw_shake_object + 1 + i as i32;
            if id < raw_fade_object {
                bind(&mut map, id, fid);
            }
        }
        bind(&mut map, raw_fade_object, FuncId::FadeObject);
        // Between FadeObject and MosaicObject/ClipObject:
        // - Legacy (Ai Kiss, Aonatsu, span = 9): FadeObject(+0), BlinkObject(+1), MosaicObject(+2), ClipObject(+3)...
        // - Mid (Seifuku, span = 17): FadeObject(+0), FadeFilter(+1), Blink(+2), Mosaic(+3), Clip(+4)...
        // - Modern (Seifuku2.5/Nekura, span = 18..19): FadeObject(+0), FadeFilter(+1), ScreenBlend(+2), Blink(+3), Mosaic(+4), Clip(+5)...
        let raw_se_play_obj = find_first(
            &sigs,
            raw_fade_object + 2,
            raw_button_object - 6,
            |cs| cs.has_argc(6) && (cs.str_mask & 0x004) != 0,
            -1,
        );
        let mut raw_clip_object = find_first(
            &sigs,
            raw_fade_object + 1,
            raw_button_object - 3,
            |cs| (cs.has_argc(9) || cs.has_argc(8)) && cs.str_mask == 0,
            -1,
        );
        if raw_clip_object < 0 && raw_se_play_obj > raw_fade_object + 2 {
            raw_clip_object = raw_se_play_obj - 1;
        }
        if raw_clip_object > 0 {
            bind(&mut map, raw_clip_object, FuncId::ClipObject);
            if raw_clip_object - 1 > raw_fade_object {
                bind(&mut map, raw_clip_object - 1, FuncId::MosaicObject);
            }
            if raw_clip_object - 2 > raw_fade_object {
                bind(&mut map, raw_clip_object - 2, FuncId::BlinkObject);
            }
            if raw_clip_object - raw_fade_object >= 4 {
                bind(&mut map, raw_fade_object + 1, FuncId::FadeFilterObject);
            }
            if raw_clip_object - raw_fade_object >= 5 {
                bind(&mut map, raw_fade_object + 2, FuncId::ScreenBlendObject);
            }
        } else {
            // If ClipObject was never called in scripts (e.g. Aonatsu / Nekura), detect BlinkObject
            // by signature (5 non-string ints right after FadeObject..+3) or span.
            let raw_blink = find_first(
                &sigs,
                raw_fade_object + 1,
                (raw_fade_object + 3).min(raw_button_object - 3),
                |cs| cs.has_argc(5) && cs.str_mask == 0 && cs.ret_val_count == 0,
                -1,
            );
            if raw_blink > 0 {
                bind(&mut map, raw_blink, FuncId::BlinkObject);
                if raw_blink + 2 < raw_button_object - 4 {
                    raw_clip_object = raw_blink + 2;
                    bind(&mut map, raw_blink + 1, FuncId::MosaicObject);
                    bind(&mut map, raw_clip_object, FuncId::ClipObject);
                }
                if raw_blink - raw_fade_object >= 2 {
                    bind(&mut map, raw_fade_object + 1, FuncId::FadeFilterObject);
                }
                if raw_blink - raw_fade_object >= 3 {
                    bind(&mut map, raw_fade_object + 2, FuncId::ScreenBlendObject);
                }
            } else if raw_button_object - raw_fade_object >= 11 {
                bind(&mut map, raw_fade_object + 1, FuncId::FadeFilterObject);
            }
        }

        // ChangeObject(id, time, string_file, ...) MUST have a string argument at index 2 (str_mask & 0x4).
        let raw_change_object = find_first(
            &sigs,
            raw_fade_object + 1,
            raw_button_object - 3,
            |cs| cs.has_argc(4) && (cs.str_mask & 0x004) != 0,
            -1,
        );
        let se_obj_slot = if raw_se_play_obj > 0 {
            raw_se_play_obj
        } else if raw_clip_object > 0
            && ((raw_change_object > 0 && raw_change_object - raw_clip_object >= 6)
                || (raw_change_object < 0 && raw_button_object - raw_clip_object >= 12))
        {
            raw_clip_object + 1
        } else {
            -1
        };
        if se_obj_slot > 0 {
            bind(&mut map, se_obj_slot, FuncId::SEPlayObject);
            if se_obj_slot + 3 < raw_button_object - 2 {
                bind(&mut map, se_obj_slot + 1, FuncId::ScrollLinkObject);
                bind(&mut map, se_obj_slot + 2, FuncId::BGMLinkObject);
                bind(&mut map, se_obj_slot + 3, FuncId::RotateLinkObject);
            }
        }
        if raw_change_object > 0 {
            bind(&mut map, raw_change_object, FuncId::ChangeObject);
            if raw_change_object - 1 > raw_fade_object {
                bind(&mut map, raw_change_object - 1, FuncId::MirrorObject);
            }
            if raw_change_object + 1 < raw_button_object - 2 {
                bind(&mut map, raw_change_object + 1, FuncId::ChangeVisualObjectNo);
            }
            if raw_change_object + 2 < raw_button_object - 2 {
                bind(&mut map, raw_change_object + 2, FuncId::ChangeStandObjectNo);
            }
            if raw_change_object + 3 < raw_button_object - 2 {
                bind(&mut map, raw_change_object + 3, FuncId::ChangeFilterObject);
            }
            if raw_button_object - raw_change_object >= 8 {
                bind(&mut map, raw_change_object + 4, FuncId::ChangeBlureObject);
                bind(&mut map, raw_change_object + 5, FuncId::DeleteFilterObject);
            }
        } else {
            // Find MirrorObject(id, mx, my): 3-arg non-string call right before ChangeObject / TileObject
            let mut raw_mirror = -1;
            for id in (raw_fade_object + 2)..(raw_button_object - 2) {
                if let Some(cs) = sigs.get(&id) {
                    if cs.has_argc(3) && cs.str_mask == 0 {
                        raw_mirror = id;
                    }
                }
            }
            if raw_mirror > 0 {
                bind(&mut map, raw_mirror, FuncId::MirrorObject);
            } else if raw_button_object - raw_fade_object >= 17 {
                // Modern engine where neither ChangeObject nor MirrorObject was called in scripts
                let fallback_mirror = if raw_button_object - raw_fade_object >= 19 {
                    raw_button_object - 9
                } else {
                    raw_button_object - 8
                };
                bind(&mut map, fallback_mirror, FuncId::MirrorObject);
            }
        }
        // 2019-2021 engines (Ai Kiss, Aonatsu, KeikenZero: ButtonObject - FadeObject == 9) have no
        // TileObject yet; the slot right before HideObject is MirrorObject (hundreds of 3-arg calls
        // flipping PlanePattern masks and FeelIcon SPMs). Later engines moved MirrorObject earlier.
        if raw_button_object - raw_fade_object <= 11 {
            bind(&mut map, raw_button_object - 2, FuncId::MirrorObject);
        } else {
            bind(&mut map, raw_button_object - 2, FuncId::TileObject);
        }
        bind(&mut map, raw_button_object - 1, FuncId::HideObject);
        bind(&mut map, raw_button_object, FuncId::ButtonObject);
        bind(
            &mut map,
            raw_button_object + 1,
            FuncId::DisableSystemSEButtonObject,
        );

        let raw_search_empty_obj = find_first(
            &sigs,
            raw_button_object + 15,
            raw_del_obj_group - 2,
            |cs| cs.has_argc(3) && cs.str_mask == 0 && cs.ret_val_count > 0,
            -1,
        );
        let raw_is_exist_obj = if raw_search_empty_obj > 0 {
            raw_search_empty_obj - 1
        } else {
            find_first(
                &sigs,
                raw_button_object + 25,
                raw_del_obj_group - 3,
                |cs| cs.has_argc(1) && cs.ret_val_count > 0,
                raw_del_obj_group - 25,
            )
        };
        bind(&mut map, raw_is_exist_obj, FuncId::IsExistObject);
        let raw_hit_check_obj = raw_is_exist_obj + 2;
        if raw_hit_check_obj < raw_del_obj_group - 1 {
            bind(&mut map, raw_is_exist_obj + 1, FuncId::SearchEmptyObject);
            bind(&mut map, raw_hit_check_obj, FuncId::HitCheckObject);
        }

        // AsyncObject task functions sit between HitCheckObject and SetObjectGroup (protdef.h:4580..4780):
        // - Mid-gen (AQUARIUM, Seifuku 1, Mayoigo, Seifuku 2/2.5): 19 slots (no ClearTaskAsyncObject or MoveAddExTaskAsyncObject)
        // - Modern (Nekura / protdef.h): 21 slots (with ClearTaskAsyncObject + MoveAddExTaskAsyncObject)
        let raw_set_obj_group = raw_del_obj_group - 1;
        let raw_async_obj = raw_hit_check_obj + 1;
        let async_obj_span = raw_set_obj_group - raw_async_obj;
        if async_obj_span >= 19 {
            let mut cur = raw_async_obj;
            bind(&mut map, cur, FuncId::ClearAsyncObject);
            cur += 1;
            let has_clear_task = if async_obj_span >= 21 {
                true
            } else if async_obj_span == 19 {
                false
            } else {
                !sigs.get(&cur).is_some_and(|cs| cs.has_argc(1))
                    && !pe
                        .as_ref()
                        .and_then(|p| p.builtin_thunks.get(cur as usize))
                        .is_some_and(|t| t.min_argc == 1)
            };
            if has_clear_task {
                bind(&mut map, cur, FuncId::ClearTaskAsyncObject);
                cur += 1;
            }
            bind(&mut map, cur, FuncId::StartAsyncObject);
            cur += 1;
            bind(&mut map, cur, FuncId::EndAsyncObject);
            cur += 1;
            bind(&mut map, cur, FuncId::MoveTaskAsyncObject);
            cur += 1;
            bind(&mut map, cur, FuncId::MoveAddTaskAsyncObject);
            cur += 1;
            if raw_set_obj_group - cur >= 15 {
                bind(&mut map, cur, FuncId::MoveAddExTaskAsyncObject);
                cur += 1;
            }
            let obj_tasks = [
                FuncId::ZoomTaskAsyncObject,
                FuncId::RotateTaskAsyncObject,
                FuncId::TurnTaskAsyncObject,
                FuncId::ShakeTaskAsyncObject,
                FuncId::FadeTaskAsyncObject,
                FuncId::HideTaskAsyncObject,
                FuncId::AnimeTaskAsyncObject,
                FuncId::SEPlayTaskAsyncObject,
                FuncId::SleepTaskAsyncObject,
                FuncId::SleepRandomTaskAsyncObject,
                FuncId::JumpTaskAsyncObject,
                FuncId::StopTaskAsyncObject,
                FuncId::DelTaskAsyncObject,
                FuncId::WaitEndAsyncObject,
            ];
            for (i, &fid) in obj_tasks.iter().enumerate() {
                let id = cur + i as i32;
                if id < raw_set_obj_group {
                    bind(&mut map, id, fid);
                }
            }
        }

        // Legacy engines (ButtonObject - FadeObject <= 11) end the object query block with
        // GetObjectX..GetObjectHeight (8 slots) right before IsExistObject; modern engines add
        // GetObjectZoomX/Y + GetObjectFadeType/Param (12 slots). Anchor deterministically instead of
        // searching for 1-arg queries, which can hit GetObjectAnimeNo/Max by accident.
        let legacy_obj_block = raw_button_object - raw_fade_object <= 11;
        let raw_get_obj_x = if legacy_obj_block {
            raw_is_exist_obj - 8
        } else {
            raw_is_exist_obj - 12
        };
        if legacy_obj_block {
            // Ai Kiss/Aonatsu: Origin, ZoomCenter, RotateCenter, SetObjectAnimeNo, GetObjectAnimeNo, GetObjectX
            // KeikenZero adds GetObjectAnimeMax before GetObjectX.
            let raw_origin_legacy = raw_button_object + 24;
            bind(&mut map, raw_origin_legacy + 3, FuncId::SetObjectAnimeNo);
            bind(&mut map, raw_origin_legacy + 4, FuncId::GetObjectAnimeNo);
            if raw_get_obj_x - raw_origin_legacy >= 6 {
                bind(&mut map, raw_origin_legacy + 5, FuncId::GetObjectAnimeMax);
            }
        } else {
            bind(&mut map, raw_get_obj_x - 3, FuncId::SetObjectAnimeNo);
            bind(&mut map, raw_get_obj_x - 2, FuncId::GetObjectAnimeNo);
            bind(&mut map, raw_get_obj_x - 1, FuncId::GetObjectAnimeMax);
        }
        bind(&mut map, raw_get_obj_x, FuncId::GetObjectX);
        bind(&mut map, raw_get_obj_x + 1, FuncId::GetObjectY);
        bind(&mut map, raw_get_obj_x + 2, FuncId::GetObjectActX);
        bind(&mut map, raw_get_obj_x + 3, FuncId::GetObjectActY);
        bind(&mut map, raw_get_obj_x + 4, FuncId::GetObjectOriginX);
        bind(&mut map, raw_get_obj_x + 5, FuncId::GetObjectOriginY);
        bind(&mut map, raw_get_obj_x + 6, FuncId::GetObjectWidth);
        bind(&mut map, raw_get_obj_x + 7, FuncId::GetObjectHeight);
        let raw_origin = if legacy_obj_block {
            raw_button_object + 24
        } else {
            raw_get_obj_x - 8
        };
        let raw_stop_obj = raw_origin - 1;
        bind(&mut map, raw_stop_obj, FuncId::StopObject);
        bind(&mut map, raw_origin, FuncId::SetObjectOrigin);
        bind(&mut map, raw_origin + 1, FuncId::SetObjectZoomCenter);
        bind(&mut map, raw_origin + 2, FuncId::SetObjectRotateCenter);
        if raw_is_exist_obj - raw_get_obj_x >= 11 {
            bind(&mut map, raw_is_exist_obj - 4, FuncId::GetObjectZoomX);
            bind(&mut map, raw_is_exist_obj - 3, FuncId::GetObjectZoomY);
            bind(&mut map, raw_is_exist_obj - 2, FuncId::GetObjectFadeType);
            bind(&mut map, raw_is_exist_obj - 1, FuncId::GetObjectFadeParam);
        } else if raw_is_exist_obj - raw_get_obj_x >= 10 {
            bind(&mut map, raw_is_exist_obj - 2, FuncId::GetObjectZoomX);
            bind(&mut map, raw_is_exist_obj - 1, FuncId::GetObjectZoomY);
        }

        // Exact ButtonObject..SetObjectOrigin dispatch across ALL NeXAS engine generations
        // (verified 1:1 against Script/protdef.h and all 5 VNs):
        //  1) origin_span <= 25 (legacy: Ai Kiss / Aonatsu, span=24):
        //     No IsEnableButton, no LoopEnd/Pause/ResumeAnimeObject, no WaitAnimeObject/WaitViewObject.
        //     +2=SetAttributeObject, +3=SetVolumeMovieObject, +4=WaitObject, +5=WaitMoveObject..+20=WaitFadeObject, +23=StopObject.
        //  2) 26..=32 (mid-gen: Seifuku span=30, Seifuku2.5 span=31):
        //     Has IsEnableButton(+2), SetAttributeObject(+3), SetVolumeMovieObject(+4);
        //     Omits LoopEnd/Pause/ResumeAnimeObject (verified by +6/+7 having argc!=1), so +5=WaitObject, +6=WaitAnimeObject, +7=WaitMoveObject..+23=WaitFadeObject.
        //  3) origin_span >= 33 (modern protdef.h: Nekura span=34):
        //     +2=IsEnableButton, +3=SetAttributeObject, +4=SetVolumeMovieObject,
        //     +5=SkipAnimeObject, +6=PauseAnimeObject, +7=ResumeAnimeObject,
        //     +8=WaitObject, +9=WaitAnimeObject, +10=WaitMoveObject..+26=WaitFadeObject, +32=WaitMovieObject.
        let origin_span = raw_origin - raw_button_object;
        if origin_span <= 25 {
            bind(&mut map, raw_button_object + 2, FuncId::SetAttributeObject);
            bind(&mut map, raw_button_object + 3, FuncId::SetVolumeMovieObject);
            let legacy_waits = [
                FuncId::WaitObject,           // +4
                FuncId::WaitMoveObject,       // +5
                FuncId::WaitMoveSpeedObject,  // +6
                FuncId::WaitMoveVectorObject, // +7
                FuncId::WaitMoveAddObject,    // +8
                FuncId::WaitZoomObject,       // +9
                FuncId::WaitRotateObject,     // +10
                FuncId::WaitRotateObject,     // +11 WaitRotateSpeedObject
                FuncId::WaitObject,           // +12 WaitTurnObject
                FuncId::WaitObject,           // +13 WaitTurnSpeedObject
                FuncId::WaitShakeObject,      // +14
                FuncId::WaitObject,           // +15 WaitRasterObject
                FuncId::WaitObject,           // +16 WaitWaveObject
                FuncId::WaitObject,           // +17 WaitNoiseObject
                FuncId::WaitObject,           // +18 WaitPinbokeObject
                FuncId::WaitObject,           // +19 WaitAfterimageObject
                FuncId::WaitFadeObject,       // +20
                FuncId::WaitObject,           // +21 WaitMosaicObject
                FuncId::WaitObject,           // +22 WaitClipObject
            ];
            for (i, &fid) in legacy_waits.iter().enumerate() {
                let id = raw_button_object + 4 + i as i32;
                if id < raw_stop_obj {
                    bind(&mut map, id, fid);
                }
            }
        } else {
            bind(&mut map, raw_button_object + 2, FuncId::IsEnableButton);
            bind(&mut map, raw_button_object + 3, FuncId::SetAttributeObject);
            bind(&mut map, raw_button_object + 4, FuncId::SetVolumeMovieObject);

            // PauseAnimeObject(+6) & ResumeAnimeObject(+7) take 1 arg; if +6/+7 take 2 args (or span < 33)
            // then LoopEnd/Pause/ResumeAnimeObject are absent and WaitObject sits directly at +5.
            let has_anime_ctrl = origin_span >= 33
                || sigs.get(&(raw_button_object + 6)).is_some_and(|cs| cs.has_argc(1) && !cs.has_argc(2))
                || sigs.get(&(raw_button_object + 7)).is_some_and(|cs| cs.has_argc(1) && !cs.has_argc(2));
            let raw_wait_obj = if has_anime_ctrl {
                bind(&mut map, raw_button_object + 5, FuncId::SkipAnimeObject);
                bind(&mut map, raw_button_object + 6, FuncId::PauseAnimeObject);
                bind(&mut map, raw_button_object + 7, FuncId::ResumeAnimeObject);
                raw_button_object + 8
            } else {
                raw_button_object + 5
            };
            let wait_seq = [
                FuncId::WaitObject,           // +0
                FuncId::WaitAnimeObject,      // +1
                FuncId::WaitMoveObject,       // +2
                FuncId::WaitMoveSpeedObject,  // +3
                FuncId::WaitMoveVectorObject, // +4
                FuncId::WaitMoveAddObject,    // +5
                FuncId::WaitViewObject,       // +6
                FuncId::WaitZoomObject,       // +7
                FuncId::WaitRotateObject,     // +8
                FuncId::WaitRotateObject,     // +9  WaitRotateSpeedObject
                FuncId::WaitObject,           // +10 WaitTurnObject
                FuncId::WaitObject,           // +11 WaitTurnSpeedObject
                FuncId::WaitShakeObject,      // +12
                FuncId::WaitObject,           // +13 WaitRasterObject
                FuncId::WaitObject,           // +14 WaitWaveObject
                FuncId::WaitObject,           // +15 WaitNoiseObject
                FuncId::WaitObject,           // +16 WaitPinbokeObject
                FuncId::WaitObject,           // +17 WaitAfterimageObject
                FuncId::WaitFadeObject,       // +18
            ];
            for (i, &fid) in wait_seq.iter().enumerate() {
                let id = raw_wait_obj + i as i32;
                if id < raw_stop_obj {
                    bind(&mut map, id, fid);
                }
            }
            if raw_stop_obj - 1 > raw_wait_obj + 18 {
                bind(&mut map, raw_stop_obj - 1, FuncId::WaitMovieObject);
            }
        }

        // Object groups
        bind(&mut map, raw_del_obj_group - 1, FuncId::SetObjectGroup);
        bind(&mut map, raw_del_obj_group, FuncId::DelObjectGroup);
        bind(&mut map, raw_del_obj_group + 1, FuncId::IntervalObjectGroup);
        bind(&mut map, raw_del_obj_group + 2, FuncId::ClipObjectGroup);
        bind(&mut map, raw_del_obj_group + 3, FuncId::MoveObjectGroup);
        bind(
            &mut map,
            raw_del_obj_group + 4,
            FuncId::MoveSpeedObjectGroup,
        );
        bind(
            &mut map,
            raw_del_obj_group + 5,
            FuncId::MoveVectorObjectGroup,
        );
        bind(&mut map, raw_del_obj_group + 6, FuncId::ZoomObjectGroup);
        bind(&mut map, raw_del_obj_group + 7, FuncId::RotateObjectGroup);
        bind(
            &mut map,
            raw_del_obj_group + 8,
            FuncId::RotateSpeedObjectGroup,
        );
        bind(&mut map, raw_del_obj_group + 9, FuncId::ShakeObjectGroup);
        bind(&mut map, raw_del_obj_group + 10, FuncId::FadeObjectGroup);
        bind(
            &mut map,
            raw_del_obj_group + 11,
            FuncId::RotateLinkObjectGroup,
        );
        bind(&mut map, raw_del_obj_group + 12, FuncId::IsExistObjectGroup);
        bind(
            &mut map,
            raw_del_obj_group + 13,
            FuncId::SearchEmptyObjectGroup,
        );

        let raw_bgm_play = raw_bgm_fade_out - 2;
        let raw_get_plane_no = find_first(
            &sigs,
            raw_bgm_play - 3,
            raw_bgm_play - 1,
            |cs| cs.has_argc(0) && cs.ret_val_count > 0,
            raw_bgm_play - 2,
        );
        bind(&mut map, raw_get_plane_no - 9, FuncId::SetCallObject);
        bind(&mut map, raw_get_plane_no - 8, FuncId::DelCallObject);
        bind(&mut map, raw_get_plane_no - 7, FuncId::IsExistCallObject);
        bind(&mut map, raw_get_plane_no - 6, FuncId::SetPlane);
        bind(&mut map, raw_get_plane_no - 5, FuncId::DelPlane);
        bind(&mut map, raw_get_plane_no - 4, FuncId::ShowPlane);
        bind(&mut map, raw_get_plane_no - 3, FuncId::HidePlane);
        bind(&mut map, raw_get_plane_no - 2, FuncId::MovePlane);
        bind(&mut map, raw_get_plane_no - 1, FuncId::WaitPlane);
        bind(&mut map, raw_get_plane_no, FuncId::GetPlaneNo);
        if raw_get_plane_no + 1 < raw_bgm_play {
            bind(&mut map, raw_get_plane_no + 1, FuncId::GetPlaneCount);
        }

        // 8. Audio & Strings
        bind(&mut map, raw_bgm_play, FuncId::BGMPlay);
        bind(&mut map, raw_bgm_fade_out - 1, FuncId::BGMFadePlay);
        bind(&mut map, raw_bgm_fade_out, FuncId::BGMFadeOut);
        bind(&mut map, raw_bgm_fade_out + 1, FuncId::BGMFade);
        bind(&mut map, raw_bgm_fade_out + 2, FuncId::BGMSyncCrossFade);
        bind(&mut map, raw_bgm_fade_out + 3, FuncId::BGMLoop);
        bind(&mut map, raw_bgm_fade_out + 4, FuncId::BGMPan);
        bind(&mut map, raw_bgm_fade_out + 5, FuncId::BGMSpeed);
        bind(&mut map, raw_wait_bgm - 2, FuncId::BGMStop);
        bind(&mut map, raw_wait_bgm - 1, FuncId::BGMRestart);
        bind(&mut map, raw_wait_bgm, FuncId::WaitBGM);
        bind(&mut map, raw_wait_bgm + 1, FuncId::GetBGMNo);

        bind(&mut map, raw_se_stop - 7, FuncId::SEPlay);
        bind(&mut map, raw_se_stop - 6, FuncId::SELoopPlay);
        bind(&mut map, raw_se_stop - 5, FuncId::SEFadePlay);
        bind(&mut map, raw_se_stop - 4, FuncId::SEFadeOut);
        bind(&mut map, raw_se_stop - 3, FuncId::SEFade);
        bind(&mut map, raw_se_stop - 2, FuncId::SEPan);
        bind(&mut map, raw_se_stop - 1, FuncId::SESpeed);
        bind(&mut map, raw_se_stop, FuncId::SEStop);
        bind(&mut map, raw_se_stop + 1, FuncId::WaitSE);
        bind(&mut map, raw_se_stop + 2, FuncId::IsExistSE);
        bind(&mut map, raw_se_stop + 3, FuncId::SystemSEPlay);
        bind(&mut map, raw_se_stop + 4, FuncId::SystemSEStop);
        bind(&mut map, raw_se_stop + 5, FuncId::WaitSystemSE);
        bind(&mut map, raw_se_stop + 6, FuncId::VoicePlay);
        bind(&mut map, raw_se_stop + 7, FuncId::VoiceStop);
        bind(&mut map, raw_se_stop + 8, FuncId::SetVoiceChar);
        bind(&mut map, raw_se_stop + 9, FuncId::SetVoiceVolume);
        bind(&mut map, raw_se_stop + 10, FuncId::WaitVoice);
        bind(&mut map, raw_se_stop + 11, FuncId::LoopVoicePlay);
        bind(&mut map, raw_se_stop + 12, FuncId::LoopVoiceFadePlay);
        bind(&mut map, raw_se_stop + 13, FuncId::LoopVoiceFadeOut);
        bind(&mut map, raw_se_stop + 14, FuncId::LoopVoiceFade);
        bind(&mut map, raw_se_stop + 17, FuncId::LoopVoiceStop);
        bind(&mut map, raw_se_stop + 18, FuncId::WaitLoopVoice);
        bind(&mut map, raw_se_stop + 19, FuncId::IsExistLoopVoice);
        bind(&mut map, raw_se_stop + 20, FuncId::SystemVoicePlay);
        bind(&mut map, raw_se_stop + 21, FuncId::SystemVoicePlayFile);
        bind(&mut map, raw_se_stop + 22, FuncId::SystemVoiceStop);
        bind(&mut map, raw_se_stop + 23, FuncId::WaitSystemVoice);
        bind(&mut map, raw_se_stop + 24, FuncId::GetSystemVoiceCharaNo);

        let raw_insert_str = find_first(
            &sigs,
            raw_se_stop + 23,
            raw_se_stop + 28,
            |cs| cs.has_argc(3) && cs.str_mask == 0x005 && cs.ret_str_count > 0,
            raw_se_stop + 25,
        );
        bind(&mut map, raw_insert_str, FuncId::InsertString);
        bind(&mut map, raw_insert_str + 1, FuncId::EraseString);
        bind(&mut map, raw_insert_str + 2, FuncId::SubString);
        let raw_find_str = raw_insert_str + 3;
        bind(&mut map, raw_find_str, FuncId::FindString);

        let raw_str_len = find_first(
            &sigs,
            raw_find_str + 1,
            raw_find_str + 4,
            |cs| {
                cs.has_argc(1)
                    && cs.str_mask == 0x001
                    && cs.ret_str_count == 0
                    && cs.ret_val_count > 0
            },
            raw_find_str + 3,
        );
        if raw_str_len >= raw_find_str + 3 {
            bind(&mut map, raw_find_str + 1, FuncId::StartsWithString);
            bind(&mut map, raw_find_str + 2, FuncId::EndsWithString);
        }
        bind(&mut map, raw_str_len, FuncId::GetStringLength);
        bind(&mut map, raw_str_len + 1, FuncId::SplitString);
        bind(&mut map, raw_str_len + 2, FuncId::GetStringSplitMax);

        // 9. Extra / Tips / Trophy / PlayerName / Video / Language / Constagram (dynamically anchored after String ops per protdef.h)
        bind(&mut map, raw_str_len + 3, FuncId::TipsMenu);
        // PlayerNameMenu(string): 1 string arg, non-string return, located ~18 slots after GetStringLength
        let raw_player_name_menu = find_first(
            &sigs,
            raw_str_len + 14,
            raw_str_len + 24,
            |cs| cs.has_argc(1) && cs.str_mask == 0x001 && cs.ret_str_count == 0,
            raw_str_len + 18,
        );
        bind(&mut map, raw_player_name_menu - 3, FuncId::UnlockTrophy);
        bind(&mut map, raw_player_name_menu - 2, FuncId::ResetTrophy);
        bind(&mut map, raw_player_name_menu - 1, FuncId::PlayerNameInit);
        bind(&mut map, raw_player_name_menu, FuncId::PlayerNameMenu);
        bind(&mut map, raw_player_name_menu + 1, FuncId::IsChangePlayerName);
        if raw_player_name_menu + 8 < map.len() as i32 {
            bind(&mut map, raw_player_name_menu + 2, FuncId::PermitVideoRecord);
            bind(&mut map, raw_player_name_menu + 3, FuncId::ProhibitVideoRecord);
            bind(&mut map, raw_player_name_menu + 4, FuncId::SetLanguageConfigUI);
            bind(&mut map, raw_player_name_menu + 5, FuncId::GetLanguageConfigUI);
            bind(&mut map, raw_player_name_menu + 6, FuncId::SetLanguageSaveScript);
            bind(&mut map, raw_player_name_menu + 7, FuncId::GetLanguageSaveScript);
            bind(&mut map, raw_player_name_menu + 8, FuncId::GetLanguageOS);
        }
        // Game-specific Constagram builtins sit immediately after GetLanguageOS (e.g. Seifuku 603..607, Seifuku2 608..612)
        let raw_consta_base = raw_player_name_menu + 9;
        let has_consta = !db.insta_posts.is_empty()
            || pe_builtin_count >= (raw_consta_base + 4) as usize
            || (raw_consta_base..=raw_consta_base + 4).any(|id| sigs.contains_key(&id));
        if has_consta && raw_consta_base + 4 < map.len() as i32 {
            bind(&mut map, raw_consta_base, FuncId::ConstaEnable);
            bind(&mut map, raw_consta_base + 1, FuncId::ConstaDisable);
            bind(&mut map, raw_consta_base + 2, FuncId::ConstaAddPost);
            bind(&mut map, raw_consta_base + 3, FuncId::ConstaIsRead);
            bind(&mut map, raw_consta_base + 4, FuncId::ConstaHasUnread);
        }

        // Heroine Produce / Ikusei builtins (e.g. Seifuku2 613..621)
        let raw_produce_base = raw_player_name_menu + 14;
        let has_produce = !db.produce_infos.is_empty()
            || pe_builtin_count >= (raw_produce_base + 9) as usize
            || (raw_produce_base..=raw_produce_base + 8).any(|id| sigs.contains_key(&id));
        if has_produce && raw_produce_base + 8 < map.len() as i32 {
            bind(&mut map, raw_produce_base, FuncId::ProduceEnable);
            bind(&mut map, raw_produce_base + 1, FuncId::ProduceDisable);
            bind(&mut map, raw_produce_base + 2, FuncId::Dummy);
            bind(&mut map, raw_produce_base + 3, FuncId::Dummy);
            bind(&mut map, raw_produce_base + 4, FuncId::ProduceSelect);
            bind(&mut map, raw_produce_base + 5, FuncId::ProduceShowResult);
            bind(&mut map, raw_produce_base + 6, FuncId::ProduceCommitFlags);
            bind(&mut map, raw_produce_base + 7, FuncId::ProduceShowHud);
            bind(&mut map, raw_produce_base + 8, FuncId::ProduceHideHud);
        }

        // Any remaining unmapped slots that point to a verified NOOP stub in the PE jump table are Dummy.
        if let Some(ref pe_info) = pe {
            for (idx, thunk) in pe_info.builtin_thunks.iter().enumerate() {
                if idx < map.len() && map[idx] == FuncId::Unmapped && thunk.is_noop {
                    map[idx] = FuncId::Dummy;
                }
            }
        }

        let inferred_op_count = pe
            .as_ref()
            .and_then(|p| p.vm_opcode_count)
            .unwrap_or_else(|| {
                if vfs.uses_u8_format || max_raw_id >= 550 {
                    74
                } else if max_raw_id >= 475 {
                    73
                } else {
                    69
                }
            });
        let pe_tag = if let Some(ref pe_info) = pe {
            format!(
                "PE({}:op={},fn={})+",
                pe_info.exe_name,
                pe_info.vm_opcode_count.unwrap_or(0),
                pe_info.builtin_count.unwrap_or(0)
            )
        } else {
            String::new()
        };

        mapper.raw_to_canonical = map;
        mapper.calibrated = true;
        mapper.vm_opcode_count = inferred_op_count;
        mapper.pe_analysis = pe;
        mapper.profile_name = format!(
            "{pe_tag}Dynamic(LoadScript={raw_load_script},SetMsg={raw_set_message},FadeIn={raw_fade_in},DelObj={raw_del_object},SetPlane={},SEStop={raw_se_stop})",
            raw_get_plane_no - 6
        );
        mapper
    }

    pub fn is_calibrated(&self) -> bool {
        self.calibrated
    }

    #[inline]
    pub fn to_canonical(&self, raw_id: i32) -> FuncId {
        if !self.calibrated || raw_id < 0 {
            return FuncId::Unmapped;
        }
        self.raw_to_canonical
            .get(raw_id as usize)
            .copied()
            .unwrap_or(FuncId::Unmapped)
    }

    /// Disassemble a bank of a module for diagnostics & calibration verification.
    pub fn disassemble_bank(&self, mod_: &ScriptModule, bank_no: i32, max_ins: usize) -> Vec<String> {
        let mut out = Vec::new();
        let Some(entry_pc) = mod_.bank_entry_pc(bank_no) else {
            return out;
        };
        let mut pc = entry_pc;
        let mut count = 0;
        while pc * 2 + 1 < mod_.code.len() && count < max_ins {
            let op = mod_.code[pc * 2];
            let arg = mod_.code[pc * 2 + 1];
            if pc > entry_pc && op == 27 {
                break;
            }
            let line = match op {
                2 => format!("{pc:04}: PUSH_INT {arg}"),
                3 => format!("{pc:04}: PUSH_STR {:?} (idx={arg})", mod_.get_str(arg)),
                7 => {
                    let argc = ((arg as u32) >> 16) as usize;
                    let fid = arg & 0xFFFF;
                    if (fid & 0x8000) != 0 {
                        format!("{pc:04}: CALL_USER #{} (argc={argc})", fid & 0x7FFF)
                    } else {
                        let canon = self.to_canonical(fid);
                        format!("{pc:04}: CALL_SYS {canon:?} (raw={fid}, argc={argc})")
                    }
                }
                27 => format!("{pc:04}: BANK_MARKER {arg}"),
                _ => format!("{pc:04}: OP({op}) arg={arg}"),
            };
            out.push(line);
            pc += 1;
            count += 1;
        }
        out
    }
}
