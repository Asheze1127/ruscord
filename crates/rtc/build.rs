fn main() {
    println!("cargo:rerun-if-env-changed=DATACHANNEL_LIB_DIR");
    if std::env::var_os("CARGO_FEATURE_NATIVE").is_none() {
        return;
    }
    if let Some(dir) = std::env::var_os("DATACHANNEL_LIB_DIR") {
        let path = std::path::PathBuf::from(dir);
        assert!(
            path.is_absolute() && path.is_dir(),
            "Use the absolute path to the libdatachannel 0.25.0 library directory"
        );
        // Only the header installed alongside the selected binary is relevant.
        let header = path.join("../include/rtc/version.h");
        if header.exists() {
            println!("cargo:rerun-if-changed={}", header.display());
            let source = std::fs::read_to_string(header).expect("cannot read RTC version header");
            assert!(
                source
                    .lines()
                    .any(|l| l.trim() == "#define RTC_VERSION \"0.25.0\""),
                "libdatachannel 0.25.0 is required for this C ABI"
            );
        }
        println!("cargo:rustc-link-search=native={}", path.display());
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
            println!("cargo:rustc-link-arg=-Wl,-rpath,{}", path.display());
        }
    }
    println!("cargo:rustc-link-lib=dylib=datachannel");
}
