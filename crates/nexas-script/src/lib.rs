pub mod func_id;
pub mod func_mapper;
pub mod pe_analyzer;
pub mod script;

pub use func_id::FuncId;
pub use func_mapper::FuncMapper;
pub use pe_analyzer::{BuiltinThunkSig, PeAnalysis};
pub use script::{BankDef, NexasScript, ScriptModule};

#[cfg(test)]
mod tests {
    use super::*;
    use nexas_assets::{GameDatabase, NexasVfs, TextEncoding};
    use std::path::Path;

    #[test]
    fn test_func_mapper_all_real_vns() {
        let Ok(root) = std::env::var("NEXAS_TEST_GAMES_DIR") else {
            return;
        };
        let root_path = Path::new(&root);
        let games = [
            "Ai Kiss",
            "Aonatsu",
            "経験ゼロなクラスメイトπ",
            "AQUARIUM",
            "制服カノジョ",
            "制服カノジョまよいごエンゲージ",
            "制服カノジョ2",
            "制服カノジョ2.5",
            "Nekura na Classmate ga Ore no Ibukuro o Tsukande Hanashite Kurenai",
        ];
        for folder in games {
            let full = root_path.join(folder);
            if !full.exists() {
                continue;
            }
            let dir = full.to_string_lossy();
            let vfs = NexasVfs::open(&full, TextEncoding::Auto).expect("open VFS");
            let db = GameDatabase::load_all(&vfs);
            let mapper = FuncMapper::calibrate(&vfs, &db);
            assert!(mapper.is_calibrated(), "not calibrated for {dir}");

            // Check title script disassembly so we verify zero unmapped critical calls on title screen.
            let title_name = if db.return_title_script.is_empty() {
                "title"
            } else {
                &db.return_title_script
            };
            let nb = vfs.read_script(title_name).expect("read title script");
            let script = NexasScript::parse(title_name, &nb.data, vfs.encoding()).expect("parse title");
            let mut unmapped_raw = Vec::new();
            let mut mapped_set = std::collections::HashSet::new();
            for i in (0..script.main.code.len().saturating_sub(1)).step_by(2) {
                if script.main.code[i] == 7 {
                    let fid = script.main.code[i + 1] & 0xFFFF;
                    if (fid & 0x8000) == 0 {
                        let c = mapper.to_canonical(fid);
                        if c == FuncId::Unmapped {
                            unmapped_raw.push(fid);
                        } else {
                            mapped_set.insert(c);
                        }
                    }
                }
            }
            unmapped_raw.sort();
            unmapped_raw.dedup();
            println!(
                "[OK] {} | {} | title mapped={} unmapped={:?}",
                db.game_title,
                mapper.profile_name,
                mapped_set.len(),
                unmapped_raw
            );
            assert!(
                mapped_set.contains(&FuncId::SelectButton)
                    || mapped_set.contains(&FuncId::SelectMenu),
                "title missing SelectButton/SelectMenu in {dir}"
            );
            assert!(
                mapped_set.contains(&FuncId::FadeIn) || mapped_set.contains(&FuncId::FadeObject),
                "title missing FadeIn/FadeObject in {dir}"
            );
        }
    }
}
