use std::{env, path::Path};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    // Only Rust test executables need developer directories.
    // The distributed .app uses its own @executable_path/../Frameworks.
    for key in ["OPUS_LIB_DIR", "DATACHANNEL_LIB_DIR"] {
        println!("cargo:rerun-if-env-changed={key}");
        let fallback = "/opt/homebrew/Caskroom/miniconda/base/pkgs/libopus-1.6.1-h1a92334_0/lib";
        let path = env::var(key).ok().or_else(|| {
            (key == "OPUS_LIB_DIR" && Path::new(fallback).is_dir()).then(|| fallback.to_owned())
        });
        if let Some(dir) = path {
            assert!(Path::new(&dir).is_absolute());
            println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
        }
    }
}
