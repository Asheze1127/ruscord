use std::env;
use std::path::Path;

// OPUS_LIB_DIR is a developer-supplied directory, never accepted from network input.
fn main() {
    println!("cargo:rerun-if-env-changed=OPUS_LIB_DIR");
    let mac = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos");
    let fallback = "/opt/homebrew/Caskroom/miniconda/base/pkgs/libopus-1.6.1-h1a92334_0/lib";
    let path = env::var("OPUS_LIB_DIR")
        .ok()
        .or_else(|| (mac && Path::new(fallback).exists()).then(|| fallback.to_owned()));
    if let Some(dir) = path {
        assert!(
            Path::new(&dir).is_absolute(),
            "use an absolute OPUS_LIB_DIR"
        );
        println!("cargo:rustc-link-search=native={dir}");
        if mac {
            // Packaged clients supply their own app-relative rpath.
            println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
        }
    }
    println!("cargo:rustc-link-lib=opus");
}
