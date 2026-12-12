//! Zero-crate online subtitle search & 1-click download/mount (`v1.6` P1-2).
//!
//! Normalizes release filenames (e.g. `Batman.vs.Superman.2016.2160p.UHD.BluRay.HDR.mkv` ->
//! `"Batman vs Superman 2016"`), searches public subtitle APIs via OS-inbox `curl`, and caches
//! downloaded `.srt` / `.ass` / `.vtt` files under Saker's local data directory for instant mount.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Single online subtitle candidate returned by `search_online_subtitles`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnlineSubtitleHit {
    pub title: String,
    pub language: String,
    pub format: String,
    pub download_url: String,
}

#[must_use]
fn curl_bin() -> &'static str {
    if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "/usr/bin/curl"
    }
}

/// Cleans a noisy scene/REMUX video filename into a crisp search query for subtitle databases.
#[must_use]
pub fn clean_subtitle_search_query(path_or_title: &str) -> String {
    const NOISE_TOKENS: &[&str] = &[
        "2160p",
        "1080p",
        "720p",
        "4k",
        "uhd",
        "ultrahd",
        "bluray",
        "bdrip",
        "remux",
        "webrip",
        "web-dl",
        "webdl",
        "hdr",
        "hdr10",
        "hdr10plus",
        "dv",
        "dovi",
        "atmos",
        "truehd",
        "dts",
        "dts-hd",
        "ma",
        "x265",
        "x264",
        "hevc",
        "avc",
        "aac",
        "ac3",
        "eac3",
        "10bit",
        "8bit",
        "5.1",
        "7.1",
        "atmos7",
        "complete",
        "uhdtv",
        "60fps",
    ];
    let filename = path_or_title
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path_or_title);
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    let spaced = stem.replace(['.', '_', '[', ']', '(', ')'], " ");
    let mut kept = Vec::new();
    for tok in spaced.split_whitespace() {
        let low = tok.to_ascii_lowercase();
        if NOISE_TOKENS.contains(&low.as_str()) {
            break;
        }
        kept.push(tok);
        if kept.len() >= 8 {
            break;
        }
    }
    if kept.is_empty() {
        stem.trim().to_string()
    } else {
        kept.join(" ")
    }
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Searches public OpenSubtitles/SubDL-compatible REST endpoint for matching subtitles.
pub fn search_online_subtitles(
    path_or_title: &str,
    prefer_zh: bool,
) -> Result<Vec<OnlineSubtitleHit>, String> {
    let query = clean_subtitle_search_query(path_or_title);
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let langs = if prefer_zh { "zh,en" } else { "en,zh" };
    let encoded = url_encode_query(&query);
    let url = format!(
        "https://rest.opensubtitles.org/search/query-{encoded}/sublanguageid-{}",
        if prefer_zh { "chi,eng" } else { "eng,chi" }
    );
    let mut cmd = Command::new(curl_bin());
    cmd.args([
        "-sS",
        "-L",
        "--max-time",
        "8",
        "-H",
        "User-Agent: SakerPlayer v1.5",
        "-H",
        "Accept: application/json",
        &url,
    ]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Subtitle search failed ({langs}): {e}"))?;
    if !out.status.success() {
        return Err("Online subtitle service temporarily unreachable".to_string());
    }
    let body = String::from_utf8_lossy(&out.stdout);
    Ok(parse_opensubtitles_json(&body))
}

/// Parses `OpenSubtitles` JSON array into clean `OnlineSubtitleHit` items.
#[must_use]
pub fn parse_opensubtitles_json(json_text: &str) -> Vec<OnlineSubtitleHit> {
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(json_text)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr.iter().take(12) {
        let Some(dl) = item
            .get("SubDownloadLink")
            .or_else(|| item.get("url"))
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        if !dl.starts_with("https://") {
            continue;
        }
        let title = item
            .get("SubFileName")
            .or_else(|| item.get("MovieReleaseName"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Subtitle")
            .to_string();
        let language = item
            .get("LanguageName")
            .or_else(|| item.get("ISO639"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Unknown")
            .to_string();
        let format = item
            .get("SubFormat")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("srt")
            .to_ascii_lowercase();
        out.push(OnlineSubtitleHit {
            title,
            language,
            format,
            download_url: dl.to_string(),
        });
    }
    out
}

/// Downloads a selected online subtitle into Saker's local subtitle cache directory and returns
/// its ready-to-mount file path.
pub fn download_subtitle_to_cache(hit: &OnlineSubtitleHit) -> Result<PathBuf, String> {
    if !hit.download_url.starts_with("https://") {
        return Err("Untrusted subtitle download URL".to_string());
    }
    let dir = crate::storage::data_dir().join("subtitles");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create subtitle cache dir: {e}"))?;
    let safe_stem: String = hit
        .title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    let ext = match hit.format.as_str() {
        "ass" | "ssa" | "vtt" => hit.format.as_str(),
        _ => "srt",
    };
    let dest = dir.join(format!("{safe_stem}.{ext}"));
    let mut cmd = Command::new(curl_bin());
    cmd.args([
        "-sS",
        "-L",
        "--compressed",
        "--max-time",
        "12",
        "-H",
        "User-Agent: SakerPlayer v1.5",
        "-o",
    ]);
    cmd.arg(&dest).arg(&hit.download_url);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Subtitle download failed: {e}"))?;
    if !out.status.success() || !dest.exists() {
        return Err("Subtitle download returned an error".to_string());
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_subtitle_search_query_strips_scene_tags() -> Result<(), &'static str> {
        let q = clean_subtitle_search_query(
            r"\\192.168.0.99\Movie\Batman.vs.Superman.Dawn.Of.Justice.2016.2160p 4K UltraHD BluRay Atmos7.1 HDR.mkv",
        );
        if q != "Batman vs Superman Dawn Of Justice 2016" {
            return Err("unexpected cleaned subtitle query");
        }
        Ok(())
    }

    #[test]
    fn test_parse_opensubtitles_json_filters_https() -> Result<(), &'static str> {
        let raw = r#"[
            {"SubFileName":"Batman.zh.srt","LanguageName":"Chinese","SubFormat":"srt","SubDownloadLink":"https://dl.opensubtitles.org/sub/1.srt"},
            {"SubFileName":"Bad.srt","LanguageName":"English","SubFormat":"srt","SubDownloadLink":"http://insecure.example/1.srt"}
        ]"#;
        let hits = parse_opensubtitles_json(raw);
        if hits.len() != 1 || hits[0].language != "Chinese" {
            return Err("expected exactly 1 HTTPS subtitle hit");
        }
        Ok(())
    }
}
