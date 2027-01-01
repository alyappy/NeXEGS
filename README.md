# NeXEGS

NeXEGS runs NeXAS visual novels natively on Windows and Android from a single Rust codebase. Both targets share the same bytecode VM, PAC archive loader, SPM sprite renderer, audio mixer, and FFmpeg 7.1 video pipeline.

NeXEGS reads UI layout, font metrics, transitions, and save files directly from each game's `.dat`/`.datu8` tables, `.lngt` language banks, `.spm` sprite models, and `.exe` dispatch tables. Archive mounting follows `PackList.dat` / `PackList.datu8` priority order, including official `Update*.pac` patches, `Language.pac`, and `<Pack>-<lang>.pac` language overlays.

Current version: `v0.0.2` (pre-release). Expect rough edges on untested titles; bug reports with game logs are welcome.

## Tested Games

| Title | Resolution | Format |
| --- | --- | --- |
| *Ai Kiss* (アイキス) | 1280x720 | `.dat` / `.bin` (Shift-JIS) |
| *Aonatsu Line* (アオナツライン) | 1280x720 | `.dat` / `.bin` (Shift-JIS) |
| *Keiken Zero na Classmate π* (経験ゼロなクラスメイトπ) | 1920x1080 | `.dat` / `.bin` (Shift-JIS) |
| *AQUARIUM.* (あくありうむ。) | 1920x1080 | `.dat` / `.bin` / `.lngt` |
| *Seifuku Kanojo* (制服カノジョ) | 1920x1080 | `.dat` / `.bin` / `.lngt` |
| *Seifuku Kanojo Mayoigo Engage* (制服カノジョ まよいごエンゲージ) | 1920x1080 | `.dat` / `.bin` / `.lngt` |
| *Seifuku Kanojo 2* (制服カノジョ2) | 1920x1080 | `.dat` / `.bin` / `.lngt` |
| *Seifuku Kanojo 2.5* (制服カノジョ2.5) | 1920x1080 | `.dat` / `.bin` / `.lngt` |
| *Nekura na Classmate ga Ore no Ibukuro o Tsukande Hanashite Kurenai* | 1920x1080 | `.datu8` / `.binu8` (UTF-8) |

## Repository Layout

```text
├── Cargo.toml                 # Workspace manifest (GPL-3.0-or-later)
├── .cargo/config.toml         # Android NDK 28 linkers and 16 KB ELF page alignment
├── crates/
│   ├── nexas-assets/          # PackList VFS, 64-bit PAC (Zstd/Zlib/Huffman), DatTable, .lngt, SPM, RuleMask
│   ├── nexas-script/          # .bin/.binu8/__global parser, PE .exe jump-table analyzer, FuncMapper
│   ├── nexas-vm/              # 74-opcode VM, scene graph, native SPM UI, wgpu renderer, FFmpeg video, audio, PC saves
│   ├── nexas-cli/             # Desktop runner (nexegs) using winit, wgpu, and cpal
│   └── nexas-mobile/          # Android cdylib (libnexegs_mobile.so) with JNI, ANativeWindow wgpu, and AAudio
├── third_party/
│   └── ffmpeg-prebuilt/       # LGPL-2.1 FFmpeg 7.1.1 static libraries for Android (arm64-v8a, x86_64)
└── platform/
    └── android/               # Gradle project (com.nexegs.app)
```

## Windows Desktop

Build and pass the path to any game folder containing `Config.pac` or `System.dat` alongside its `.exe`:

```powershell
cargo build --release -p nexegs-cli
.\target\release\nexegs.exe "<game-folder>"
```

CLI flags:

- `--renderer auto|vulkan|opengl|dx12` selects the `wgpu` graphics API. Defaults to `auto` (`DX12`, then `Vulkan`, then `OpenGL`).
- `--encoding auto|sjis|utf8|gbk|big5|cp949|cp1252|cp1251|eucjp` overrides automatic character-set detection.
- `--save-dir <path>` overrides save lookup. When omitted, NeXEGS checks `<GameDir>/Save` first and falls back to the Windows `Documents\<SaveFolder>\Save` path declared in `system.dat`.
- `--headless-verify <dir>` boots to Title, enters gameplay, opens Save Menu, and writes PNG frames without opening a window.

Keyboard and mouse bindings match standard NeXAS PC controls: left-click or `Enter`/`Space` advances text, right-click or `Esc` cancels overlays or executes the configured right-click action (hide window by default), mouse wheel up or `B` opens Backlog during gameplay, holding `Ctrl` or pressing `S` skips, `A` toggles Auto, `H` hides the text window, and `F1`/`F2`/`F5`/`F9` map to Save, Load, Quick Save, and Quick Load.

## Android

Copy the full game folder (including its `.pac` archives and `.exe` binary) onto device storage. Android builds target `arm64-v8a` and `x86_64` with 16 KB ELF page alignment (`-Wl,-z,max-page-size=16384`) for Android 15+ devices.

```powershell
cargo build --release -p nexegs-mobile --target aarch64-linux-android
cargo build --release -p nexegs-mobile --target x86_64-linux-android
Copy-Item target\aarch64-linux-android\release\libnexegs_mobile.so platform\android\app\src\main\jniLibs\arm64-v8a\
Copy-Item target\x86_64-linux-android\release\libnexegs_mobile.so platform\android\app\src\main\jniLibs\x86_64\
cd platform\android
gradle assembleDebug
```

Open each game's Settings dialog in the launcher to pick its text encoding, input mode, and graphics backend (`Auto`, `Vulkan`, or `OpenGL ES 3.0`). Switch to `OpenGL ES 3.0` if a mobile Vulkan driver drops frames or renders artifacts.

Tap the circular button in the bottom-left corner while playing to toggle **Touch Screen / Cursor** mode or **Show FPS**.

Input behavior depends on the selected mode:

- **Touch Mode** (default) uses direct taps plus the game's own `Config -> TOUCH PANEL` bindings: 4-way flicks, hold-drag radial menu, pinch in/out, two-finger rotate, two-finger scroll, and press-and-tap.
- **Cursor Mode** behaves strictly like a trackpad (single-finger drag moves the pointer, tap clicks, double-tap-and-hold drags sliders, two-finger tap right-clicks). All touchscreen gestures stay disabled while Cursor Mode is on.

Windows PC saves (`Config.dat`, `Save*.dat`, `AutoSave*.dat`, `QuickSave*.dat`, `PlayerName.dat`) work directly when placed inside `<GameDir>/Save/` on Android storage.

## License

NeXEGS is licensed under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)).

Because Android builds statically link prebuilt **FFmpeg 7.1.1 (LGPL-2.1-or-later)** libraries, distributing NeXEGS under GPL-3.0-or-later satisfies LGPL-2.1 static-linking terms. Third-party notices and crate licenses live in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

This repository does not ship copyrighted game assets, scripts, or proprietary configuration files. You must supply your own legally obtained visual novel files.
