//! Built-in `libplacebo` / `mpv` GLSL shader presets & user `mpv.conf` loader (`v1.7` P2-2).
//!
//! Materializes lightweight, zero-dependency GLSL shaders into Saker's local `shaders/` folder
//! on demand and applies them live via `glsl-shaders` without restarting playback.

use std::path::PathBuf;

/// Built-in GLSL shader preset descriptors shown in Settings -> Video.
pub const GLSL_PRESETS: &[(&str, &str, &str)] = &[
    ("none", "关闭", "Off"),
    ("sharpen", "CAS 光学锐化", "CAS Optical Sharpen"),
    ("anime4k", "Anime 动漫超分", "Anime Line-Art Enhance"),
    ("krig", "暗房对比增强", "Darkroom Micro-Contrast"),
];

const SHADER_CAS_SHARPEN: &str = r"//!HOOK MAIN
//!BIND HOOKED
//!DESC Saker CAS Optical Contrast-Adaptive Sharpen

vec4 hook() {
    vec2 px = HOOKED_pt;
    vec3 c = HOOKED_texOff(vec2(0.0, 0.0)).rgb;
    vec3 n = HOOKED_texOff(vec2(0.0, -1.0)).rgb;
    vec3 s = HOOKED_texOff(vec2(0.0,  1.0)).rgb;
    vec3 e = HOOKED_texOff(vec2( 1.0, 0.0)).rgb;
    vec3 w = HOOKED_texOff(vec2(-1.0, 0.0)).rgb;
    vec3 mn = min(min(min(n, s), min(e, w)), c);
    vec3 mx = max(max(max(n, s), max(e, w)), c);
    vec3 amp = clamp(min(mn, 1.0 - mx) / max(mx, vec3(1e-4)), 0.0, 1.0);
    vec3 wt = sqrt(amp) * -0.14;
    vec3 out_rgb = clamp((c + (n + s + e + w) * wt) / (1.0 + 4.0 * wt), 0.0, 1.0);
    return vec4(out_rgb, 1.0);
}
";

const SHADER_ANIME_ENHANCE: &str = r"//!HOOK MAIN
//!BIND HOOKED
//!DESC Saker Anime Line-Art Thinning & Crisp Enhance

float luma(vec3 c) { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }

vec4 hook() {
    vec3 c = HOOKED_texOff(vec2(0.0, 0.0)).rgb;
    vec3 n = HOOKED_texOff(vec2(0.0, -1.0)).rgb;
    vec3 s = HOOKED_texOff(vec2(0.0,  1.0)).rgb;
    vec3 e = HOOKED_texOff(vec2( 1.0, 0.0)).rgb;
    vec3 w = HOOKED_texOff(vec2(-1.0, 0.0)).rgb;
    vec3 blur = (n + s + e + w) * 0.25;
    float edge = abs(luma(c) - luma(blur));
    vec3 sharp = clamp(c + (c - blur) * clamp(edge * 4.5, 0.0, 0.65), 0.0, 1.0);
    return vec4(sharp, 1.0);
}
";

const SHADER_DARKROOM_CONTRAST: &str = r"//!HOOK MAIN
//!BIND HOOKED
//!DESC Saker Darkroom Micro-Contrast & Chroma Clean

vec4 hook() {
    vec3 c = HOOKED_texOff(vec2(0.0, 0.0)).rgb;
    vec3 s_curve = c * c * (3.0 - 2.0 * c);
    vec3 out_rgb = mix(c, s_curve, 0.14);
    return vec4(clamp(out_rgb, 0.0, 1.0), 1.0);
}
";

/// Materializes the `.glsl` file for `preset_id` inside Saker's local `shaders/` directory and
/// returns its path (`None` for `"none"` or unknown preset).
#[must_use]
pub fn materialize_glsl_preset(preset_id: &str) -> Option<PathBuf> {
    let (filename, source) = match preset_id {
        "sharpen" => ("saker-cas-sharpen.glsl", SHADER_CAS_SHARPEN),
        "anime4k" => ("saker-anime-enhance.glsl", SHADER_ANIME_ENHANCE),
        "krig" => ("saker-darkroom-contrast.glsl", SHADER_DARKROOM_CONTRAST),
        _ => return None,
    };
    let dir = crate::storage::data_dir().join("shaders");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(filename);
    if !path.exists() {
        let _ = std::fs::write(&path, source);
    }
    path.exists().then_some(path)
}

/// Parses safe `key=value` entries from a user drop-in `<data_dir>/mpv.conf` file (ignoring
/// comments, blank lines, and profile headers).
#[must_use]
pub fn load_user_mpv_conf_options() -> Vec<(String, String)> {
    let path = crate::storage::data_dir().join("mpv.conf");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    parse_mpv_conf_lines(&raw)
}

/// Pure parser for user `mpv.conf` lines (unit-testable across all platforms).
#[must_use]
pub fn parse_mpv_conf_lines(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
            continue;
        }
        // Strip inline `#` comments outside quotes
        let clean = trimmed.split(" #").next().unwrap_or(trimmed).trim();
        if let Some((k, v)) = clean.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() && !key.eq_ignore_ascii_case("wid") {
                out.push((key.to_string(), val.to_string()));
            }
        } else if !clean.is_empty() && !clean.contains(char::is_whitespace) {
            out.push((clean.to_string(), "yes".to_string()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_user_mpv_conf_blocks_wid_and_parses_options() -> Result<(), &'static str> {
        let conf = "\u{feff}# User overrides\n\
                    scale=ewa_lanczossharp\n\
                    deband=yes # smooth banding\n\
                    wid=12345\n\
                    [ignore-profile]\n\
                    dither-depth=auto\n";
        let opts = parse_mpv_conf_lines(conf);
        if opts.len() != 3 {
            return Err("expected 3 parsed mpv.conf options (wid must be blocked)");
        }
        if opts[0] != ("scale".to_string(), "ewa_lanczossharp".to_string())
            || opts[1] != ("deband".to_string(), "yes".to_string())
            || opts[2] != ("dither-depth".to_string(), "auto".to_string())
        {
            return Err("unexpected mpv.conf parsed key/value pairs");
        }
        Ok(())
    }

    #[test]
    fn test_materialize_glsl_preset_writes_valid_hook() -> Result<(), &'static str> {
        let Some(p) = materialize_glsl_preset("sharpen") else {
            return Err("expected sharpen shader file");
        };
        let text = std::fs::read_to_string(&p).map_err(|_| "failed to read materialized shader")?;
        if !text.contains("//!HOOK MAIN") || !text.contains("vec4 hook()") {
            return Err("shader missing libplacebo hook header");
        }
        if materialize_glsl_preset("none").is_some() {
            return Err("none preset must not return a shader path");
        }
        Ok(())
    }
}
