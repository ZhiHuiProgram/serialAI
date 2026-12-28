use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env == "msvc" {
        return;
    }

    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let arch_dir = match target_arch.as_str() {
        "x86_64" | "arm64ec" => "x64",
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => return,
    };

    let Ok(out_dir_str) = env::var("OUT_DIR") else {
        return;
    };
    let out_dir = PathBuf::from(out_dir_str);
    // OUT_DIR = <target>/<profile>/build/<pkg-hash>/out
    let Some(build_dir) = out_dir.ancestors().nth(2) else {
        return;
    };
    let Some(profile_dir) = out_dir.ancestors().nth(3) else {
        return;
    };

    let Ok(entries) = fs::read_dir(build_dir) else {
        return;
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("webview2-com-sys-") {
            continue;
        }
        let dll_src = entry.path().join("out").join(arch_dir).join("WebView2Loader.dll");
        if dll_src.is_file() {
            let dll_dst = profile_dir.join("WebView2Loader.dll");
            let needs_copy = match (fs::metadata(&dll_src), fs::metadata(&dll_dst)) {
                (Ok(src_meta), Ok(dst_meta)) => src_meta.len() != dst_meta.len(),
                _ => true,
            };
            if needs_copy {
                if let Err(e) = fs::copy(&dll_src, &dll_dst) {
                    println!(
                        "cargo:warning=Failed to copy WebView2Loader.dll from {} to {}: {}",
                        dll_src.display(),
                        dll_dst.display(),
                        e
                    );
                }
            }
            break;
        }
    }
}
