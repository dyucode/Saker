#[cfg(target_os = "windows")]
mod win_hlsl {
    use std::ffi::{CString, c_void};
    use std::path::PathBuf;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const u8) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
    }

    type D3dCompileFn = unsafe extern "system" fn(
        p_src_data: *const u8,
        src_data_size: usize,
        p_source_name: *const i8,
        p_defines: *const c_void,
        p_include: *const c_void,
        p_entrypoint: *const i8,
        p_target: *const i8,
        flags1: u32,
        flags2: u32,
        pp_code: *mut *mut c_void,
        pp_error_msgs: *mut *mut c_void,
    ) -> i32;

    #[repr(C)]
    struct D3dBlobVtbl {
        _query_interface: *const c_void,
        _add_ref: *const c_void,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_buffer_pointer: unsafe extern "system" fn(*mut c_void) -> *const u8,
        get_buffer_size: unsafe extern "system" fn(*mut c_void) -> usize,
    }

    const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;

    pub fn precompile_optical_shaders() {
        // SAFETY: Loads inbox Windows `d3dcompiler_47.dll` and resolves `D3DCompile` at build time.
        let compile_fn: D3dCompileFn = unsafe {
            let hmod = LoadLibraryA(c"d3dcompiler_47.dll".as_ptr().cast());
            if hmod.is_null() {
                println!("cargo:warning=Failed to load inbox d3dcompiler_47.dll at build time");
                std::process::exit(1);
            }
            let proc = GetProcAddress(hmod, c"D3DCompile".as_ptr().cast());
            if proc.is_null() {
                println!("cargo:warning=Failed to resolve D3DCompile from d3dcompiler_47.dll");
                std::process::exit(1);
            }
            std::mem::transmute::<*const c_void, D3dCompileFn>(proc)
        };

        let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
        let shaders = [
            ("vs_fullscreen.hlsl", "vs_5_0", "vs_fullscreen.dxbc"),
            ("cs_hdr_hist.hlsl", "cs_5_0", "cs_hdr_hist.dxbc"),
            ("cs_hdr_resolve.hlsl", "cs_5_0", "cs_hdr_resolve.dxbc"),
            (
                "ps_optical_present.hlsl",
                "ps_5_0",
                "ps_optical_present.dxbc",
            ),
        ];

        for (src_name, profile, out_name) in shaders {
            let src_path = manifest_dir.join("src").join("shaders").join(src_name);
            let dst_path = out_dir.join(out_name);
            println!("cargo:rerun-if-changed=src/shaders/{src_name}");
            let Ok(src_bytes) = std::fs::read(&src_path) else {
                println!(
                    "cargo:warning=Missing HLSL shader source {}",
                    src_path.display()
                );
                std::process::exit(1);
            };
            let Ok(c_name) = CString::new(src_name) else {
                std::process::exit(1);
            };
            let Ok(c_profile) = CString::new(profile) else {
                std::process::exit(1);
            };

            let mut code_blob: *mut c_void = std::ptr::null_mut();
            let mut err_blob: *mut c_void = std::ptr::null_mut();
            // SAFETY: Valid HLSL source slice, nul-terminated C strings, and stack out-pointers.
            let hr = unsafe {
                compile_fn(
                    src_bytes.as_ptr(),
                    src_bytes.len(),
                    c_name.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    c"main".as_ptr(),
                    c_profile.as_ptr(),
                    D3DCOMPILE_OPTIMIZATION_LEVEL3,
                    0,
                    &raw mut code_blob,
                    &raw mut err_blob,
                )
            };

            if !err_blob.is_null() {
                // SAFETY: `err_blob` is a valid `ID3DBlob` COM object returned by `D3DCompile`.
                unsafe {
                    let vtbl = &*(*err_blob.cast::<*const D3dBlobVtbl>());
                    let ptr = (vtbl.get_buffer_pointer)(err_blob);
                    let len = (vtbl.get_buffer_size)(err_blob);
                    if !ptr.is_null() && len > 0 {
                        let msg = String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len));
                        for line in msg.lines() {
                            println!("cargo:warning=HLSL({src_name}): {line}");
                        }
                    }
                    let _ = (vtbl.release)(err_blob);
                }
            }

            if hr < 0 || code_blob.is_null() {
                println!("cargo:warning=D3DCompile failed for {src_name} (HRESULT=0x{hr:08X})");
                std::process::exit(1);
            }

            // SAFETY: `code_blob` is a valid `ID3DBlob` containing compiled DXBC bytecode.
            let dxbc_bytes: Vec<u8> = unsafe {
                let vtbl = &*(*code_blob.cast::<*const D3dBlobVtbl>());
                let ptr = (vtbl.get_buffer_pointer)(code_blob);
                let len = (vtbl.get_buffer_size)(code_blob);
                let slice = std::slice::from_raw_parts(ptr, len).to_vec();
                let _ = (vtbl.release)(code_blob);
                slice
            };

            if let Err(e) = std::fs::write(&dst_path, &dxbc_bytes) {
                println!(
                    "cargo:warning=Failed writing DXBC {}: {e}",
                    dst_path.display()
                );
                std::process::exit(1);
            }
        }
    }
}

fn main() {
    for path in ["HEAD", "index"] {
        if let Ok(out) = std::process::Command::new("git")
            .args(["rev-parse", "--git-path", path])
            .output()
            && out.status.success()
        {
            println!(
                "cargo:rerun-if-changed={}",
                String::from_utf8_lossy(&out.stdout).trim()
            );
        }
    }
    let revision = std::process::Command::new("git")
        .args(["describe", "--always", "--dirty", "--abbrev=10"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_else(|| "source".into());
    println!("cargo:rustc-env=SAKER_REV={}", revision.trim());
    println!(
        "cargo:rustc-env=SAKER_TARGET={}",
        std::env::var("TARGET").unwrap_or_default()
    );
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
        win_hlsl::precompile_optical_shaders();
    }
}
