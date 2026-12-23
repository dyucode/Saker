//! Zero-dependency native Windows HTTPS update checker (`winhttp.dll`), streaming CNG SHA-256
//! verifier (`bcrypt.dll`), silent self-updater, and URL launcher (`ShellExecuteW`).
//! Checks GitHub Releases and performs verified in-app upgrades with 0 KB of extra TLS/crypto crates.

#[cfg(target_os = "windows")]
use std::ffi::c_void;
use std::path::{Path, PathBuf};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO_HOME_URL: &str = "https://github.com/dyucode/Saker";
pub const RELEASES_PAGE_URL: &str = "https://github.com/dyucode/Saker/releases";
pub const DISCUSSIONS_PAGE_URL: &str = "https://github.com/dyucode/Saker/discussions";
pub const ISSUES_PAGE_URL: &str = "https://github.com/dyucode/Saker/issues";

const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/dyucode/Saker/releases/latest";
const MAX_JSON_BYTES: usize = 256 * 1024;
const MAX_SUMS_BYTES: usize = 64 * 1024;
const MAX_INSTALLER_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallChannel {
    /// Packaged Microsoft Store / MSIX build — updates MUST route through Microsoft Store.
    MicrosoftStore(&'static str),
    /// Standalone Windows Inno Setup installation — eligible for 1-click SHA-256 verified self-update.
    InnoInstalled,
    /// Portable ZIP / developer binary — opens the official GitHub Release page in the browser.
    Portable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub release_url: String,
    pub installer_url: Option<String>,
    pub installer_name: Option<String>,
    pub sha256sums_url: Option<String>,
}

impl AvailableUpdate {
    #[must_use]
    pub fn supports_in_app_self_update(&self) -> bool {
        detect_install_channel() == InstallChannel::InnoInstalled
            && self.installer_url.is_some()
            && self.installer_name.is_some()
            && self.sha256sums_url.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpToDate(String),
    Available(AvailableUpdate),
    Offline(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateDownloadEvent {
    Downloading { downloaded: u64, total: Option<u64> },
    Verifying,
    ReadyToInstall(PathBuf),
    Failed(String),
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

/// Classifies the active distribution channel (`MicrosoftStore`, `InnoInstalled`, or `Portable`).
#[must_use]
pub fn detect_install_channel() -> InstallChannel {
    static IS_INNO_CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(pfn) = msix_package_family_name() {
        return InstallChannel::MicrosoftStore(pfn);
    }
    let is_inno = *IS_INNO_CACHE.get_or_init(detect_inno_install_inner);
    if is_inno {
        InstallChannel::InnoInstalled
    } else {
        InstallChannel::Portable
    }
}

fn detect_inno_install_inner() -> bool {
    let Ok(exe_path) = std::env::current_exe() else {
        return false;
    };
    let Some(exe_dir) = exe_path.parent() else {
        return false;
    };
    if exe_dir.join("unins000.exe").is_file() || exe_dir.join("unins001.exe").is_file() {
        return true;
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let default_dir = PathBuf::from(local_app_data).join("Programs").join("Saker");
        if exe_dir
            .to_string_lossy()
            .eq_ignore_ascii_case(&default_dir.to_string_lossy())
        {
            return true;
        }
    }
    false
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

/// Validates that a URL uses strict HTTPS and points exclusively to trusted GitHub release hosts.
#[must_use]
pub fn is_trusted_update_https_url(url: &str) -> bool {
    let Some((host, _port, _path)) = parse_https_url(url) else {
        return false;
    };
    let host_lc = host.to_ascii_lowercase();
    host_lc == "api.github.com"
        || host_lc == "github.com"
        || host_lc == "objects.githubusercontent.com"
        || host_lc == "release-assets.githubusercontent.com"
        || host_lc.ends_with(".githubusercontent.com")
}

/// Splits an `https://host[:port]/path` URL into `(host, port, path_and_query)`.
#[must_use]
fn parse_https_url(url: &str) -> Option<(&str, u16, &str)> {
    let rest = url.trim().strip_prefix("https://")?;
    if rest.is_empty() || rest.contains('@') {
        return None;
    }
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (authority, 443_u16),
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    Some((host, port, path))
}

#[must_use]
fn is_safe_installer_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && Path::new(name).extension().is_some_and(|ext| {
            if cfg!(target_os = "macos") {
                ext.eq_ignore_ascii_case("dmg")
            } else {
                ext.eq_ignore_ascii_case("exe")
            }
        })
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Extracts the architecture-matched installer asset (`x64` / `arm64` / `macos-arm64`) and
/// `SHA256SUMS.txt` URLs from a GitHub Release JSON payload (`assets[]`).
#[must_use]
pub fn parse_release_assets(
    release_json: &serde_json::Value,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut installer_url: Option<String> = None;
    let mut installer_name: Option<String> = None;
    let mut sha256sums_url: Option<String> = None;

    if let Some(assets) = release_json
        .get("assets")
        .and_then(serde_json::Value::as_array)
    {
        for asset in assets {
            let Some(name) = asset.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let Some(dl_url) = asset
                .get("browser_download_url")
                .and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            if !is_trusted_update_https_url(dl_url) {
                continue;
            }
            if name.eq_ignore_ascii_case("SHA256SUMS.txt") {
                sha256sums_url = Some(dl_url.to_string());
            } else if installer_url.is_none()
                && ((cfg!(target_os = "macos")
                    && name.starts_with("Saker-")
                    && name.ends_with("-macos-arm64.dmg"))
                    || (!cfg!(target_os = "macos")
                        && name.starts_with("Saker-Setup-")
                        && name.ends_with(if cfg!(target_arch = "aarch64") {
                            "-arm64.exe"
                        } else {
                            "-x64.exe"
                        })))
                && is_safe_installer_filename(name)
            {
                installer_url = Some(dl_url.to_string());
                installer_name = Some(name.to_string());
            }
        }
    }

    (installer_url, installer_name, sha256sums_url)
}

/// Parses a GNU/PowerShell `SHA256SUMS.txt` file and returns the lowercase 64-hex SHA-256 digest
/// matching `target_filename` (exact filename match, ignoring leading `*` binary markers).
#[must_use]
pub fn parse_sha256sum_for_file(sums_text: &str, target_filename: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let digest = parts.next()?;
        let fname = parts.next()?.trim_start_matches('*');
        if digest.len() == 64
            && digest.bytes().all(|b| b.is_ascii_hexdigit())
            && fname.eq_ignore_ascii_case(target_filename)
        {
            return Some(digest.to_ascii_lowercase());
        }
    }
    None
}

#[must_use]
fn constant_time_eq_ascii(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Opens an `https://` or `ms-settings:` / `ms-windows-store:` URI on a dedicated background OS
/// thread via Win32 `ShellExecuteW` (zero `cmd.exe` flash, never pumps COM/DDE on GPUI UI thread).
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
    #[cfg(target_os = "macos")]
    {
        let owned_url = trimmed.to_string();
        let _ = std::thread::Builder::new()
            .name("saker-open-url".into())
            .spawn(move || {
                let _ = std::process::Command::new("/usr/bin/open")
                    .arg(&owned_url)
                    .spawn();
            });
    }
}

/// Queries GitHub Releases API (`dyucode/Saker`) over native `WinHTTP` TLS with proxy fallback.
#[must_use]
pub fn check_github_updates_blocking() -> UpdateCheckResult {
    match winhttp_get_bytes(
        GITHUB_LATEST_RELEASE_URL,
        "Accept: application/vnd.github+json\r\n",
        MAX_JSON_BYTES,
    ) {
        Ok((200, body_bytes)) => {
            let body = String::from_utf8_lossy(&body_bytes);
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body)
                && let Some(tag) = val.get("tag_name").and_then(serde_json::Value::as_str)
            {
                let clean_ver = tag.trim_start_matches(['v', 'V']).to_string();
                let release_url = val
                    .get("html_url")
                    .and_then(serde_json::Value::as_str)
                    .filter(|u| is_trusted_update_https_url(u))
                    .unwrap_or(RELEASES_PAGE_URL)
                    .to_string();
                if is_newer_version(APP_VERSION, tag) {
                    let (installer_url, installer_name, sha256sums_url) =
                        parse_release_assets(&val);
                    return UpdateCheckResult::Available(AvailableUpdate {
                        version: clean_ver,
                        release_url,
                        installer_url,
                        installer_name,
                        sha256sums_url,
                    });
                }
                return UpdateCheckResult::UpToDate(APP_VERSION.to_string());
            }
            UpdateCheckResult::Offline("Invalid release metadata".into())
        }
        Ok((404, _)) => UpdateCheckResult::UpToDate(APP_VERSION.to_string()),
        Ok((403 | 429, _)) => UpdateCheckResult::Offline("GitHub API rate limit (HTTP 403)".into()),
        Ok((status, _)) => UpdateCheckResult::Offline(format!("HTTP {status}")),
        Err(err) => UpdateCheckResult::Offline(err.to_string()),
    }
}

/// Downloads the official architecture-matched `Saker-Setup-*.exe` installer and verifies its
/// SHA-256 hash against `SHA256SUMS.txt` using Windows inbox `bcrypt.dll` in a single streaming pass.
pub fn download_and_verify_update_blocking(
    update: &AvailableUpdate,
    mut on_event: impl FnMut(UpdateDownloadEvent),
) {
    let Some(ref installer_url) = update.installer_url else {
        on_event(UpdateDownloadEvent::Failed(
            "Missing installer asset".into(),
        ));
        return;
    };
    let Some(ref installer_name) = update.installer_name else {
        on_event(UpdateDownloadEvent::Failed("Missing installer name".into()));
        return;
    };
    let Some(ref sums_url) = update.sha256sums_url else {
        on_event(UpdateDownloadEvent::Failed(
            "Release missing SHA256SUMS.txt".into(),
        ));
        return;
    };
    if !is_safe_installer_filename(installer_name)
        || !is_trusted_update_https_url(installer_url)
        || !is_trusted_update_https_url(sums_url)
    {
        on_event(UpdateDownloadEvent::Failed(
            "Untrusted release asset URL".into(),
        ));
        return;
    }

    // Step 1: Fetch official SHA256SUMS.txt first so we never download without an expected digest.
    let expected_sha256 = match winhttp_get_bytes(sums_url, "", MAX_SUMS_BYTES) {
        Ok((200, bytes)) => {
            let text = String::from_utf8_lossy(&bytes);
            if let Some(h) = parse_sha256sum_for_file(&text, installer_name) {
                h
            } else {
                on_event(UpdateDownloadEvent::Failed(
                    "Installer hash missing from SHA256SUMS.txt".into(),
                ));
                return;
            }
        }
        Ok((code, _)) => {
            on_event(UpdateDownloadEvent::Failed(format!(
                "SHA256SUMS download HTTP {code}"
            )));
            return;
        }
        Err(e) => {
            on_event(UpdateDownloadEvent::Failed(format!(
                "SHA256SUMS download failed: {e}"
            )));
            return;
        }
    };

    // Step 2: Stream installer to `%TEMP%\<installer_name>.part` while computing streaming SHA-256.
    let temp_dir = std::env::temp_dir();
    let final_path = temp_dir.join(installer_name);
    let part_path = temp_dir.join(format!("{installer_name}.part"));
    let _ = std::fs::remove_file(&part_path);

    let mut file = match std::fs::File::create(&part_path) {
        Ok(f) => f,
        Err(e) => {
            on_event(UpdateDownloadEvent::Failed(format!(
                "Temp file create error: {e}"
            )));
            return;
        }
    };

    let mut hasher = match WinSha256Hasher::new() {
        Ok(h) => h,
        Err(e) => {
            drop(file);
            let _ = std::fs::remove_file(&part_path);
            on_event(UpdateDownloadEvent::Failed(format!(
                "CNG SHA-256 init error: {e}"
            )));
            return;
        }
    };

    let mut downloaded: u64 = 0;
    let mut last_notify = std::time::Instant::now();
    let stream_res = winhttp_stream_https_url(
        installer_url,
        "",
        MAX_INSTALLER_BYTES,
        |chunk, total_len| {
            use std::io::Write;
            if file.write_all(chunk).is_err() {
                return Err("Disk write failed");
            }
            hasher.update(chunk)?;
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if last_notify.elapsed() >= std::time::Duration::from_millis(60)
                || total_len.is_some_and(|t| downloaded >= t)
            {
                last_notify = std::time::Instant::now();
                on_event(UpdateDownloadEvent::Downloading {
                    downloaded,
                    total: total_len,
                });
            }
            Ok(())
        },
    );

    drop(file);
    if let Err(e) = stream_res {
        let _ = std::fs::remove_file(&part_path);
        on_event(UpdateDownloadEvent::Failed(e.to_string()));
        return;
    }

    // Step 3: Verify cryptographic SHA-256 digest before renaming or executing.
    on_event(UpdateDownloadEvent::Verifying);
    let actual_sha256 = match hasher.finish_hex() {
        Ok(hex) => hex,
        Err(e) => {
            let _ = std::fs::remove_file(&part_path);
            on_event(UpdateDownloadEvent::Failed(format!(
                "SHA-256 finalize error: {e}"
            )));
            return;
        }
    };

    if !constant_time_eq_ascii(&actual_sha256, &expected_sha256) {
        let _ = std::fs::remove_file(&part_path);
        on_event(UpdateDownloadEvent::Failed(
            "SHA-256 checksum mismatch".into(),
        ));
        return;
    }

    let _ = std::fs::remove_file(&final_path);
    if let Err(e) = std::fs::rename(&part_path, &final_path) {
        let _ = std::fs::remove_file(&part_path);
        on_event(UpdateDownloadEvent::Failed(format!(
            "Installer finalize error: {e}"
        )));
        return;
    }

    on_event(UpdateDownloadEvent::ReadyToInstall(final_path));
}

/// Launches a SHA-256 verified Inno Setup installer in silent auto-relaunch mode.
pub fn launch_silent_installer(installer_path: &Path) -> Result<(), String> {
    if !installer_path.is_file() {
        return Err("Installer file missing".into());
    }
    std::process::Command::new(installer_path)
        .args([
            "/CURRENTUSER",
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/RELAUNCH=1",
        ])
        .spawn()
        .map_err(|e| format!("Failed to spawn installer: {e}"))?;
    Ok(())
}

// =============================================================================
// Zero-Dependency Windows Native `winhttp.dll` HTTPS Client (with Proxy Fallback)
// =============================================================================

#[cfg(target_os = "windows")]
fn winhttp_get_bytes(
    url: &str,
    extra_headers: &str,
    max_bytes: usize,
) -> Result<(u32, Vec<u8>), &'static str> {
    let mut out = Vec::with_capacity(4096);
    let status = winhttp_request_with_proxy_fallback(
        url,
        extra_headers,
        max_bytes as u64,
        (4000, 4000, 5000, 8000),
        |chunk, _total| {
            out.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    Ok((status, out))
}

#[cfg(target_os = "windows")]
fn winhttp_stream_https_url(
    url: &str,
    extra_headers: &str,
    max_bytes: u64,
    mut on_chunk: impl FnMut(&[u8], Option<u64>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let status = winhttp_request_with_proxy_fallback(
        url,
        extra_headers,
        max_bytes,
        (6000, 8000, 15000, 30000),
        |chunk, total| on_chunk(chunk, total),
    )?;
    if status == 200 {
        Ok(())
    } else {
        Err("Installer HTTP download returned non-200 status")
    }
}

#[cfg(target_os = "windows")]
fn winhttp_request_with_proxy_fallback(
    url: &str,
    extra_headers: &str,
    max_bytes: u64,
    timeouts: (i32, i32, i32, i32),
    mut on_chunk: impl FnMut(&[u8], Option<u64>) -> Result<(), &'static str>,
) -> Result<u32, &'static str> {
    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;

    if !is_trusted_update_https_url(url) {
        return Err("Untrusted HTTPS host");
    }

    let mut emitted_any_chunk = false;
    match winhttp_request_inner(
        url,
        extra_headers,
        max_bytes,
        timeouts,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        &mut |chunk, total| {
            if !chunk.is_empty() {
                emitted_any_chunk = true;
            }
            on_chunk(chunk, total)
        },
    ) {
        Ok(status) => Ok(status),
        Err(first_err) if !emitted_any_chunk => {
            // Fallback ONLY when `AUTOMATIC_PROXY` failed before any response body bytes were
            // delivered; never append a second attempt onto partially written `.part` / hash state!
            winhttp_request_inner(
                url,
                extra_headers,
                max_bytes,
                timeouts,
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                &mut on_chunk,
            )
            .or(Err(first_err))
        }
        Err(first_err) => Err(first_err),
    }
}

#[cfg(target_os = "windows")]
fn winhttp_request_inner(
    url: &str,
    extra_headers: &str,
    max_bytes: u64,
    timeouts: (i32, i32, i32, i32),
    access_type: u32,
    on_chunk: &mut impl FnMut(&[u8], Option<u64>) -> Result<(), &'static str>,
) -> Result<u32, &'static str> {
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
    type WinHttpQueryOptionFn =
        unsafe extern "system" fn(HInternet, u32, *mut c_void, *mut u32) -> i32;
    type WinHttpReadDataFn =
        unsafe extern "system" fn(HInternet, *mut c_void, u32, *mut u32) -> i32;
    type WinHttpCloseHandleFn = unsafe extern "system" fn(HInternet) -> i32;

    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_OPTION_URL: u32 = 34;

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

    let (host, port, path) = parse_https_url(url).ok_or("Invalid HTTPS URL")?;
    let dll_utf16: Vec<u16> = "winhttp.dll\0".encode_utf16().collect();

    // SAFETY: Dynamically loads standard inbox `winhttp.dll` and invokes documented WinHTTP APIs
    // with RAII `HandleGuard` cleanup and verified buffer lengths.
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
        let query_opt_fn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WinHttpQueryOptionFn>(
                GetProcAddress(hmod, c"WinHttpQueryOption".as_ptr().cast::<u8>())
                    .ok_or("WinHttpQueryOption")?,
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
                access_type,
                std::ptr::null(),
                std::ptr::null(),
                0,
            ),
            close_fn,
        );
        if session.0.is_null() {
            return Err("WinHttpOpen failed");
        }
        let _ = timeouts_fn(session.0, timeouts.0, timeouts.1, timeouts.2, timeouts.3);

        let host_w: Vec<u16> = format!("{host}\0").encode_utf16().collect();
        let conn = HandleGuard(connect_fn(session.0, host_w.as_ptr(), port, 0), close_fn);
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

        let hdrs_w: Vec<u16> = if extra_headers.is_empty() {
            Vec::new()
        } else {
            format!("{extra_headers}\0").encode_utf16().collect()
        };
        let (hdr_ptr, hdr_len) = if hdrs_w.is_empty() {
            (std::ptr::null(), 0_u32)
        } else {
            (hdrs_w.as_ptr(), u32::MAX)
        };
        if send_fn(req.0, hdr_ptr, hdr_len, std::ptr::null(), 0, 0, 0) == 0 {
            return Err("Network unreachable");
        }
        if recv_fn(req.0, std::ptr::null_mut()) == 0 {
            return Err("No response from update server");
        }

        // Verify final post-redirect URL stayed on strict HTTPS + trusted GitHub release hosts!
        let mut url_buf = [0_u16; 2048];
        let mut url_bytes = (url_buf.len() * std::mem::size_of::<u16>()) as u32;
        if query_opt_fn(
            req.0,
            WINHTTP_OPTION_URL,
            url_buf.as_mut_ptr().cast::<c_void>(),
            &raw mut url_bytes,
        ) != 0
        {
            let wchar_len = (url_bytes as usize / 2).min(url_buf.len());
            let final_url = String::from_utf16_lossy(&url_buf[..wchar_len])
                .trim_end_matches('\0')
                .to_string();
            if !is_trusted_update_https_url(&final_url) {
                return Err("Redirected to untrusted host");
            }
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

        let mut cl_buf = [0_u16; 32];
        let mut cl_bytes = (cl_buf.len() * std::mem::size_of::<u16>()) as u32;
        let content_length: Option<u64> = if query_hdr_fn(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            std::ptr::null(),
            cl_buf.as_mut_ptr().cast::<c_void>(),
            &raw mut cl_bytes,
            std::ptr::null_mut(),
        ) != 0
        {
            let wlen = (cl_bytes as usize / 2).min(cl_buf.len());
            String::from_utf16_lossy(&cl_buf[..wlen])
                .trim_matches(['\0', ' ', '\r', '\n'])
                .parse::<u64>()
                .ok()
        } else {
            None
        };

        if let Some(cl) = content_length
            && cl > max_bytes
        {
            return Err("Update payload exceeds safety size limit");
        }

        let mut chunk = vec![0_u8; 64 * 1024];
        let mut total_read: u64 = 0;
        loop {
            let mut read_bytes: u32 = 0;
            if read_fn(
                req.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                chunk.len() as u32,
                &raw mut read_bytes,
            ) == 0
            {
                return Err("Download interrupted");
            }
            if read_bytes == 0 {
                break;
            }
            total_read = total_read.saturating_add(u64::from(read_bytes));
            if total_read > max_bytes {
                return Err("Update payload exceeded safety limit");
            }
            on_chunk(&chunk[..read_bytes as usize], content_length)?;
        }

        Ok(status_code)
    }
}

#[cfg(target_os = "macos")]
fn winhttp_get_bytes(
    url: &str,
    _extra_headers: &str,
    max_bytes: usize,
) -> Result<(u32, Vec<u8>), &'static str> {
    if !is_trusted_update_https_url(url) {
        return Err("Untrusted update URL");
    }
    let output = std::process::Command::new("/usr/bin/curl")
        .args([
            "-fsSL",
            "--max-time",
            "15",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: Saker-Updater",
            url,
        ])
        .output()
        .map_err(|_| "Failed to invoke /usr/bin/curl")?;
    if !output.status.success() {
        return Err("GitHub API request failed");
    }
    if output.stdout.len() > max_bytes {
        return Err("Response exceeded maximum allowed size");
    }
    Ok((200, output.stdout))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn winhttp_get_bytes(
    _url: &str,
    _extra_headers: &str,
    _max_bytes: usize,
) -> Result<(u32, Vec<u8>), &'static str> {
    Err("Unsupported platform")
}

#[cfg(not(target_os = "windows"))]
fn winhttp_stream_https_url(
    _url: &str,
    _extra_headers: &str,
    _max_bytes: u64,
    _on_chunk: impl FnMut(&[u8], Option<u64>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    Err("Unsupported platform")
}

// =============================================================================
// Zero-Dependency Windows Native CNG SHA-256 Streaming Hasher (`bcrypt.dll`)
// =============================================================================

#[cfg(target_os = "windows")]
struct WinSha256Hasher {
    alg: *mut c_void,
    hash: *mut c_void,
    hash_data_fn: unsafe extern "system" fn(*mut c_void, *const u8, u32, u32) -> i32,
    finish_hash_fn: unsafe extern "system" fn(*mut c_void, *mut u8, u32, u32) -> i32,
    destroy_hash_fn: unsafe extern "system" fn(*mut c_void) -> i32,
    close_alg_fn: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}

#[cfg(target_os = "windows")]
impl WinSha256Hasher {
    fn new() -> Result<Self, &'static str> {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        type OpenAlgFn =
            unsafe extern "system" fn(*mut *mut c_void, *const u16, *const u16, u32) -> i32;
        type CreateHashFn = unsafe extern "system" fn(
            *mut c_void,
            *mut *mut c_void,
            *mut u8,
            u32,
            *const u8,
            u32,
            u32,
        ) -> i32;
        type HashDataFn = unsafe extern "system" fn(*mut c_void, *const u8, u32, u32) -> i32;
        type FinishHashFn = unsafe extern "system" fn(*mut c_void, *mut u8, u32, u32) -> i32;
        type DestroyHashFn = unsafe extern "system" fn(*mut c_void) -> i32;
        type CloseAlgFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;

        let dll_w: Vec<u16> = "bcrypt.dll\0".encode_utf16().collect();
        let sha256_w: Vec<u16> = "SHA256\0".encode_utf16().collect();

        // SAFETY: Dynamically loads standard inbox `bcrypt.dll` and opens a CNG `SHA256` handle
        // paired with a RAII `Drop` destructor that releases both hash and algorithm handles.
        unsafe {
            let hmod = LoadLibraryW(dll_w.as_ptr());
            if hmod.is_null() {
                return Err("bcrypt.dll unavailable");
            }
            let open_alg = std::mem::transmute::<unsafe extern "system" fn() -> isize, OpenAlgFn>(
                GetProcAddress(hmod, c"BCryptOpenAlgorithmProvider".as_ptr().cast::<u8>())
                    .ok_or("BCryptOpenAlgorithmProvider")?,
            );
            let create_hash =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateHashFn>(
                    GetProcAddress(hmod, c"BCryptCreateHash".as_ptr().cast::<u8>())
                        .ok_or("BCryptCreateHash")?,
                );
            let hash_data_fn =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, HashDataFn>(
                    GetProcAddress(hmod, c"BCryptHashData".as_ptr().cast::<u8>())
                        .ok_or("BCryptHashData")?,
                );
            let finish_hash_fn =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, FinishHashFn>(
                    GetProcAddress(hmod, c"BCryptFinishHash".as_ptr().cast::<u8>())
                        .ok_or("BCryptFinishHash")?,
                );
            let destroy_hash_fn =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, DestroyHashFn>(
                    GetProcAddress(hmod, c"BCryptDestroyHash".as_ptr().cast::<u8>())
                        .ok_or("BCryptDestroyHash")?,
                );
            let close_alg_fn =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, CloseAlgFn>(
                    GetProcAddress(hmod, c"BCryptCloseAlgorithmProvider".as_ptr().cast::<u8>())
                        .ok_or("BCryptCloseAlgorithmProvider")?,
                );

            let mut alg: *mut c_void = std::ptr::null_mut();
            if open_alg(&raw mut alg, sha256_w.as_ptr(), std::ptr::null(), 0) < 0 || alg.is_null() {
                return Err("BCryptOpenAlgorithmProvider(SHA256) failed");
            }

            let mut hash: *mut c_void = std::ptr::null_mut();
            if create_hash(
                alg,
                &raw mut hash,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                0,
                0,
            ) < 0
                || hash.is_null()
            {
                let _ = close_alg_fn(alg, 0);
                return Err("BCryptCreateHash(SHA256) failed");
            }

            Ok(Self {
                alg,
                hash,
                hash_data_fn,
                finish_hash_fn,
                destroy_hash_fn,
                close_alg_fn,
            })
        }
    }

    fn update(&mut self, data: &[u8]) -> Result<(), &'static str> {
        if data.is_empty() {
            return Ok(());
        }
        for chunk in data.chunks(1024 * 1024) {
            // SAFETY: `self.hash` is a live CNG hash handle and `chunk` is a valid readable slice.
            let st =
                unsafe { (self.hash_data_fn)(self.hash, chunk.as_ptr(), chunk.len() as u32, 0) };
            if st < 0 {
                return Err("BCryptHashData failed");
            }
        }
        Ok(())
    }

    fn finish_hex(self) -> Result<String, &'static str> {
        const HEX_CHARS: &[u8; 16] = b"0123456789abcdef";
        let mut digest = [0_u8; 32];
        // SAFETY: `self.hash` is valid and `digest` is an exact 32-byte SHA-256 output buffer.
        let st = unsafe { (self.finish_hash_fn)(self.hash, digest.as_mut_ptr(), 32, 0) };
        if st < 0 {
            return Err("BCryptFinishHash failed");
        }
        let mut hex = String::with_capacity(64);
        for b in digest {
            hex.push(HEX_CHARS[(b >> 4) as usize] as char);
            hex.push(HEX_CHARS[(b & 0x0f) as usize] as char);
        }
        Ok(hex)
    }
}

#[cfg(target_os = "windows")]
impl Drop for WinSha256Hasher {
    fn drop(&mut self) {
        // SAFETY: Releases owned CNG hash and algorithm provider handles exactly once.
        unsafe {
            if !self.hash.is_null() {
                let _ = (self.destroy_hash_fn)(self.hash);
                self.hash = std::ptr::null_mut();
            }
            if !self.alg.is_null() {
                let _ = (self.close_alg_fn)(self.alg, 0);
                self.alg = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
struct WinSha256Hasher;

#[cfg(not(target_os = "windows"))]
#[allow(clippy::unused_self)]
impl WinSha256Hasher {
    fn new() -> Result<Self, &'static str> {
        Err("Unsupported platform")
    }
    fn update(&mut self, _data: &[u8]) -> Result<(), &'static str> {
        Err("Unsupported platform")
    }
    fn finish_hex(self) -> Result<String, &'static str> {
        Err("Unsupported platform")
    }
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
        open_external_url("   ");
        if msix_package_family_name().is_some() {
            return Err("expected unpackaged test binary to have no MSIX PackageFamilyName");
        }
        Ok(())
    }

    #[test]
    fn test_trusted_url_and_release_asset_parsing() -> Result<(), &'static str> {
        if !is_trusted_update_https_url(
            "https://api.github.com/repos/dyucode/Saker/releases/latest",
        ) || !is_trusted_update_https_url(
            "https://github.com/dyucode/Saker/releases/download/v1.1.0/Saker-Setup-1.1.0-x64.exe",
        ) || !is_trusted_update_https_url(
            "https://objects.githubusercontent.com/github-production-release-asset/12345",
        ) {
            return Err("Trusted GitHub HTTPS URLs were rejected");
        }
        if is_trusted_update_https_url("http://github.com/dyucode/Saker")
            || is_trusted_update_https_url("https://evil.example.com/Saker-Setup-1.1.0-x64.exe")
            || is_trusted_update_https_url("https://github.com@evil.com/x")
        {
            return Err("Untrusted or HTTP URL was wrongly accepted");
        }

        let mock_json = serde_json::json!({
            "tag_name": "v1.1.0",
            "html_url": "https://github.com/dyucode/Saker/releases/tag/v1.1.0",
            "assets": [
                {
                    "name": "Saker-Portable-1.1.0-x64.zip",
                    "browser_download_url": "https://github.com/dyucode/Saker/releases/download/v1.1.0/Saker-Portable-1.1.0-x64.zip"
                },
                {
                    "name": "Saker-Setup-1.1.0-x64.exe",
                    "browser_download_url": "https://github.com/dyucode/Saker/releases/download/v1.1.0/Saker-Setup-1.1.0-x64.exe"
                },
                {
                    "name": "Saker-Setup-1.1.0-arm64.exe",
                    "browser_download_url": "https://github.com/dyucode/Saker/releases/download/v1.1.0/Saker-Setup-1.1.0-arm64.exe"
                },
                {
                    "name": "Saker-1.1.0-macos-arm64.dmg",
                    "browser_download_url": "https://github.com/dyucode/Saker/releases/download/v1.1.0/Saker-1.1.0-macos-arm64.dmg"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/dyucode/Saker/releases/download/v1.1.0/SHA256SUMS.txt"
                }
            ]
        });
        let expected_installer = if cfg!(target_os = "macos") {
            "Saker-1.1.0-macos-arm64.dmg"
        } else if cfg!(target_arch = "aarch64") {
            "Saker-Setup-1.1.0-arm64.exe"
        } else {
            "Saker-Setup-1.1.0-x64.exe"
        };
        let (inst_url, inst_name, sums_url) = parse_release_assets(&mock_json);
        if inst_name.as_deref() != Some(expected_installer)
            || inst_url.is_none()
            || sums_url.is_none()
        {
            return Err("Failed to parse installer and SHA256SUMS assets from release JSON");
        }

        let sums = "\u{feff}e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  Saker-Setup-1.1.0-x64.exe\n\
                    ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  *Saker-Portable-1.1.0-x64.zip\n\
                    248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1  Saker-Setup-1.1.0-arm64.exe\n\
                    cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1  Saker-Portable-1.1.0-arm64.zip\n";
        if parse_sha256sum_for_file(sums, "Saker-Setup-1.1.0-x64.exe").as_deref()
            != Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        {
            return Err("Failed to parse SHA256SUMS.txt entry for installer");
        }
        if parse_sha256sum_for_file(sums, "Saker-Portable-1.1.0-x64.zip").as_deref()
            != Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        {
            return Err("Failed to parse binary-marked SHA256SUMS.txt entry");
        }
        if parse_sha256sum_for_file(sums, "Saker-Setup-1.1.0-arm64.exe").as_deref()
            != Some("248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1")
            || parse_sha256sum_for_file(sums, "Saker-Portable-1.1.0-arm64.zip").as_deref()
                != Some("cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1")
        {
            return Err("Failed to parse ARM64 installer and portable SHA256SUMS.txt entries");
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_windows_cng_bcrypt_streaming_sha256_nist_vectors() -> Result<(), &'static str> {
        let h_empty = WinSha256Hasher::new()?.finish_hex()?;
        if h_empty != "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855" {
            return Err("CNG SHA-256 mismatch on empty vector");
        }
        let mut h_abc = WinSha256Hasher::new()?;
        h_abc.update(b"a")?;
        h_abc.update(b"bc")?;
        if h_abc.finish_hex()? != "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        {
            return Err("CNG streaming SHA-256 mismatch on 'abc' vector");
        }
        Ok(())
    }
}
