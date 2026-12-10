//! Zero-dependency native Windows HTTPS update checker (`winhttp.dll`) and URL launcher (`ShellExecuteW`).
//! Checks GitHub Releases asynchronously on a dedicated OS thread with 0 KB of extra TLS crate bloat.

use std::ffi::c_void;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO_HOME_URL: &str = "https://github.com/dyucode/Saker";
pub const RELEASES_PAGE_URL: &str = "https://github.com/dyucode/Saker/releases";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpToDate(String),
    Available { version: String, url: String },
    Offline(String),
}

/// Parses a semantic version tag such as `"v0.2.0"`, `"0.3.1-rc1"`, or `"Saker-v1.0.0"`.
#[must_use]
pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw.trim();
    let start = trimmed.find(|c: char| c.is_ascii_digit())?;
    let numeric_part = &trimmed[start..];
    let core = numeric_part
        .split(['-', '+', ' '])
        .next()
        .unwrap_or(numeric_part);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

#[must_use]
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Detects whether the current process is running inside a packaged Microsoft Store / MSIX
/// container, returning its `PackageFamilyName` (e.g. `"12345dyucode.Saker_8wekyb3d8bbwe"`) when
/// packaged and `None` when running as a standalone Win32 / Portable executable.
///
/// Used to comply with Microsoft Store Certification Policy (10.2.4 / 10.8): packaged Store builds
/// delegate updates directly to Microsoft Store (`ms-windows-store://pdp/?PFN=...`) rather than
/// prompting users to download external `.exe` installers.
#[must_use]
pub fn msix_package_family_name() -> Option<&'static str> {
    static PFN_CACHE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PFN_CACHE.get_or_init(detect_msix_pfn_inner).as_deref()
}

#[cfg(target_os = "windows")]
fn detect_msix_pfn_inner() -> Option<String> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    type FnGetCurrentPackageFamilyName = unsafe extern "system" fn(*mut u32, *mut u16) -> i32;

    let kernel32_name: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
    // SAFETY: `kernel32.dll` is always mapped in every Win32 process; `GetCurrentPackageFamilyName`
    // is queried dynamically and called with a stack-allocated 128-wchar UTF-16 buffer.
    unsafe {
        let h_mod = GetModuleHandleW(kernel32_name.as_ptr());
        if h_mod.is_null() {
            return None;
        }
        let proc = GetProcAddress(h_mod, c"GetCurrentPackageFamilyName".as_ptr().cast::<u8>())?;
        let get_pfn: FnGetCurrentPackageFamilyName = std::mem::transmute(proc);
        let mut buf = [0_u16; 128];
        let mut len = buf.len() as u32;
        let rc = get_pfn(&raw mut len, buf.as_mut_ptr());
        if rc == 0 && len > 1 {
            let slice_len = (len as usize - 1).min(buf.len());
            let pfn = String::from_utf16_lossy(&buf[..slice_len])
                .trim()
                .to_string();
            if !pfn.is_empty() {
                return Some(pfn);
            }
        }
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn detect_msix_pfn_inner() -> Option<String> {
    None
}

/// Opens an `https://` or `ms-settings:` URI on a dedicated background OS thread via Win32
/// `ShellExecuteW` (zero `cmd.exe` flash, and NEVER runs `ShellExecuteW`'s internal COM/DDE
/// modal message pump on GPUI's foreground UI thread while `AppCell` is borrowed!).
pub fn open_external_url(url: &str) {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let owned_url = trimmed.to_string();
        let _ = std::thread::Builder::new()
            .name("saker-open-url".into())
            .spawn(move || {
                let verb: Vec<u16> = "open\0".encode_utf16().collect();
                let target: Vec<u16> = format!("{owned_url}\0").encode_utf16().collect();
                // SAFETY: `verb` and `target` are valid NUL-terminated UTF-16 buffers outliving
                // `ShellExecuteW`, executed off the UI thread so COM/DDE message pumping can never
                // re-enter GPUI's `WndProc` during an active `on_mouse_down` `AppCell` borrow.
                unsafe {
                    let _ = ShellExecuteW(
                        std::ptr::null_mut(),
                        verb.as_ptr(),
                        target.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        SW_SHOWNORMAL,
                    );
                }
            });
    }
}

/// Queries GitHub Releases API (`dyucode/Saker` with fallback to `dyucode/VeloMPV`) over native TLS.
#[must_use]
pub fn check_github_updates_blocking() -> UpdateCheckResult {
    let endpoints = [
        "/repos/dyucode/Saker/releases/latest",
        "/repos/dyucode/VeloMPV/releases/latest",
    ];

    let mut saw_reachable_http = false;
    for path in endpoints {
        match winhttp_get_github_json(path) {
            Ok((200, body)) => {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body)
                    && let Some(tag) = val.get("tag_name").and_then(serde_json::Value::as_str)
                {
                    let clean_ver = tag.trim_start_matches(['v', 'V']).to_string();
                    let html_url = val
                        .get("html_url")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(RELEASES_PAGE_URL)
                        .to_string();
                    if is_newer_version(APP_VERSION, tag) {
                        return UpdateCheckResult::Available {
                            version: clean_ver,
                            url: html_url,
                        };
                    }
                    return UpdateCheckResult::UpToDate(APP_VERSION.to_string());
                }
                saw_reachable_http = true;
            }
            Ok((404, _)) => {
                // Repo reachable, no published release tag yet -> current build is latest!
                saw_reachable_http = true;
            }
            Ok((status, _)) => {
                return UpdateCheckResult::Offline(format!("HTTP {status}"));
            }
            Err(_) => {}
        }
    }

    if saw_reachable_http {
        UpdateCheckResult::UpToDate(APP_VERSION.to_string())
    } else {
        UpdateCheckResult::Offline("Network unreachable".into())
    }
}

#[cfg(target_os = "windows")]
fn winhttp_get_github_json(path: &str) -> Result<(u32, String), &'static str> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type HInternet = *mut c_void;
    type WinHttpOpenFn =
        unsafe extern "system" fn(*const u16, u32, *const u16, *const u16, u32) -> HInternet;
    type WinHttpSetTimeoutsFn = unsafe extern "system" fn(HInternet, i32, i32, i32, i32) -> i32;
    type WinHttpConnectFn = unsafe extern "system" fn(HInternet, *const u16, u16, u32) -> HInternet;
    type WinHttpOpenRequestFn = unsafe extern "system" fn(
        HInternet,
        *const u16,
        *const u16,
        *const u16,
        *const u16,
        *const *const u16,
        u32,
    ) -> HInternet;
    type WinHttpSendRequestFn = unsafe extern "system" fn(
        HInternet,
        *const u16,
        u32,
        *const c_void,
        u32,
        u32,
        usize,
    ) -> i32;
    type WinHttpReceiveResponseFn = unsafe extern "system" fn(HInternet, *mut c_void) -> i32;
    type WinHttpQueryHeadersFn = unsafe extern "system" fn(
        HInternet,
        u32,
        *const u16,
        *mut c_void,
        *mut u32,
        *mut u32,
    ) -> i32;
    type WinHttpReadDataFn =
        unsafe extern "system" fn(HInternet, *mut c_void, u32, *mut u32) -> i32;
    type WinHttpCloseHandleFn = unsafe extern "system" fn(HInternet) -> i32;

    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    struct HandleGuard(HInternet, WinHttpCloseHandleFn);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Valid `HINTERNET` handle closed exactly once on scope exit.
                unsafe {
                    let _ = (self.1)(self.0);
                }
            }
        }
    }

    let dll_utf16: Vec<u16> = "winhttp.dll\0".encode_utf16().collect();
    // SAFETY: Dynamically loads standard system `winhttp.dll` and resolves documented WinHTTP symbols.
    unsafe {
        let hmod = LoadLibraryW(dll_utf16.as_ptr());
        if hmod.is_null() {
            return Err("winhttp.dll unavailable");
        }
        let open_fn = std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpOpenFn>(
            GetProcAddress(hmod, c"WinHttpOpen".as_ptr().cast::<u8>()).ok_or("WinHttpOpen")?,
        );
        let timeouts_fn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpSetTimeoutsFn>(
                GetProcAddress(hmod, c"WinHttpSetTimeouts".as_ptr().cast::<u8>())
                    .ok_or("WinHttpSetTimeouts")?,
            );
        let connect_fn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpConnectFn>(
                GetProcAddress(hmod, c"WinHttpConnect".as_ptr().cast::<u8>())
                    .ok_or("WinHttpConnect")?,
            );
        let open_req_fn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpOpenRequestFn>(
                GetProcAddress(hmod, c"WinHttpOpenRequest".as_ptr().cast::<u8>())
                    .ok_or("WinHttpOpenRequest")?,
            );
        let send_fn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpSendRequestFn>(
                GetProcAddress(hmod, c"WinHttpSendRequest".as_ptr().cast::<u8>())
                    .ok_or("WinHttpSendRequest")?,
            );
        let recv_fn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpReceiveResponseFn>(
                GetProcAddress(hmod, c"WinHttpReceiveResponse".as_ptr().cast::<u8>())
                    .ok_or("WinHttpReceiveResponse")?,
            );
        let query_hdr_fn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpQueryHeadersFn>(
                GetProcAddress(hmod, c"WinHttpQueryHeaders".as_ptr().cast::<u8>())
                    .ok_or("WinHttpQueryHeaders")?,
            );
        let read_fn = std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpReadDataFn>(
            GetProcAddress(hmod, c"WinHttpReadData".as_ptr().cast::<u8>())
                .ok_or("WinHttpReadData")?,
        );
        let close_fn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpCloseHandleFn>(
                GetProcAddress(hmod, c"WinHttpCloseHandle".as_ptr().cast::<u8>())
                    .ok_or("WinHttpCloseHandle")?,
            );

        let ua: Vec<u16> = format!("Saker/{APP_VERSION}\0").encode_utf16().collect();
        let session = HandleGuard(
            open_fn(
                ua.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            ),
            close_fn,
        );
        if session.0.is_null() {
            return Err("WinHttpOpen failed");
        }
        let _ = timeouts_fn(session.0, 4000, 4000, 5000, 5000);

        let host: Vec<u16> = "api.github.com\0".encode_utf16().collect();
        let conn = HandleGuard(
            connect_fn(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0),
            close_fn,
        );
        if conn.0.is_null() {
            return Err("WinHttpConnect failed");
        }

        let method: Vec<u16> = "GET\0".encode_utf16().collect();
        let path_w: Vec<u16> = format!("{path}\0").encode_utf16().collect();
        let req = HandleGuard(
            open_req_fn(
                conn.0,
                method.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ),
            close_fn,
        );
        if req.0.is_null() {
            return Err("WinHttpOpenRequest failed");
        }

        let hdrs: Vec<u16> = "Accept: application/vnd.github+json\r\n\0"
            .encode_utf16()
            .collect();
        if send_fn(req.0, hdrs.as_ptr(), u32::MAX, std::ptr::null(), 0, 0, 0) == 0 {
            return Err("WinHttpSendRequest failed");
        }
        if recv_fn(req.0, std::ptr::null_mut()) == 0 {
            return Err("WinHttpReceiveResponse failed");
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if query_hdr_fn(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&raw mut status_code).cast::<c_void>(),
            &raw mut status_len,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err("WinHttpQueryHeaders failed");
        }

        let mut buf = Vec::with_capacity(4096);
        let mut chunk = [0_u8; 4096];
        loop {
            let mut read_bytes: u32 = 0;
            if read_fn(
                req.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                chunk.len() as u32,
                &raw mut read_bytes,
            ) == 0
            {
                break;
            }
            if read_bytes == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..read_bytes as usize]);
            if buf.len() >= 128 * 1024 {
                break;
            }
        }

        let body = String::from_utf8_lossy(&buf).into_owned();
        Ok((status_code, body))
    }
}

#[cfg(not(target_os = "windows"))]
fn winhttp_get_github_json(_path: &str) -> Result<(u32, String), &'static str> {
    Err("Unsupported platform")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_parsing_and_comparison() -> Result<(), &'static str> {
        if parse_semver("v0.2.0") != Some((0, 2, 0)) {
            return Err("failed to parse v0.2.0");
        }
        if parse_semver("Saker-v1.4.2-beta") != Some((1, 4, 2)) {
            return Err("failed to parse Saker-v1.4.2-beta");
        }
        if !is_newer_version("0.2.0", "v0.2.1") || !is_newer_version("0.2.0", "v0.3.0") {
            return Err("newer version not detected");
        }
        if is_newer_version("0.2.0", "v0.2.0") || is_newer_version("0.2.0", "v0.1.9") {
            return Err("equal or older version falsely detected as newer");
        }
        if parse_semver("").is_some() || parse_semver("no-digits").is_some() {
            return Err("expected None for non-numeric version tags");
        }
        // Empty/whitespace URL must safely no-op without spawning a shell request
        open_external_url("   ");
        // Unpackaged cargo test runner must cleanly report None without crashing
        if msix_package_family_name().is_some() {
            return Err("expected unpackaged test binary to have no MSIX PackageFamilyName");
        }
        Ok(())
    }
}
