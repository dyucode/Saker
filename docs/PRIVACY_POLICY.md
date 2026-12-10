# Saker Privacy Policy / 隐私政策

**Effective Date / 生效日期:** December 9, 2026  
**Application / 软件名称:** Saker (Windows Desktop & Microsoft Store Edition)  
**Developer / 开发者:** dyucode (<https://github.com/dyucode/Saker>)

---

## English

### 1. Zero Personal Data Collection & Zero Telemetry
**Saker** does **not** collect, transmit, store on external servers, or sell any personal data, device identifiers, analytics, crash telemetry, or media viewing history.

### 2. Local-Only Storage
All user preferences (such as UI language, volume, playback modes) and recent playback history (file paths and resume timestamps) are stored **exclusively locally** on your device under `%LOCALAPPDATA%\Saker` (or within the isolated Windows AppData container when installed via Microsoft Store). Uninstalling Saker or clearing recent history permanently deletes this local data.

### 3. Network Access (`internetClient` / `privateNetworkClientServer`)
Saker connects to the network **only** when explicitly initiated by you:
- **Network Stream Playback:** When you open a remote media URL (`http://`, `https://`, `rtsp://`, etc.) or play a file from a local network share (`\\NAS\...`), Saker connects directly to the media address you specified.
- **Update Check (Standalone Non-Store Builds Only):** On standalone GitHub releases, clicking *"Check for Updates"* queries the public GitHub Releases API (`api.github.com`) to compare version numbers. In the **Microsoft Store Edition**, updates are handled natively by Microsoft Store without external update checks.

### 4. Third-Party Advertising & Tracking
Saker contains **zero** advertisements, third-party tracking SDKs, or behavioral profiling.

### 5. Contact
For privacy questions or open-source audit inquiries, please open an issue at <https://github.com/dyucode/Saker/issues>.

---

## 简体中文

### 1. 零个人数据收集与零遥测
**Saker** **不会**收集、上传、在外部服务器存储或出售您的任何个人信息、设备标识符、使用统计、崩溃遥测或音视频播放记录。

### 2. 纯本地数据存储
您的所有偏好设置（界面语言、音量、播放模式等）与最近播放历史（文件路径及断点续播时间戳）**仅保存在您本机**的 `%LOCALAPPDATA%\Saker` 目录（从 Microsoft Store 安装时保存在独立的 Windows 应用本地沙箱容器内）。清空历史记录或卸载应用即可彻底移除本地数据。

### 3. 网络访问说明
Saker 仅在**您主动发起操作时**建立网络连接：
- **网络流媒体与局域网播放**：当您通过“打开网络链接”输入远程流地址（`http(s)://`、`rtsp://` 等）或打开家庭局域网共享文件（`\\NAS\...`）时，Saker 仅直连您指定的媒体源。
- **版本更新检查（仅限独立安装包）**：在独立安装版中点击“检查更新”时，程序会查询公开的 GitHub Releases 接口比对版本号；**Microsoft Store 商店版**完全由微软商店自动管理更新，不进行外部更新请求。

### 4. 零广告与零第三方追踪
Saker 100% 开源（GPL-3.0），不含任何广告组件或第三方统计追踪 SDK。

### 5. 联系方式
如有任何隐私相关疑问或代码审计需求，请访问 <https://github.com/dyucode/Saker/issues>。
