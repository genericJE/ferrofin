fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Video on the graphics card, see src/gpu_video. Only where something
    // of the system's can show beneath gpui's own picture.
    println!("cargo:rustc-check-cfg=cfg(gpu_video)");
    let system = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let able = matches!(system.as_str(), "macos" | "linux" | "windows");
    if able && std::env::var_os("CARGO_FEATURE_MPV").is_some() {
        println!("cargo:rustc-cfg=gpu_video");
    }
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        // libmpv2-sys only emits `-lmpv`; tell the linker where Homebrew keeps it.
        Ok("macos") => {
            for dir in ["/opt/homebrew/lib", "/usr/local/lib"] {
                if std::path::Path::new(dir).exists() {
                    println!("cargo:rustc-link-search=native={dir}");
                }
            }
        }
        Ok("windows") => {
            if std::env::var_os("CARGO_FEATURE_MPV").is_some() {
                find_libmpv();
            }
            embed_icon();
        }
        _ => {}
    }
}

/// Windows has no usual place for libmpv; scripts/get-libmpv.ps1 puts it
/// into target/libmpv, by kind of processor. As that is inside the target
/// folder, `cargo run` and `cargo test` also find the DLL there.
fn find_libmpv() {
    println!("cargo:rerun-if-env-changed=LIBMPV_DIR");
    let root = std::env::var_os("CARGO_MANIFEST_DIR").unwrap();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let dir = std::env::var_os("LIBMPV_DIR").map_or_else(
        || {
            std::path::Path::new(&root)
                .join("target/libmpv")
                .join(&arch)
        },
        std::path::PathBuf::from,
    );
    let library = dir.join("mpv.lib");
    println!("cargo:rerun-if-changed={}", library.display());
    if library.exists() {
        println!("cargo:rustc-link-search=native={}", dir.display());
    } else {
        println!(
            "cargo:warning={} not found; run scripts/get-libmpv.ps1 first, \
             or build without playback: --no-default-features",
            library.display()
        );
    }
}

/// The icon of the program file, which gpui also uses for the window.
#[cfg(windows)]
fn embed_icon() {
    println!("cargo:rerun-if-changed=assets/app-icon/ferrofin.rc");
    println!("cargo:rerun-if-changed=assets/app-icon/ferrofin.ico");
    embed_resource::compile("assets/app-icon/ferrofin.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}

/// Only Windows has the tools for it.
#[cfg(not(windows))]
fn embed_icon() {}
