fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=saker.rc");
        println!("cargo:rerun-if-changed=saker.manifest");
        println!("cargo:rerun-if-changed=assets/brand/saker-icon.ico");
        println!("cargo:rerun-if-changed=assets/brand/saker-file.ico");
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            // Prevent MSVC link.exe from generating a duplicate default RT_MANIFEST (ID 1)
            // alongside saker.rc's Common-Controls v6 + PerMonitorV2 manifest.
            println!("cargo:rustc-link-arg=/MANIFEST:NO");
        }
        let _ = embed_resource::compile("saker.rc", embed_resource::NONE);
    }
}
