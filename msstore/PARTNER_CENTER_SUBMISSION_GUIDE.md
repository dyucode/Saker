# Saker — Microsoft Store (Partner Center) 发布操作手册

本目录与 `dist\msstore\` 已为您准备好上架 **Microsoft Store（微软应用商店）** 所需的全部原生 **MSIX 安装包**、多分辨率无底板磁贴图标、商店海报与 1080p 宣传截图、隐私政策链接及过审说明文案。

---

## 一、已生成的商店交付物清单（`dist\msstore\`）

1. **Microsoft Store 原生安装包**：
   - `dist\msstore\Saker-1.0.0.0-x64.msix`
   - 内置运行时商店环境自动识别（通过 `GetCurrentPackageFamilyName`）：在商店版中运行时，“关于与更新”页面自动切换为 **`Microsoft Store` 版本标识** 并提示 **“✓ 更新由 Microsoft Store 自动管理”**（点击按钮直达 `ms-windows-store://` 商店页），完全符合微软商店政策 `10.2.4 / 10.8`（禁止商店 MSIX 包内引导外部 `.exe` 自更新）。
   - 已自动注册 24 种音视频格式默认打开方式（`uap:FileTypeAssociation`）与终端命令别名 `saker.exe`（`uap3:AppExecutionAlias`），并通过 `makepri.exe` 打包 100%～400% 高分屏图标与 Win11 任务栏无底板（`altform-unplated`）高清图标。
2. **商店详情页视觉素材（`dist\msstore\StoreListing\`，可直接拖入后台）**：
   - **桌面端截图（1920×1080, 16:9 PNG × 4 张）**：
     - `01-Cinema-4K-HDR10-1920x1080.png`
     - `02-Lossless-WASAPI-Music-1920x1080.png`
     - `03-Minimal-Welcome-Resume-1920x1080.png`
     - `04-Preferences-Localization-1920x1080.png`
   - **商店书架海报（720×1080, 2:3）**：`Store-Poster-720x1080.png`
   - **方形宣传图（1080×1080, 1:1）**：`Store-BoxArt-1080x1080.png`
   - **横版主视觉图（1920×1080, 16:9）**：`Store-Hero-1920x1080.png`
   - **商店应用图标（300×300, 1:1）**：`Store-Logo-300x300.png`

---

## 二、上传前唯一需要替换的 1 条命令（绑定您的微软开发者身份 ID）

在 Microsoft Partner Center（<https://partner.microsoft.com/dashboard>）创建新应用并保留名称 **`Saker`**（若已被占用可用 **`Saker Player`**）后：

1. 打开左侧菜单 **Product management（产品管理） → Product identity（产品标识）**，复制微软分配给您的三项字符串：
   - **Package/Identity/Name**（例如：`12345dyucode.Saker`）
   - **Package/Identity/Publisher**（例如：`CN=XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`）
   - **Package/Properties/PublisherDisplayName**（您的开发者显示名称，例如：`dyucode`）
2. 在项目根目录执行以下单行命令（加上 `-SkipCargoBuild` 仅需 **3 秒** 即可重新压制绑定您官方 Publisher ID 的 `.msix`，**无需自己签名**，上传后微软商店会自动使用 Microsoft 官方证书免费签名！）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-msix.ps1 `
  -SkipCargoBuild `
  -Version "1.0.0.0" `
  -IdentityName "粘贴您的 Package/Identity/Name" `
  -Publisher "粘贴您的 CN=XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX" `
  -DisplayName "Saker" `
  -PublisherDisplayName "粘贴您的 PublisherDisplayName"
```

然后将重新生成的 `dist\msstore\Saker-1.0.0.0-x64.msix` 直接拖入 Partner Center 的 **Packages（程序包）** 上传框即可！

---

## 三、Partner Center 后台各必填项一键复制清单

### 1. Properties（属性与隐私政策）
- **Category（类别）**：`Photo & video`（照片和视频） → 子类别 `Video`（或 `Music`）
- **Privacy Policy URL（隐私政策网址 —— 必填！）**：
  `https://github.com/dyucode/Saker/blob/main/docs/PRIVACY_POLICY.md`
- **Website / Support Info**：
  `https://github.com/dyucode/Saker`

### 2. Restricted Capabilities（`runFullTrust` 权限审核说明 —— 强烈建议粘贴到 Notes for certification！）
微软审核员对首次提交 `runFullTrust`（桌面桥）的 MSIX 应用会核查用途。请在 **Submission options → Notes for certification（认证说明）** 中直接粘贴以下英文说明，可大幅加快一次过审速度：

```text
Saker is a native Windows 10/11 desktop media player built in Rust (using Direct3D 11 / DirectComposition and libmpv).
It requires the "runFullTrust" desktop capability to:
1. Load its bundled native hardware-accelerated decoding engine (libmpv-2.dll with D3D11VA zero-copy video output) and access Windows WASAPI Exclusive audio endpoints for bit-perfect FLAC/WAV/MP3 playback.
2. Open arbitrary local media files and folders selected by the user via standard Win32 File Open dialogs, drag-and-drop, or Windows Explorer file-type associations.

Notes for testing:
- Launch Saker and click "Open..." (or drag any .mp4 / .mkv / .mp3 / .flac file onto the window) to test video playback, Stats for Nerds (press 'I'), Picture-in-Picture (press 'P'), and Music Mode.
- Saker contains zero telemetry, zero ads, no background services/drivers, and delegates all application updates strictly to Microsoft Store.
```

### 3. Age Ratings（年龄分级问卷）
- 所有涉及暴力、成人、赌博、用户生成内容社交分享（UGC）、位置共享、应用内购买的问题全部勾选 **`No`（否）**，系统会自动生成全球通用的 **IARC 3+ / ESRB Everyone** 分级证书。

---

## 四、商店详情页文案（Store Listings：English + 简体中文）

### English (`en-US`)

- **Description**:
```text
Saker is a minimal, zero-wakeup 4K HDR10 cinema and bit-perfect WASAPI lossless music player crafted natively for Windows 10 and Windows 11 in pure Rust.

Inspired by clean darkroom optical instruments, Saker disappears behind your media: once the translucent glass controls fade out after 2.5 seconds, all UI polling timers stop completely—achieving 0 wakeups/sec and 0.0% idle UI CPU while hardware-decoded D3D11VA video frames present directly.

Whether you are watching 4K60 10-bit HDR10 movies or listening to 24-bit/96kHz FLAC studio masters over WASAPI Exclusive output, Saker switches seamlessly between a borderless cinema stage and a centered darkroom album-art music stage.

100% free, open-source (GPL-3.0), ad-free, and zero telemetry.
```

- **App Features（核心特性列表，逐条添加）**:
  1. `Zero-wakeup 4K HDR10 cinema playback powered by libmpv (vo=gpu-next) and D3D11VA hardware acceleration`
  2. `0.0% idle UI CPU once floating glass controls auto-hide—maximizing laptop battery life and frame pacing`
  3. `Dedicated audiophile Music Stage with instant cover art and WASAPI Exclusive bit-perfect audio passthrough`
  4. `High-density Stats for Nerds ('I') displaying live stream bitrate, read activity, buffer health, and HDR color telemetry`
  5. `Always-on-top Picture-in-Picture ('P') mini player and silky 1:1 pointer-locked timeline scrubbing`
  6. `100% ad-free, zero telemetry, instant <45ms cold start, with automatic English and Simplified Chinese UI`

- **Search Terms（最多 7 个搜索关键词）**:
  `video player`, `mpv`, `mkv player`, `4k hdr player`, `flac music player`, `wasapi`, `media player`

---

### 简体中文 (`zh-CN`)

- **应用描述（Description）**：
```text
Saker 是一款专为 Windows 10 / 11 原生打造的极简、零唤醒 4K HDR10 影院与 WASAPI 比特完美无损音乐播放器，采用纯 Rust、Zed GPUI（Direct3D 11）与 libmpv (vo=gpu-next) 构建。

遵循“暗房光学 · 零存在感”设计哲学，Saker 把整个屏幕完全留给画面与音乐：当半透明黑曜石玻璃控制栏在 2.5 秒后自动渐隐，所有 UI 定时器将彻底停止（0 次/秒唤醒、0.0% UI CPU 占用），由 D3D11VA 硬件解码零拷贝直通呈现每一帧画面。

无论是播放 4K60 10-bit HDR10 电影，还是聆听 24-bit/96kHz FLAC 母带级无损音乐，Saker 都会在无边框影院舞台与沉浸式专辑封面音乐舞台之间自动无缝切换，并支持 WASAPI 独占比特完美直通输出。

100% 免费开源（GPL-3.0）、零广告、零遥测追踪。
```

- **应用功能（App Features，逐条添加）**：
  1. `基于 libmpv (vo=gpu-next) 与 D3D11VA 硬件零拷贝加速的 4K HDR10 影院级播放`
  2. `控制栏渐隐后实现 0 次/秒唤醒与 0.0% UI CPU 占用，显著提升笔记本续航与高刷帧率稳定性`
  3. `专属暗房无损音乐模式：毫秒级内嵌封面解析，支持 WASAPI 独占比特完美直通输出`
  4. `专业级实时统计面板（按 I 键）：动态绘制码率、读写速率与缓冲健康度曲线及 HDR 色彩参数`
  5. `置顶画中画悬浮窗（按 P 键）与丝滑零回弹跟手进度条`
  6. `纯正原生 Rust 构建（冷启动 <45ms），100% 零广告、零遥测，支持中英双语即时切换`
