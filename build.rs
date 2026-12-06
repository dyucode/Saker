fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=velo-mpv.rc");
        println!("cargo:rerun-if-changed=velo-mpv.manifest");
        embed_resource::compile("velo-mpv.rc", embed_resource::NONE)
            .manifest_required()
            .unwrap();
    }
}
