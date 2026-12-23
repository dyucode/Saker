//! Zero-crate NAS / `WebDAV` / Jellyfin / Emby direct-play browser (`v1.6` P1-1).
//!
//! Uses OS-inbox `curl` (`C:\Windows\System32\curl.exe` on Windows 10/11, `/usr/bin/curl` on macOS)
//! for HTTPS/TLS + Basic Auth + `PROPFIND` with `0 KB` extra binary bloat and zero blocking on UI.

use crate::storage::{AUDIO_EXTS, MediaServerBookmark};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// Upper bound for PROPFIND / Jellyfin JSON responses (protects against memory exhaustion).
const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;

const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "m4v", "ts", "m2ts", "flv", "wmv", "mpg", "mpeg", "rmvb",
];

/// Single browsable folder or playable media item returned by SMB / `WebDAV` / Jellyfin / Emby.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteMediaItem {
    pub name: String,
    pub is_dir: bool,
    /// Direct path or zero-transcode HTTP(S) stream URL for playback.
    pub play_url: String,
    /// Next relative path (WebDAV/SMB) or item ID (Jellyfin/Emby) when `is_dir == true`.
    pub next_cursor: String,
    pub size_bytes: u64,
}

#[must_use]
fn curl_bin() -> &'static str {
    if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "/usr/bin/curl"
    }
}

#[must_use]
fn is_playable_media_name(name: &str) -> bool {
    let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let low = ext.to_ascii_lowercase();
    VIDEO_EXTS.contains(&low.as_str()) || AUDIO_EXTS.contains(&low.as_str())
}

/// Browses a saved bookmark (`"smb"` | `"webdav"` | `"jellyfin"`) at `cursor` (empty = root).
pub fn browse_bookmark(
    bm: &MediaServerBookmark,
    cursor: &str,
) -> Result<Vec<RemoteMediaItem>, String> {
    match bm.kind.to_ascii_lowercase().as_str() {
        "smb" => browse_smb_folder(if cursor.is_empty() {
            &bm.base_url
        } else {
            cursor
        }),
        "webdav" => browse_webdav(&bm.base_url, cursor, &bm.username, &bm.token_or_password),
        "jellyfin" | "emby" => browse_jellyfin(&bm.base_url, &bm.token_or_password, cursor),
        other => Err(format!("Unsupported server kind: {other}")),
    }
}

/// Lists subdirectories and playable media files inside a local or SMB UNC share (`\\NAS\Movies`).
pub fn browse_smb_folder(dir: &str) -> Result<Vec<RemoteMediaItem>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("SMB/Folder read failed: {e}"))?;
    let mut items = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.starts_with('#') {
            continue;
        }
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
        if !is_dir && !is_playable_media_name(&name) {
            continue;
        }
        let full = path.to_string_lossy().into_owned();
        items.push(RemoteMediaItem {
            name,
            is_dir,
            play_url: if is_dir { String::new() } else { full.clone() },
            next_cursor: if is_dir { full } else { String::new() },
            size_bytes: meta.map_or(0, |m| m.len()),
        });
    }
    sort_remote_items(&mut items);
    Ok(items)
}

/// Sends a `Depth: 1` `WebDAV` `PROPFIND` request (Synology, QNAP, Alist, `OpenList`, Nextcloud).
pub fn browse_webdav(
    base_url: &str,
    rel_path: &str,
    username: &str,
    password: &str,
) -> Result<Vec<RemoteMediaItem>, String> {
    let target = join_url(base_url, rel_path)?;
    let mut config = curl_base_config();
    config.push_str("request = \"PROPFIND\"\nheader = \"Depth: 1\"\n");
    if !username.is_empty() {
        let _ = writeln!(
            config,
            "user = {}",
            curl_quote(&format!("{username}:{password}"))
        );
    }
    let _ = writeln!(config, "url = {}", curl_quote(&target));
    let stdout =
        run_curl_with_config(&config).map_err(|e| format!("WebDAV PROPFIND failed: {e}"))?;
    let xml = String::from_utf8_lossy(&stdout);
    Ok(parse_webdav_propfind_xml(
        &xml, base_url, &target, username, password,
    ))
}

/// Common curl config: quiet, bounded time/size, and HTTP(S)-only for both request and redirects
/// (prevents `file://`, `smb://`, `gopher://` etc. via malicious bookmarks or server redirects).
fn curl_base_config() -> String {
    format!(
        "silent\nshow-error\nlocation\nmax-time = 10\nmax-filesize = {MAX_RESPONSE_BYTES}\n\
         proto = \"=http,https\"\nproto-redir = \"=http,https\"\n"
    )
}

/// Quotes a value for a curl `-K` config file (backslash-escapes `\\` and `\"`, strips control chars).
fn curl_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Runs curl with its configuration piped over stdin (`-K -`) so passwords, API tokens and URLs are
/// never exposed on the process command line (readable by any local process) and a URL starting
/// with `-` can never be parsed as a curl option.
fn run_curl_with_config(config: &str) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new(curl_bin());
    cmd.args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("curl spawn failed: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // Config is a few hundred bytes (far below the pipe buffer), so this cannot deadlock.
        stdin
            .write_all(config.as_bytes())
            .map_err(|e| format!("curl config write failed: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("curl wait failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(out.stdout)
}

/// Pure-Rust zero-dependency `WebDAV` `PROPFIND` XML response parser.
#[must_use]
pub fn parse_webdav_propfind_xml(
    xml: &str,
    base_url: &str,
    requested_url: &str,
    username: &str,
    password: &str,
) -> Vec<RemoteMediaItem> {
    let req_norm = requested_url.trim_end_matches('/');
    let origin = url_origin(base_url);
    let mut items = Vec::new();
    let lower = xml.to_ascii_lowercase();
    let mut pos = 0_usize;

    while let Some(start_rel) = find_xml_open_tag(&lower[pos..], "response") {
        let block_start = pos + start_rel;
        let Some(end_rel) = find_xml_close_tag(&lower[block_start..], "response") else {
            break;
        };
        let block = &xml[block_start..block_start + end_rel];
        let block_low = &lower[block_start..block_start + end_rel];
        pos = block_start + end_rel;

        let Some(href_raw) = extract_xml_tag_text(block, block_low, "href") else {
            continue;
        };
        let href = href_raw.trim();
        let full_url = if href.starts_with("http://") || href.starts_with("https://") {
            // SECURITY: never follow (or inject Basic-Auth credentials into) hrefs that point to a
            // different origin than the configured server.
            if !url_origin(href).eq_ignore_ascii_case(&origin) {
                continue;
            }
            href.to_string()
        } else {
            format!("{origin}/{}", href.trim_start_matches('/'))
        };
        if full_url
            .trim_end_matches('/')
            .eq_ignore_ascii_case(req_norm)
        {
            continue;
        }

        let is_dir = block_low.contains("collection") || href.ends_with('/');
        let decoded_seg = percent_decode(
            full_url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(""),
        );
        if decoded_seg.is_empty() || (!is_dir && !is_playable_media_name(&decoded_seg)) {
            continue;
        }
        let size_bytes = extract_xml_tag_text(block, block_low, "getcontentlength")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let play_url = if is_dir {
            String::new()
        } else {
            inject_basic_auth_url(&full_url, username, password)
        };
        let next_cursor = if is_dir {
            full_url
                .strip_prefix(base_url.trim_end_matches('/'))
                .unwrap_or(&full_url)
                .to_string()
        } else {
            String::new()
        };

        items.push(RemoteMediaItem {
            name: decoded_seg,
            is_dir,
            play_url,
            next_cursor,
            size_bytes,
        });
    }
    sort_remote_items(&mut items);
    items
}

/// Queries Jellyfin / Emby REST API for folders and zero-transcode direct-play stream URLs.
pub fn browse_jellyfin(
    base_url: &str,
    api_key: &str,
    parent_id: &str,
) -> Result<Vec<RemoteMediaItem>, String> {
    let base = base_url.trim_end_matches('/');
    let url = if parent_id.is_empty() {
        format!("{base}/Items?Recursive=false&Fields=Path,MediaSources&Limit=120")
    } else {
        format!(
            "{base}/Items?ParentId={}&Recursive=false&Fields=Path,MediaSources&Limit=120",
            percent_encode_component(parent_id)
        )
    };
    let mut config = curl_base_config();
    config.push_str("header = \"Accept: application/json\"\n");
    if !api_key.is_empty() {
        let _ = writeln!(
            config,
            "header = {}",
            curl_quote(&format!("X-Emby-Token: {api_key}"))
        );
    }
    let _ = writeln!(config, "url = {}", curl_quote(&url));
    let stdout = run_curl_with_config(&config).map_err(|e| format!("Jellyfin API failed: {e}"))?;
    let body = String::from_utf8_lossy(&stdout);
    parse_jellyfin_items_json(&body, base, api_key)
}

/// Parses Jellyfin / Emby `/Items` JSON into browsable folders and zero-transcode direct streams.
pub fn parse_jellyfin_items_json(
    json_text: &str,
    base_url: &str,
    api_key: &str,
) -> Result<Vec<RemoteMediaItem>, String> {
    let v: serde_json::Value =
        serde_json::from_str(json_text).map_err(|e| format!("Invalid Jellyfin JSON: {e}"))?;
    let Some(arr) = v.get("Items").and_then(serde_json::Value::as_array) else {
        return Ok(Vec::new());
    };
    let base = base_url.trim_end_matches('/');
    let mut items = Vec::new();
    for it in arr {
        let Some(id) = it.get("Id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let name = it
            .get("Name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Untitled")
            .to_string();
        let kind = it
            .get("Type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let is_dir = it
            .get("IsFolder")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(matches!(
                kind,
                "Folder" | "CollectionFolder" | "Series" | "Season" | "MusicAlbum" | "MusicArtist"
            ));
        let id_enc = percent_encode_component(id);
        let key_enc = percent_encode_component(api_key);
        let play_url = if is_dir {
            String::new()
        } else if kind.eq_ignore_ascii_case("Audio") {
            format!("{base}/Audio/{id_enc}/stream?static=true&api_key={key_enc}")
        } else {
            format!("{base}/Videos/{id_enc}/stream?static=true&api_key={key_enc}")
        };
        items.push(RemoteMediaItem {
            name,
            is_dir,
            play_url,
            next_cursor: if is_dir {
                id.to_string()
            } else {
                String::new()
            },
            size_bytes: 0,
        });
    }
    sort_remote_items(&mut items);
    Ok(items)
}

fn sort_remote_items(items: &mut [RemoteMediaItem]) {
    items.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
}

fn join_url(base: &str, rel: &str) -> Result<String, String> {
    if rel.is_empty() {
        return Ok(base.to_string());
    }
    if rel.starts_with("http://") || rel.starts_with("https://") {
        // SECURITY: credentials are attached to every PROPFIND, so absolute cursors must stay on
        // the bookmark's own origin.
        if url_origin(rel).eq_ignore_ascii_case(&url_origin(base)) {
            return Ok(rel.to_string());
        }
        return Err("Refusing cross-origin WebDAV path".into());
    }
    Ok(format!(
        "{}/{}",
        base.trim_end_matches('/'),
        rel.trim_start_matches('/')
    ))
}

/// RFC 3986 percent-encoding of everything except unreserved characters (`A-Z a-z 0-9 - . _ ~`).
fn percent_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn url_origin(url: &str) -> String {
    if let Some(scheme_end) = url.find("://") {
        let rest = &url[scheme_end + 3..];
        let host_end = rest.find('/').unwrap_or(rest.len());
        return url[..scheme_end + 3 + host_end].to_string();
    }
    url.trim_end_matches('/').to_string()
}

fn inject_basic_auth_url(url: &str, user: &str, pass: &str) -> String {
    if user.is_empty() {
        return url.to_string();
    }
    if let Some(idx) = url.find("://") {
        let scheme = &url[..idx + 3];
        let rest = &url[idx + 3..];
        // Only an `@` inside the authority (before the first `/`) means credentials already exist;
        // `@` in a file name must not suppress authentication.
        let authority_end = rest.find('/').unwrap_or(rest.len());
        if rest[..authority_end].contains('@') {
            return url.to_string();
        }
        // Percent-encode userinfo so passwords containing `@ : / # ?` produce a valid URL.
        return format!(
            "{scheme}{}:{}@{rest}",
            percent_encode_component(user),
            percent_encode_component(pass)
        );
    }
    url.to_string()
}

fn find_xml_open_tag(lower: &str, tag: &str) -> Option<usize> {
    let mut pos = 0;
    while let Some(lt) = lower[pos..].find('<') {
        let abs = pos + lt;
        let after = &lower[abs + 1..];
        if !after.starts_with('/') {
            let name_end = after
                .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                .unwrap_or(after.len());
            let full_name = &after[..name_end];
            let local = full_name.rsplit(':').next().unwrap_or(full_name);
            if local == tag {
                return Some(abs);
            }
        }
        pos = abs + 1;
    }
    None
}

fn find_xml_close_tag(lower: &str, tag: &str) -> Option<usize> {
    let mut pos = 0;
    while let Some(lt) = lower[pos..].find("</") {
        let abs = pos + lt;
        let after = &lower[abs + 2..];
        if let Some(gt) = after.find('>') {
            let full_name = after[..gt].trim();
            let local = full_name.rsplit(':').next().unwrap_or(full_name);
            if local == tag {
                return Some(abs + 2 + gt + 1);
            }
        }
        pos = abs + 2;
    }
    None
}

fn extract_xml_tag_text<'a>(raw: &'a str, lower: &str, tag: &str) -> Option<&'a str> {
    let open = find_xml_open_tag(lower, tag)?;
    let gt = lower[open..].find('>')?;
    let content_start = open + gt + 1;
    let close = find_xml_close_tag(&lower[content_start..], tag)?;
    let close_lt = lower[content_start..content_start + close].rfind("</")?;
    Some(&raw[content_start..content_start + close_lt])
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_webdav_propfind_xml_parsing() -> Result<(), &'static str> {
        let sample = r#"<?xml version="1.0" encoding="utf-8"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response>
            <D:href>/dav/Movies/</D:href>
            <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Movies/4K%20HDR/</D:href>
            <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Movies/Interstellar%202014.mkv</D:href>
            <D:propstat><D:prop><D:getcontentlength>4294967296</D:getcontentlength></D:prop></D:propstat>
          </D:response>
        </D:multistatus>"#;

        let items = parse_webdav_propfind_xml(
            sample,
            "https://nas.local/dav/Movies",
            "https://nas.local/dav/Movies/",
            "daniel",
            "secret",
        );
        if items.len() != 2 || !items[0].is_dir || items[0].name != "4K HDR" {
            return Err("WebDAV directory entry mismatch");
        }
        if items[1].is_dir
            || items[1].name != "Interstellar 2014.mkv"
            || !items[1]
                .play_url
                .starts_with("https://daniel:secret@nas.local/dav/Movies/Interstellar")
            || items[1].size_bytes != 4_294_967_296
        {
            return Err("WebDAV media file entry or auth URL mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_webdav_rejects_cross_origin_href_and_encodes_userinfo() -> Result<(), &'static str> {
        let sample = r#"<D:multistatus xmlns:D="DAV:">
          <D:response><D:href>https://evil.example/steal.mkv</D:href></D:response>
          <D:response><D:href>https://nas.local/dav/a@b.mkv</D:href></D:response>
        </D:multistatus>"#;
        let items = parse_webdav_propfind_xml(
            sample,
            "https://nas.local/dav",
            "https://nas.local/dav/",
            "dan",
            "p@ss:w/rd#1",
        );
        if items.len() != 1 || items[0].name != "a@b.mkv" {
            return Err("cross-origin href must be dropped");
        }
        if items[0].play_url != "https://dan:p%40ss%3Aw%2Frd%231@nas.local/dav/a@b.mkv" {
            return Err("userinfo must be percent-encoded and file-name '@' must not skip auth");
        }
        if join_url("https://nas.local/dav", "https://evil.example/x").is_ok() {
            return Err("cross-origin cursor must be refused");
        }
        if curl_quote("a\"b\\c\nd") != "\"a\\\"b\\\\cd\"" {
            return Err("curl config quoting mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_jellyfin_items_json_direct_play_urls() -> Result<(), &'static str> {
        let sample = r#"{
            "Items": [
                {"Id": "fld1", "Name": "4K Cinema", "Type": "CollectionFolder", "IsFolder": true},
                {"Id": "mov42", "Name": "Dune Part Two", "Type": "Movie", "IsFolder": false},
                {"Id": "aud9", "Name": "Nocturne Op.9", "Type": "Audio", "IsFolder": false}
            ]
        }"#;
        let items = parse_jellyfin_items_json(sample, "http://192.168.0.99:8096", "tok123")
            .map_err(|_| "parse failed")?;
        if items.len() != 3 || !items[0].is_dir || items[0].next_cursor != "fld1" {
            return Err("Jellyfin folder parsing mismatch");
        }
        if items[1].play_url
            != "http://192.168.0.99:8096/Videos/mov42/stream?static=true&api_key=tok123"
        {
            return Err("Jellyfin direct-play video stream URL mismatch");
        }
        if items[2].play_url
            != "http://192.168.0.99:8096/Audio/aud9/stream?static=true&api_key=tok123"
        {
            return Err("Jellyfin direct-play audio stream URL mismatch");
        }
        Ok(())
    }
}
