use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=c/nexas_video.c");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .unwrap_or(&manifest_dir);

    let ffmpeg_dir = if let Ok(dir) = env::var("FFMPEG_DIR") {
        PathBuf::from(dir)
    } else if target_os == "android" {
        let abi = match target_arch.as_str() {
            "aarch64" => "android-arm64",
            "x86_64" => "android-x86_64",
            other => panic!("Unsupported Android arch for FFmpeg: {other}"),
        };
        workspace_root
            .join("third_party")
            .join("ffmpeg-prebuilt")
            .join(abi)
    } else if target_os == "windows" {
        let local = workspace_root
            .join("third_party")
            .join("ffmpeg-prebuilt")
            .join("windows-x86_64");
        if local.join("include").exists() {
            local
        } else {
            PathBuf::from(r"C:\ffmpeg")
        }
    } else {
        PathBuf::from("/usr")
    };

    let include_dir = ffmpeg_dir.join("include");
    let lib_dir = ffmpeg_dir.join("lib");

    if !include_dir.exists() {
        panic!(
            "FFmpeg headers not found at {}. Set FFMPEG_DIR or build third_party/ffmpeg-prebuilt.",
            include_dir.display()
        );
    }

    let mut build = cc::Build::new();
    build.file("c/nexas_video.c").include(&include_dir);

    if target_os == "android" {
        // Point cc to the exact NDK 28 clang for cross-compiling nexas_video.c
        let ndk_bin = env::var("ANDROID_NDK_HOME")
            .or_else(|_| env::var("ANDROID_NDK_ROOT"))
            .map(|n| {
                PathBuf::from(n)
                    .join("toolchains")
                    .join("llvm")
                    .join("prebuilt")
                    .join("windows-x86_64")
                    .join("bin")
            })
            .unwrap_or_else(|_| {
                PathBuf::from(
                    r"D:\Android\Sdk\ndk\28.0.13004108\toolchains\llvm\prebuilt\windows-x86_64\bin",
                )
            });
        let clang_cmd = match target_arch.as_str() {
            "aarch64" => ndk_bin.join("aarch64-linux-android26-clang.cmd"),
            "x86_64" => ndk_bin.join("x86_64-linux-android26-clang.cmd"),
            _ => ndk_bin.join("clang.exe"),
        };
        if clang_cmd.exists() {
            build.compiler(&clang_cmd);
        }
        let ar_exe = ndk_bin.join("llvm-ar.exe");
        if ar_exe.exists() {
            build.archiver(&ar_exe);
        }
        build.flag("-fPIC").flag("-O2");
    }

    build.compile("nexas_video_c");

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    if target_os == "android" {
        println!("cargo:rustc-link-lib=static=avformat");
        println!("cargo:rustc-link-lib=static=avcodec");
        println!("cargo:rustc-link-lib=static=swresample");
        println!("cargo:rustc-link-lib=static=avutil");
        println!("cargo:rustc-link-lib=m");
    } else if target_os == "windows" {
        println!("cargo:rustc-link-lib=avformat");
        println!("cargo:rustc-link-lib=avcodec");
        println!("cargo:rustc-link-lib=swresample");
        println!("cargo:rustc-link-lib=avutil");
    } else {
        println!("cargo:rustc-link-lib=avformat");
        println!("cargo:rustc-link-lib=avcodec");
        println!("cargo:rustc-link-lib=swresample");
        println!("cargo:rustc-link-lib=avutil");
    }
}
