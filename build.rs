fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=saker.rc");
        println!("cargo:rerun-if-changed=saker.manifest");
        println!("cargo:rerun-if-changed=assets/brand/saker-icon.ico");
        println!("cargo:rerun-if-changed=assets/brand/saker-file.ico");
        let _ = embed_resource::compile("saker.rc", embed_resource::NONE);
    }
}
