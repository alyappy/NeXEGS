# Third-Party Licenses

NeXEGS uses open-source libraries for rendering, audio decoding, video playback, archive decompression, and font rasterization. Each component keeps its own copyright and license terms.

## Bundled Native Libraries

### FFmpeg 7.1.1
- **Location**: `third_party/ffmpeg-prebuilt/`
- **License**: GNU Lesser General Public License v2.1 or later (LGPL-2.1-or-later)
- **Usage**: Static builds of `libavcodec`, `libavformat`, `libavutil`, and `libswresample` compiled without GPL components (`--disable-gpl`, `--disable-nonfree`) for decoding WMV, MPEG-1/2, H.264, and audio tracks in game movies.
- **Source**: https://ffmpeg.org/download.html

## Rust Crates (Direct Dependencies)

| Crate | License | Purpose |
|---|---|---|
| `wgpu` | MIT OR Apache-2.0 | Vulkan, DX12, and OpenGL / OpenGL ES rendering |
| `winit` | Apache-2.0 | Desktop windowing and input |
| `ab_glyph` | Apache-2.0 | Font glyph rasterization |
| `ttf-parser` | MIT OR Apache-2.0 | TrueType / OpenType font metadata |
| `image` | MIT OR Apache-2.0 | PNG, BMP, and JPEG decoding |
| `flate2` | MIT OR Apache-2.0 | Zlib/Deflate decompression |
| `ruzstd` | MIT | Zstandard decompression for PAC archives |
| `encoding_rs` | (Apache-2.0 OR MIT) AND BSD-3-Clause | Shift-JIS, GBK, Big5, CP949, Windows-1252/1251, EUC-JP text decoding |
| `lewton` | MIT OR Apache-2.0 | Pure-Rust Ogg Vorbis decoding |
| `hound` | Apache-2.0 | WAV audio decoding |
| `cpal` | Apache-2.0 | Cross-platform desktop audio output |
| `jni` | MIT OR Apache-2.0 | Android JNI bindings |
| `android_logger` | MIT OR Apache-2.0 | Android logcat integration |
| `raw-window-handle` | MIT OR Apache-2.0 OR Zlib | Platform window handle interoperability |
| `bytemuck` | Zlib OR Apache-2.0 OR MIT | Safe POD vertex/uniform casting |
| `serde` / `serde_json` | MIT OR Apache-2.0 | Save metadata and JNI JSON serialization |
| `clap` | MIT OR Apache-2.0 | Desktop CLI argument parsing |
| `anyhow` / `thiserror` | MIT OR Apache-2.0 | Error handling |
| `pollster` | Apache-2.0 OR MIT OR Zlib | Synchronous future execution for `wgpu` initialization |
| `log` / `env_logger` | MIT OR Apache-2.0 | Logging |
| `cc` | MIT OR Apache-2.0 | Build-time C/C++ compilation |
