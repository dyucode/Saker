# Saker Privacy Policy

**Effective Date:** December 9, 2026
**Application:** Saker (Windows, Linux · Jetson, and macOS Editions)
**Developer:** dyucode (<https://github.com/dyucode/Saker>)

---

### 1. Zero Personal Data Collection & Zero Telemetry
**Saker** does **not** collect, transmit, store on external servers, or sell any personal information, device identifiers, usage analytics, crash telemetry, or media playback history.

### 2. Strictly Local Storage
All user preferences (language, volume, playback settings, EQ presets) and recent playback history (file paths and resume timestamps) are stored **exclusively on your local device**. Clearing recent history or uninstalling the application completely removes this local data.

### 3. Network Access
Saker initiates network connections **only when explicitly requested by you**:
- **Network Streams & LAN/NAS Playback:** When you open a remote stream URL (`http(s)://`, `rtsp://`), WebDAV, Jellyfin, or a local SMB/NAS share, Saker connects strictly to the media source you specify.
- **Update Checks (Standalone Builds Only):** When you explicitly trigger an update check in standalone builds, Saker queries the public GitHub Releases API to compare versions. Store-distributed builds are updated exclusively by the platform store.

### 4. Zero Ads & Zero Third-Party Tracking
Saker is 100% open-source (GPL-3.0) and contains no advertising frameworks or third-party tracking SDKs.

### 5. Contact
For privacy questions or security/code audit inquiries, please open an issue at <https://github.com/dyucode/Saker/issues>.
