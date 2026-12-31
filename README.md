# NeXEGS

NeXEGS runs NeXAS visual novels natively on Windows and Android from a single Rust codebase. Both targets share the same bytecode VM, PAC archive loader, SPM sprite renderer, audio mixer, and FFmpeg 7.1 video pipeline.

Everything about UI layout, font sizing, transitions, and save formats comes from each game's own `.dat`/`.datu8` tables and `.spm` sprite banks. If a game ships an update patch (like `Update3.pac`) or a fan translation pack (`Scriptid.pac`), the VFS picks it up through `PackList` priority order.

Current version: `v0.0.1` (pre-release). Expect rough edges on untested titles; bug reports with game logs are welcome.

## Tested Games

| Title | Resolution | Format | Notes |
| --- | --- | --- | --- |
| *Ai Kiss* (アイキス) | 1280x720 | `.dat` / `.bin` (Shift-JIS) | Boots into OP movie, title, ADV, CG/Music/Replay Extra, PC saves |
| *Aonatsu Line* (アオナツライン) | 1280x720 | `.dat` / `.bin` (Shift-JIS) | Boots into title, ADV, Backlog, Config, Extra, PC saves |
| *Seifuku Kanojo* (制服カノジョ) | 1920x1080 | `.dat` / `.bin` (Shift-JIS) | Title movie, ADV, Phonechat, Constagram, Update patches, PC saves |
| *Seifuku Kanojo 2.5* (制服カノジョ2.5) | 1920x1080 | `.dat` / `.bin` / `.lngt` | Title movie, player name input, ADV, Extra, PC saves |
| *Nekura na Classmate ga Ore no Ibukuro o Tsukande Hanashite Kurenai* | 1920x1080 | `.datu8` / `.binu8` (UTF-8) | UTF-8 script/table format, ADV, zoomed/scrolled BGs, Backlog, PC saves |

Other NeXAS titles using `.dat`/`.datu8` and `.bin`/`.binu8` should load without title-specific hacks, though newer engine revisions may introduce unmapped script opcodes.

## Repository Layout

```text
├── Cargo.toml                 # Workspace manifest (v0.0.1, GPL-3.0-or-later)
├── .cargo/config.toml         # Android NDK 28 linkers and 16 KB ELF page alignment
├── crates/
│   ├── nexas-assets/          # VFS, 64-bit PAC (Zstd/Zlib/Huffman), encoding detector, DatTable, SPM, RuleMask
│   ├── nexas-script/          # .bin/.binu8/__global parser, disassembler, FuncMapper
│   ├── nexas-vm/              # 39-opcode VM, scene graph, native SPM UI, wgpu renderer, FFmpeg video, audio, PC saves
│   ├── nexas-cli/             # Desktop runner (nexegs) using winit, wgpu, and cpal
│   └── nexas-mobile/          # Android cdylib (libnexegs_mobile.so) with JNI, ANativeWindow wgpu, and AAudio
├── third_party/
│   └── ffmpeg-prebuilt/       # LGPL-2.1 FFmpeg 7.1.1 static libraries for Android (arm64-v8a, x86_64)
└── platform/
    └── android/               # Gradle project (com.nexegs.app)
```

## Windows Desktop

Build and pass the path to any game folder containing `Config.pac` or `System.dat`:

```powershell
cargo build --release -p nexegs-cli
.\target\release\nexegs.exe "<game-folder>"
```

Useful CLI flags:

- `--renderer auto|vulkan|opengl|dx12` picks the `wgpu` graphics API. Defaults to `auto` (`DX12`, then `Vulkan`, then `OpenGL`).
- `--encoding auto|sjis|utf8|gbk|big5|cp949|cp1252|cp1251|eucjp` overrides automatic character-set detection.
- `--script Scriptid.pac` prioritizes an alternate script pack.
- `--save-dir <path>` overrides save lookup. When omitted, NeXEGS checks `<GameDir>/Save` first and falls back to the Windows `Documents\<SaveFolder>\Save` path declared in `system.dat`.
- `--headless-verify <dir>` boots to Title, enters gameplay, opens Save Menu, and writes PNG frames without opening a window.

Keyboard and mouse bindings match standard NeXAS PC controls: left-click or `Enter`/`Space` advances text, right-click or `Esc` cancels overlays or executes the configured right-click action (hide window by default), mouse wheel up or `B` opens Backlog during gameplay, holding `Ctrl` or pressing `S` skips, `A` toggles Auto, `H` hides the text window, and `F1`/`F2`/`F5`/`F9` map to Save, Load, Quick Save, and Quick Load.

## Android

Android builds target `arm64-v8a` and `x86_64` with 16 KB ELF page alignment (`-Wl,-z,max-page-size=16384`) for Android 15+ devices.

```powershell
cargo build --release -p nexegs-mobile --target aarch64-linux-android
cargo build --release -p nexegs-mobile --target x86_64-linux-android
Copy-Item target\aarch64-linux-android\release\libnexegs_mobile.so platform\android\app\src\main\jniLibs\arm64-v8a\
Copy-Item target\x86_64-linux-android\release\libnexegs_mobile.so platform\android\app\src\main\jniLibs\x86_64\
cd platform\android
gradle assembleDebug
```

Open each game's Settings dialog in the launcher to pick its text encoding, translation script pack, input mode, and graphics backend (`Auto`, `Vulkan`, or `OpenGL ES 3.0`). Switch to `OpenGL ES 3.0` if a mobile Vulkan driver drops frames or renders artifacts.

Tap the circular button in the bottom-left corner while playing to toggle **Touch Screen / Cursor** mode or **Show FPS**.

Input behavior depends on the selected mode:

- **Touch Mode** (default) uses direct taps plus the game's own `Config -> TOUCH PANEL` bindings: 4-way flicks, hold-drag radial menu, pinch in/out, two-finger rotate, two-finger scroll, and press-and-tap.
- **Cursor Mode** behaves strictly like a trackpad (single-finger drag moves the pointer, tap clicks, double-tap-and-hold drags sliders, two-finger tap right-clicks). All touchscreen gestures stay disabled while Cursor Mode is on.

Windows PC saves (`Config.dat`, `Save*.dat`, `AutoSave*.dat`, `QuickSave*.dat`, `PlayerName.dat`) work directly when placed inside `<GameDir>/Save/` on Android storage.

## License

NeXEGS is licensed under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)).

Because Android builds statically link prebuilt **FFmpeg 7.1.1 (LGPL-2.1-or-later)** libraries, distributing NeXEGS under GPL-3.0-or-later satisfies LGPL-2.1 static-linking terms cleanly. Full third-party notices and crate licenses are listed in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

This repository does not ship copyrighted game assets, scripts, or proprietary configuration files. You must supply your own legally obtained visual novel files.
