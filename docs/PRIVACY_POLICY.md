# Saker Privacy Policy

**Effective Date:** December 28, 2026
**Application:** Saker Player (Windows x64 & ARM64, Linux · Jetson, and macOS Editions)
**Developer:** dyucode (<https://github.com/dyucode/Saker>)

---

### 1. Zero Advertising & Zero Behavioral Telemetry
**Saker Player** is open-source (GPL-3.0) and contains **no advertising frameworks, no third-party behavioral analytics SDKs, and no telemetry servers**. We do not collect, store on developer-operated servers, or sell personal information or media playback history.

### 2. Local Storage on Your Device
Playback preferences (language, volume, subtitle layout, EQ presets), server bookmarks, recent media entries, resume timestamps, local playback statistics, and artwork/subtitle caches are stored **exclusively on your local device**. Saved server credentials are protected using Windows Data Protection API (DPAPI) where supported.

Clearing recent playback history removes recent entries and associated automatic caches. Custom artwork, pinned subtitles, server bookmarks, and preferences may be retained until you remove them or uninstall the application.

### 3. Network Access & Optional Online Matching
Saker initiates outbound network connections only for the following features:
- **Network Streams & LAN/NAS Playback:** When you open a remote stream URL (`http(s)://`, `rtsp://`), WebDAV, Jellyfin, or a local SMB/NAS share, Saker connects strictly to the media source you configure.
- **Optional Online Artwork & Subtitle Matching:** When online poster matching or online subtitle matching is enabled or manually requested, Saker sends outbound HTTPS requests to third-party metadata and subtitle services (such as IMDb suggestion endpoints, TVmaze, and OpenSubtitles) to locate relevant cover art and subtitles. Requests may include cleaned media titles derived from filenames or folder names, search queries, language preferences, episode identifiers, media IDs, file size, and a partial-file media hash (MovieHash) used for subtitle matching. **Saker never uploads your video or audio files.** Third-party services receive your IP address and standard HTTP request headers under their own privacy policies. You can disable automatic online matching in the app.
- **Update Checks (Standalone Builds Only):** When you explicitly trigger an update check in standalone builds, Saker queries the public GitHub Releases API to compare versions. Microsoft Store builds are updated exclusively by the Microsoft Store.

### 4. Contact
For privacy questions, data-handling inquiries, or security audits, please open an issue at <https://github.com/dyucode/Saker/issues>.
