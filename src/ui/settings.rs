#[allow(clippy::wildcard_imports)]
use super::*;

impl PlayerView {
    pub(super) fn render_settings_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cfg = &self.config;
        let lang = cfg.lang();
        let tab = self.settings_tab;
        let has_history = !self.history.is_empty();

        div()
            .id("settings-modal-backdrop")
            .occlude()
            .absolute()
            .top(px(36.0))
            .bottom_0()
            .left_0()
            .right_0()
            .bg(rgba(0x0406_0AC4))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.active_popover = ActivePopover::None;
                    this.sync_subtitle_margin();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("settings-modal-card")
                    .w(px(516.0))
                    .max_w(gpui::relative(0.94))
                    .max_h(gpui::relative(0.97))
                    .overflow_y_scroll()
                    .p(px(13.0))
                    .rounded(px(14.0))
                    .bg(rgb(SURFACE_OBSIDIAN))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .shadow(elevated_shadow())
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Modal Header: 4 Hierarchical Category Tabs (`通用 | 视频 | 音频 | 关于`) + Close `✕`
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child({
                                let tabs: [(SettingsTab, &'static str, &'static str, &'static str);
                                    4] = [
                                    (
                                        SettingsTab::General,
                                        "settings-tab-general",
                                        icons::SETTINGS,
                                        lang.tr("通用", "General"),
                                    ),
                                    (
                                        SettingsTab::Video,
                                        "settings-tab-video",
                                        icons::HQ_OPTICAL_ON,
                                        lang.tr("视频", "Video"),
                                    ),
                                    (
                                        SettingsTab::Audio,
                                        "settings-tab-audio",
                                        icons::AUDIO_LINES,
                                        lang.tr("音频", "Audio"),
                                    ),
                                    (
                                        SettingsTab::About,
                                        "settings-tab-about",
                                        icons::UPDATE_ARROW,
                                        lang.tr("关于", "About"),
                                    ),
                                ];
                                div()
                                    .p(px(3.0))
                                    .rounded(px(9.0))
                                    .bg(rgb(SURFACE_SLATE))
                                    .border_1()
                                    .border_color(rgba(0xFFFF_FF10))
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .children(tabs.into_iter().map(|(target, id, ic, label)| {
                                        let active = tab == target;
                                        div()
                                            .id(id)
                                            .cursor_pointer()
                                            .px(px(12.0))
                                            .h(px(28.0))
                                            .rounded(px(6.5))
                                            .bg(if active {
                                                rgba(0xFFFF_FF18)
                                            } else {
                                                rgba(0x0000_0000)
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_size(px(12.0))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if active {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.settings_tab = target;
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(icon(
                                                ic,
                                                12.5,
                                                if active {
                                                    rgb(ACCENT_AMBER)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                },
                                            ))
                                            .child(label)
                                    }))
                            })
                            .child(
                                div()
                                    .id("close-settings-btn")
                                    .cursor_pointer()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(7.0))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.active_popover = ActivePopover::None;
                                            this.sync_subtitle_margin();
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(icon(icons::CLOSE, 13.0, rgb(TEXT_MUTED))),
                            ),
                    )
                    // TABS 1–3: Hierarchical Preferences (`General` | `Video` | `Audio`)
                    .when(tab != SettingsTab::About, |card| {
                        card.child(
                            div()
                                .id("settings-general-scroll")
                                .max_h(px(412.0))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                // ── TAB: GENERAL (Language + Playback & Queue) ──
                                .when(tab == SettingsTab::General, |list| {
                                    list.child(Self::setting_section_header(lang.tr(
                                        "外观与语言",
                                        "Appearance & Language",
                                    )))
                                    // Language Switcher Row (`简体中文` | `English`)
                                    .child(
                                    div()
                                        .px(px(12.0))
                                        .py(px(4.5))
                                        .rounded(px(10.0))
                                        .bg(rgb(SURFACE_SLATE))
                                        .border_1()
                                        .border_color(rgba(0xFFFF_FF0D))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(1.0))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(lang.tr(
                                                            "界面语言 / Language",
                                                            "Interface Language / 语言",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(lang.tr(
                                                            "默认跟随系统语言，点击可即时切换",
                                                            "Follows system language by default; switches immediately",
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .p(px(2.5))
                                                .rounded(px(8.0))
                                                .bg(rgb(SURFACE_OBSIDIAN))
                                                .border_1()
                                                .border_color(rgba(0xFFFF_FF14))
                                                .flex()
                                                .items_center()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .id("lang-zh-btn")
                                                        .cursor_pointer()
                                                        .px(px(10.0))
                                                        .h(px(24.0))
                                                        .rounded(px(6.0))
                                                        .bg(if lang == UiLang::ZhCn {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(SURFACE_OBSIDIAN)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.5))
                                                        .font_weight(if lang == UiLang::ZhCn {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(if lang == UiLang::ZhCn {
                                                            rgb(ACCENT_INK)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.config.language =
                                                                    Some(UiLang::ZhCn);
                                                                save_config(&this.config);
                                                                cx.stop_propagation();
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child("简体中文"),
                                                )
                                                .child(
                                                    div()
                                                        .id("lang-en-btn")
                                                        .cursor_pointer()
                                                        .px(px(10.0))
                                                        .h(px(24.0))
                                                        .rounded(px(6.0))
                                                        .bg(if lang == UiLang::En {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(SURFACE_OBSIDIAN)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.5))
                                                        .font_weight(if lang == UiLang::En {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(if lang == UiLang::En {
                                                            rgb(ACCENT_INK)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.config.language =
                                                                    Some(UiLang::En);
                                                                save_config(&this.config);
                                                                cx.stop_propagation();
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child("English"),
                                                ),
                                        ),
                                )
                                })
                                // ── TAB: VIDEO (Decode & Quality + Display/HDR + Color EQ) ──
                                .when(tab == SettingsTab::Video, |list| {
                                    list.child(Self::setting_section_header(lang.tr(
                                        "解码与画质",
                                        "Decode & Image Quality",
                                    )))
                                    .child(self.setting_toggle_row(
                                    "sw-hq",
                                    icons::HQ_OPTICAL_ON,
                                    lang.tr(
                                        "影院 HQ 画质 (Lanczos + 去色带)",
                                        "Cinema HQ Upscaling (Lanczos + Deband)",
                                    ),
                                    lang.tr(
                                        "关闭时保持极速零拷贝最低功耗 (Q)",
                                        "Off keeps fastest zero-copy lowest power (Q)",
                                    ),
                                    cfg.hq_mode,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine() {
                                            let next = eng.toggle_hq_mode();
                                            this.config.hq_mode = next;
                                            this.snapshot.hq_mode = next;
                                            this.flash_top_badges();
                                        } else {
                                            this.config.hq_mode = !this.config.hq_mode;
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .when(self.snapshot.has_media && !self.snapshot.is_audio_only, |list| {
                                    list.child(
                                        div()
                                            .id("sw-capture-frame")
                                            .cursor_pointer()
                                            .px(px(12.0))
                                            .py(px(6.5))
                                            .rounded(px(10.0))
                                            .bg(rgb(SURFACE_SLATE))
                                            .hover(|st| st.bg(rgb(SURFACE_RESUME)))
                                            .border_1()
                                            .border_color(rgba(0xFFFF_FF0D))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(10.0))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(eng) = this.engine() {
                                                        let msg = eng.screenshot(this.config.lang());
                                                        this.active_popover = ActivePopover::None;
                                                        this.show_osd(icons::CAPTURE, msg, cx);
                                                    }
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(10.0))
                                                    .child(icon(
                                                        icons::CAPTURE,
                                                        15.0,
                                                        rgb(ACCENT_AMBER),
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(1.0))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(TEXT_PRIMARY))
                                                                    .child(lang.tr(
                                                                        "截取当前原画帧",
                                                                        "Capture Original Video Frame",
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.0))
                                                                    .text_color(rgb(TEXT_MUTED))
                                                                    .child(lang.tr(
                                                                        "保存至 Pictures\\Saker 目录 (快捷键 S)",
                                                                        "Saves original frame to Pictures\\Saker (Key: S)",
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.5))
                                                    .rounded(px(5.0))
                                                    .bg(rgba(0xFFB5_4722))
                                                    .border_1()
                                                    .border_color(rgba(0xFFB5_4766))
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(ACCENT_AMBER))
                                                    .child(lang.tr("截图", "Capture")),
                                            ),
                                    )
                                })
                                .child(self.setting_toggle_row(
                                    "sw-dr",
                                    icons::GAUGE,
                                    lang.tr(
                                        "高刷屏无抖动锁帧 (Display-Resample)",
                                        "High-Refresh Jitter-Free Sync (Display-Resample)",
                                    ),
                                    lang.tr(
                                        "对齐 120Hz/144Hz VSync 消除 24p 抖动 (R)",
                                        "Aligns 24p cadence smoothly to 120Hz/144Hz VSync (R)",
                                    ),
                                    cfg.display_resample,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine() {
                                            let next = eng.toggle_display_resample();
                                            this.config.display_resample = next;
                                            this.snapshot.display_resample = next;
                                        } else {
                                            this.config.display_resample =
                                                !this.config.display_resample;
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-force-swdec",
                                    icons::HW_CHIP,
                                    lang.tr(
                                        "强制 CPU 软解 (兼容模式)",
                                        "Force CPU Software Decode",
                                    ),
                                    lang.tr(
                                        "绕过显卡硬解，用于排查老旧核显/驱动花屏或兼容极端封装",
                                        "Bypasses GPU hwdec for legacy drivers or corrupted streams",
                                    ),
                                    cfg.force_software_decode,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.config.force_software_decode;
                                        this.config.force_software_decode = next;
                                        if let Some(eng) = this.engine() {
                                            eng.set_force_software_decode(next);
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                })
                                // ── TAB: AUDIO (Hardware Output + Audiophile DSP) ──
                                .when(tab == SettingsTab::Audio, |list| {
                                    list.child(Self::setting_section_header(lang.tr(
                                        "硬件输出",
                                        "Hardware Output",
                                    )))
                                    .child(self.setting_toggle_row(
                                    "sw-wasapi",
                                    icons::AUDIO_LINES,
                                    lang.tr(
                                        "优先使用 WASAPI 独占",
                                        "Prefer WASAPI exclusive output",
                                    ),
                                    lang.tr(
                                        "设备不支持时尝试共享输出，实际模式见统计 (E)",
                                        "Falls back to shared when available. See Stats for the active mode (E)",
                                    ),
                                    cfg.audio_exclusive,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine() {
                                            let next = eng.toggle_audio_exclusive();
                                            this.config.audio_exclusive = next;
                                            this.snapshot.audio_exclusive = next;
                                        } else {
                                            this.config.audio_exclusive =
                                                !this.config.audio_exclusive;
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-hdmi-atmos",
                                    icons::AUDIO_LINES,
                                    lang.tr(
                                        "HDMI 源码直通（Dolby Atmos / DTS:X）",
                                        "HDMI Bitstream Passthrough (Atmos / DTS:X)",
                                    ),
                                    lang.tr(
                                        "未解码直出 TrueHD / DTS-HD / EAC3 点亮功放与回音壁",
                                        "Bitstreams raw TrueHD / DTS-HD / EAC3 to AVR or Soundbar",
                                    ),
                                    cfg.hdmi_passthrough,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.config.hdmi_passthrough;
                                        this.config.hdmi_passthrough = next;
                                        save_config(&this.config);
                                        if let Some(eng) = this.engine() {
                                            eng.set_hdmi_passthrough(next);
                                        }
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                // Phase M1/M2 Pure-Rust Audiophile DSP: ReplayGain 2.0 + 10-Band PEQ / AutoEQ + Bauer Crossfeed
                                .child(Self::setting_section_header(lang.tr(
                                    "发烧级 DSP",
                                    "Audiophile DSP",
                                )))
                                .child({
                                    let rg = cfg.replay_gain;
                                    div()
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .rounded(px(10.0))
                                        .bg(rgba(0xFFFF_FF06))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(lang.tr(
                                                            "ReplayGain 响度均衡",
                                                            "ReplayGain Loudness",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(lang.tr(
                                                            "统一专辑/单曲音量并带真峰值防削波",
                                                            "Balances track/album volume with peak guard",
                                                        )),
                                                ),
                                        )
                                        .child(div().flex().items_center().gap(px(4.0)).children(
                                            [
                                                (
                                                    0_usize,
                                                    crate::audio_dsp::ReplayGainMode::Off,
                                                    lang.tr("关", "Off"),
                                                ),
                                                (
                                                    1_usize,
                                                    crate::audio_dsp::ReplayGainMode::Track,
                                                    lang.tr("单曲", "Track"),
                                                ),
                                                (
                                                    2_usize,
                                                    crate::audio_dsp::ReplayGainMode::Album,
                                                    lang.tr("专辑", "Album"),
                                                ),
                                            ]
                                            .into_iter()
                                            .map(|(idx, mode, label)| {
                                                let active = rg == mode;
                                                div()
                                                    .id(("rg-mode", idx))
                                                    .cursor_pointer()
                                                    .h(px(24.0))
                                                    .px(px(8.0))
                                                    .rounded(px(6.0))
                                                    .bg(if active {
                                                        rgba(0xFFFF_FF1F)
                                                    } else {
                                                        rgba(0xFFFF_FF0C)
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgba(0xFFB5_4766)
                                                    } else {
                                                        rgba(0x0000_0000)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(11.0))
                                                    .text_color(if active {
                                                        rgb(ACCENT_AMBER)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.config.replay_gain = mode;
                                                            save_config(&this.config);
                                                            if let Some(eng) = this.engine() {
                                                                eng.update_audio_dsp(
                                                                    mode,
                                                                    this.config.peq.clone(),
                                                                    this.config.crossfeed,
                                                                );
                                                            }
                                                            cx.notify();
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(label)
                                            }),
                                        ))
                                })
                                .child({
                                    let peq_on = cfg.peq.enabled;
                                    let is_harman = peq_on
                                        && cfg
                                            .peq
                                            .preset_name
                                            .eq_ignore_ascii_case("Harman Reference");
                                    let preset_sub = if peq_on && !cfg.peq.preset_name.is_empty() {
                                        format!("64-bit PEQ · {}", cfg.peq.preset_name)
                                    } else {
                                        lang.tr(
                                            "64-bit 10段参数均衡，支持导入 AutoEQ 耳机曲线",
                                            "64-bit 10-band PEQ with AutoEQ .txt import",
                                        )
                                        .to_string()
                                    };
                                    div()
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .rounded(px(10.0))
                                        .bg(rgba(0xFFFF_FF06))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(lang.tr(
                                                            "参数化均衡器 (PEQ)",
                                                            "Parametric EQ (PEQ)",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(preset_sub),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .id("peq-flat")
                                                        .cursor_pointer()
                                                        .h(px(24.0))
                                                        .px(px(8.0))
                                                        .rounded(px(6.0))
                                                        .bg(if peq_on {
                                                            rgba(0xFFFF_FF0C)
                                                        } else {
                                                            rgba(0xFFFF_FF1F)
                                                        })
                                                        .border_1()
                                                        .border_color(if peq_on {
                                                            rgba(0x0000_0000)
                                                        } else {
                                                            rgba(0xFFB5_4766)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.0))
                                                        .text_color(if peq_on {
                                                            rgb(TEXT_SECONDARY)
                                                        } else {
                                                            rgb(ACCENT_AMBER)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.config.peq =
                                                                    crate::audio_dsp::PeqConfig::flat();
                                                                save_config(&this.config);
                                                                if let Some(eng) = this.engine() {
                                                                    eng.update_audio_dsp(
                                                                        this.config.replay_gain,
                                                                        this.config.peq.clone(),
                                                                        this.config.crossfeed,
                                                                    );
                                                                }
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(lang.tr("平直", "Flat")),
                                                )
                                                .child(
                                                    div()
                                                        .id("peq-harman")
                                                        .cursor_pointer()
                                                        .h(px(24.0))
                                                        .px(px(8.0))
                                                        .rounded(px(6.0))
                                                        .bg(if is_harman {
                                                            rgba(0xFFFF_FF1F)
                                                        } else {
                                                            rgba(0xFFFF_FF0C)
                                                        })
                                                        .border_1()
                                                        .border_color(if is_harman {
                                                            rgba(0xFFB5_4766)
                                                        } else {
                                                            rgba(0x0000_0000)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.0))
                                                        .text_color(if is_harman {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_SECONDARY)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.config.peq =
                                                                    crate::audio_dsp::PeqConfig::harman_reference();
                                                                save_config(&this.config);
                                                                if let Some(eng) = this.engine() {
                                                                    eng.update_audio_dsp(
                                                                        this.config.replay_gain,
                                                                        this.config.peq.clone(),
                                                                        this.config.crossfeed,
                                                                    );
                                                                }
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child("Harman"),
                                                )
                                                .child(
                                                    div()
                                                        .id("peq-autoeq")
                                                        .cursor_pointer()
                                                        .h(px(24.0))
                                                        .px(px(8.0))
                                                        .rounded(px(6.0))
                                                        .bg(if peq_on && !is_harman {
                                                            rgba(0xFFFF_FF1F)
                                                        } else {
                                                            rgba(0xFFFF_FF0C)
                                                        })
                                                        .border_1()
                                                        .border_color(if peq_on && !is_harman {
                                                            rgba(0xFFB5_4766)
                                                        } else {
                                                            rgba(0x0000_0000)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.0))
                                                        .text_color(if peq_on && !is_harman {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_SECONDARY)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                Self::open_autoeq_dialog(
                                                                    this.win_handle,
                                                                    this.config.lang(),
                                                                    cx,
                                                                );
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child("AutoEQ…"),
                                                ),
                                        )
                                })
                                // Manual 10-Band PEQ Per-Band Gain Controls (live 64-bit biquad)
                                .child({
                                    let bands = cfg.peq.bands;
                                    div()
                                        .w_full()
                                        .px(px(14.0))
                                        .py(px(10.0))
                                        .border_b_1()
                                        .border_color(rgba(0xFFFF_FF0C))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.0))
                                        .children((0..10).map(|idx| {
                                            let gain = bands[idx].gain_db;
                                            let freq = bands[idx].freq_hz;
                                            let freq_label = if freq >= 1000.0 {
                                                let khz = freq / 1000.0;
                                                if (khz - khz.round()).abs() < 0.05 {
                                                    format!("{}k", khz.round() as u32)
                                                } else {
                                                    format!("{khz:.1}k")
                                                }
                                            } else {
                                                format!("{}", freq.round() as u32)
                                            };
                                            let bar_ratio =
                                                ((gain + 12.0) / 24.0).clamp(0.0, 1.0);
                                            let db_str = if gain > 0.05 {
                                                format!("+{gain:.0}")
                                            } else if gain < -0.05 {
                                                format!("{gain:.0}")
                                            } else {
                                                "0".to_string()
                                            };
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap(px(3.0))
                                                .child(
                                                    div()
                                                        .id(("peq-band-up", idx))
                                                        .cursor_pointer()
                                                        .w(px(24.0))
                                                        .h(px(18.0))
                                                        .rounded(px(4.0))
                                                        .bg(rgba(0xFFFF_FF10))
                                                        .hover(|s| s.bg(rgba(0xFFB5_4730)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                let b = &mut this.config.peq.bands
                                                                    [idx];
                                                                b.gain_db = (b.gain_db + 1.0)
                                                                    .clamp(-12.0, 12.0);
                                                                this.config.peq.enabled = true;
                                                                this.config.peq.preset_name =
                                                                    "Custom".to_string();
                                                                save_config(&this.config);
                                                                if let Some(eng) = this.engine() {
                                                                    eng.update_audio_dsp(
                                                                        this.config.replay_gain,
                                                                        this.config.peq.clone(),
                                                                        this.config.crossfeed,
                                                                    );
                                                                }
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child("+"),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(6.0))
                                                        .h(px(42.0))
                                                        .rounded(px(3.0))
                                                        .bg(rgba(0xFFFF_FF14))
                                                        .relative()
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .bottom_0()
                                                                .left_0()
                                                                .right_0()
                                                                .h(px(42.0 * bar_ratio))
                                                                .bg(if gain.abs() > 0.05 {
                                                                    rgb(ACCENT_AMBER)
                                                                } else {
                                                                    rgba(0xFFFF_FF44)
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id(("peq-band-dn", idx))
                                                        .cursor_pointer()
                                                        .w(px(24.0))
                                                        .h(px(18.0))
                                                        .rounded(px(4.0))
                                                        .bg(rgba(0xFFFF_FF10))
                                                        .hover(|s| s.bg(rgba(0xFFB5_4730)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                let b = &mut this.config.peq.bands
                                                                    [idx];
                                                                b.gain_db = (b.gain_db - 1.0)
                                                                    .clamp(-12.0, 12.0);
                                                                this.config.peq.enabled = true;
                                                                this.config.peq.preset_name =
                                                                    "Custom".to_string();
                                                                save_config(&this.config);
                                                                if let Some(eng) = this.engine() {
                                                                    eng.update_audio_dsp(
                                                                        this.config.replay_gain,
                                                                        this.config.peq.clone(),
                                                                        this.config.crossfeed,
                                                                    );
                                                                }
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child("−"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(9.5))
                                                        .text_color(if gain.abs() > 0.05 {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .child(db_str),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(freq_label),
                                                )
                                        }))
                                })
                                .child(self.setting_toggle_row(
                                    "sw-crossfeed",
                                    icons::AUDIO_LINES,
                                    lang.tr(
                                        "Bauer 耳机交叉馈送 (Crossfeed)",
                                        "Bauer Headphone Crossfeed",
                                    ),
                                    lang.tr(
                                        "700 Hz / 4.5 dB 消除耳机头中效应，久听不累",
                                        "700 Hz / 4.5 dB natural speaker soundstage on headphones",
                                    ),
                                    cfg.crossfeed,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.config.crossfeed;
                                        this.config.crossfeed = next;
                                        save_config(&this.config);
                                        if let Some(eng) = this.engine() {
                                            eng.update_audio_dsp(
                                                this.config.replay_gain,
                                                this.config.peq.clone(),
                                                next,
                                            );
                                        }
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                })
                                // ── TAB: GENERAL (Playback & Queue) ──
                                .when(tab == SettingsTab::General, |list| {
                                    list.child(Self::setting_section_header(lang.tr(
                                        "播放与列表",
                                        "Playback & Queue",
                                    )))
                                    .child(self.setting_toggle_row(
                                    "sw-auto-next",
                                    icons::NEXT,
                                    lang.tr("追剧自动连播下一集", "Auto-Next Episode"),
                                    lang.tr(
                                        "视频播完自动续播同目录下一集（Shift+N 一键跳片头 +85s）",
                                        "Auto-plays next video in folder (Shift+N skips intro +85s)",
                                    ),
                                    cfg.auto_next_episode,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_next_episode =
                                            !this.config.auto_next_episode;
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                })
                                // ── TAB: VIDEO (Color EQ + Display & HDR) ──
                                .when(tab == SettingsTab::Video, |list| {
                                    list.child(Self::setting_section_header(lang.tr(
                                        "画面调色",
                                        "Color Equalizer",
                                    )))
                                    // Video Color Equalizer (Brightness / Contrast / Saturation / Gamma)
                                    .child({
                                    let b = self.video_brightness;
                                    let c = self.video_contrast;
                                    let s = self.video_saturation;
                                    let g = self.video_gamma;
                                    let dirty = b != 0 || c != 0 || s != 0 || g != 0;
                                    div()
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .rounded(px(10.0))
                                        .bg(rgba(0xFFFF_FF06))
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(lang.tr(
                                                            "画面色彩微调 (Video EQ)",
                                                            "Video Color Equalizer",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("veq-reset")
                                                        .cursor_pointer()
                                                        .px(px(8.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .bg(rgba(0xFFFF_FF0C))
                                                        .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                                        .text_size(px(10.5))
                                                        .text_color(if dirty {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.video_brightness = 0;
                                                                this.video_contrast = 0;
                                                                this.video_saturation = 0;
                                                                this.video_gamma = 0;
                                                                if let Some(eng) = this.engine() {
                                                                    eng.set_video_eq(0, 0, 0, 0);
                                                                }
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(lang.tr("复位", "Reset")),
                                                ),
                                        )
                                        .child(div().flex().items_center().justify_between().gap(px(4.0)).children(
                                            [
                                                (0_usize, lang.tr("亮度", "Brt"), b),
                                                (1_usize, lang.tr("对比", "Con"), c),
                                                (2_usize, lang.tr("饱和", "Sat"), s),
                                                (3_usize, lang.tr("伽马", "Gam"), g),
                                            ]
                                            .into_iter()
                                            .map(|(idx, lbl, val)| {
                                                div()
                                                    .flex_1()
                                                    .px(px(6.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .bg(rgba(0x0608_0DFF))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .id(("veq-m", idx))
                                                            .cursor_pointer()
                                                            .px(px(4.0))
                                                            .text_size(px(11.0))
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    match idx {
                                                                        0 => this.video_brightness = (this.video_brightness - 5).clamp(-50, 50),
                                                                        1 => this.video_contrast = (this.video_contrast - 5).clamp(-50, 50),
                                                                        2 => this.video_saturation = (this.video_saturation - 5).clamp(-50, 50),
                                                                        _ => this.video_gamma = (this.video_gamma - 5).clamp(-50, 50),
                                                                    }
                                                                    if let Some(eng) = this.engine() {
                                                                        eng.set_video_eq(
                                                                            this.video_brightness,
                                                                            this.video_contrast,
                                                                            this.video_saturation,
                                                                            this.video_gamma,
                                                                        );
                                                                    }
                                                                    cx.notify();
                                                                    cx.stop_propagation();
                                                                }),
                                                            )
                                                            .child("-"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(if val != 0 {
                                                                rgb(ACCENT_AMBER)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .child(format!("{lbl}{val:+}")),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("veq-p", idx))
                                                            .cursor_pointer()
                                                            .px(px(4.0))
                                                            .text_size(px(11.0))
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    match idx {
                                                                        0 => this.video_brightness = (this.video_brightness + 5).clamp(-50, 50),
                                                                        1 => this.video_contrast = (this.video_contrast + 5).clamp(-50, 50),
                                                                        2 => this.video_saturation = (this.video_saturation + 5).clamp(-50, 50),
                                                                        _ => this.video_gamma = (this.video_gamma + 5).clamp(-50, 50),
                                                                    }
                                                                    if let Some(eng) = this.engine() {
                                                                        eng.set_video_eq(
                                                                            this.video_brightness,
                                                                            this.video_contrast,
                                                                            this.video_saturation,
                                                                            this.video_gamma,
                                                                        );
                                                                    }
                                                                    cx.notify();
                                                                    cx.stop_propagation();
                                                                }),
                                                            )
                                                            .child("+"),
                                                    )
                                            }),
                                        ))
                                })
                                .child(Self::setting_section_header(lang.tr(
                                    "显示与 HDR",
                                    "Display & HDR",
                                )))
                                .child(self.setting_toggle_row(
                                    "sw-auto-hdr",
                                    icons::HQ_OPTICAL_ON,
                                    lang.tr(
                                        "全屏自动开关 Windows HDR",
                                        "Auto Windows HDR Switch in Fullscreen",
                                    ),
                                    lang.tr(
                                        "HDR 影片全屏自动点亮系统 HDR，退出自动还原 SDR",
                                        "Enables Windows HDR for fullscreen HDR video and restores SDR on exit",
                                    ),
                                    cfg.auto_hdr_switch,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_hdr_switch = !this.config.auto_hdr_switch;
                                        if !this.config.auto_hdr_switch {
                                            let _ = this.display_ctrl.lock().restore_hdr();
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-auto-rr",
                                    icons::GAUGE,
                                    lang.tr(
                                        "全屏自动匹配显示器刷新率",
                                        "Auto Fullscreen Refresh-Rate Match",
                                    ),
                                    lang.tr(
                                        "24p/50p 电影全屏自动切整数倍 Hz，消除 3:2 顿挫",
                                        "Matches monitor Hz to exact video FPS multiples (24/50/60/120Hz)",
                                    ),
                                    cfg.auto_refresh_rate,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_refresh_rate =
                                            !this.config.auto_refresh_rate;
                                        if !this.config.auto_refresh_rate {
                                            this.display_ctrl.lock().restore_refresh_rate();
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                })
                                // ── TAB: GENERAL (Resume + Folder Queue + Stats) ──
                                .when(tab == SettingsTab::General, |list| {
                                    list.child(self.setting_toggle_row(
                                    "sw-resume",
                                    icons::CLOCK,
                                    lang.tr(
                                        "自动记忆并恢复上次播放进度",
                                        "Auto-Remember & Resume Playback Position",
                                    ),
                                    lang.tr(
                                        "下次打开媒体自动续播至离开位置",
                                        "Automatically resumes files where you left off",
                                    ),
                                    cfg.auto_resume,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_resume = !this.config.auto_resume;
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-folder",
                                    icons::LAYERS,
                                    lang.tr(
                                        "同目录媒体自动加入播放列表",
                                        "Auto-Queue Sibling Files in Folder",
                                    ),
                                    lang.tr(
                                        "打开本地视频或音乐时自动扫描同文件夹",
                                        "Scans folder for adjacent video or audio tracks",
                                    ),
                                    cfg.auto_folder_playlist,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_folder_playlist =
                                            !this.config.auto_folder_playlist;
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .when(self.snapshot.has_media, |list| {
                                    list.child(self.setting_toggle_row(
                                        "sw-stats-nerds",
                                        icons::ACTIVITY,
                                        lang.tr(
                                            "详细统计信息 (Stats for Nerds)",
                                            "Stats for Nerds Overlay",
                                        ),
                                        lang.tr(
                                            "显示实时码率、读取活动、缓冲健康与帧同步曲线 (右键 / I)",
                                            "Live bitrate, read activity, buffer health & sync (Right-Click / I)",
                                        ),
                                        self.show_stats,
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_stats_for_nerds(cx);
                                            cx.stop_propagation();
                                        }),
                                    ))
                                })
                                }),
                        )
                        .when(tab == SettingsTab::General, |card| {
                            card.child(
                            div()
                                .px(px(11.0))
                                .py(px(6.5))
                                .rounded(px(10.0))
                                .bg(rgb(SURFACE_SLATE))
                                .border_1()
                                .border_color(rgb(BORDER_HAIRLINE))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("jump-to-about-row")
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.settings_tab = SettingsTab::About;
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            img(ImageSource::Image(self.mark_amber.clone()))
                                                .w(px(26.0))
                                                .h(px(26.0)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(SharedString::from(format!(
                                                            "Saker v{APP_VERSION}"
                                                        ))),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(ACCENT_AMBER))
                                                        .child(lang.tr(
                                                            "查看版本与检查更新 →",
                                                            "Version info & Check for updates →",
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .when(has_history, |row| {
                                            row.child(
                                                div()
                                                    .id("clear-history-settings-btn")
                                                    .cursor_pointer()
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .rounded(px(7.0))
                                                    .bg(rgba(0xFFFF_FF12))
                                                    .hover(|s| s.bg(rgba(0xFFFF_FF20)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.history.clear();
                                                            save_history(&this.history);
                                                            let msg = this.config.lang().tr(
                                                                "已清空播放记录",
                                                                "Cleared playback history",
                                                            );
                                                            this.show_osd(icons::TRASH, msg, cx);
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(lang.tr("清空记录", "Clear History")),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("default-app-btn")
                                                .cursor_pointer()
                                                .px(px(11.0))
                                                .py(px(6.0))
                                                .rounded(px(7.0))
                                                .bg(rgb(ACCENT_AMBER))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(ACCENT_INK))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    open_external_url(
                                                        "ms-settings:defaultapps?registeredAppUser=Saker",
                                                    );
                                                    cx.stop_propagation();
                                                })
                                                .child(lang.tr("设为默认", "Set Default")),
                                        ),
                                ),
                        )
                        })
                    })
                    // TAB 2: About Page (Rich Version Metadata + Async Check for Updates)
                    .when(tab == SettingsTab::About, |card| {
                        card.child(self.render_about_tab_body(cx))
                    }),
            )
    }

    fn render_about_tab_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let upd = self.update_state.clone();

        let info_row = |label: &'static str, val: &'static str| {
            div()
                .py(px(6.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .text_xs()
                .child(div().text_color(rgb(TEXT_MUTED)).child(label))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(val),
                )
        };

        let store_pfn = crate::updater::msix_package_family_name();
        let (status_text, status_color) = if store_pfn.is_some() {
            (
                lang.tr(
                    "更新由 Microsoft Store 自动管理",
                    "Updates managed automatically by Microsoft Store",
                )
                .to_string(),
                rgb(0x34D399),
            )
        } else {
            match &upd {
                UpdateUiState::Idle => (
                    format!(
                        "{} · v{APP_VERSION}",
                        lang.tr("检查更新", "Check for Updates")
                    ),
                    rgb(TEXT_PRIMARY),
                ),
                UpdateUiState::Checking => (
                    lang.tr("正在校验最新版本…", "Checking latest build…")
                        .to_string(),
                    rgb(ACCENT_AMBER),
                ),
                UpdateUiState::UpToDate(v) => (
                    format!("{} · v{v}", lang.tr("已是最新版本", "Up to date")),
                    rgb(0x34D399),
                ),
                UpdateUiState::Available(avail) => {
                    let action = if avail.supports_in_app_self_update() {
                        lang.tr("一键更新", "Install Now")
                    } else {
                        lang.tr("点击下载", "Download")
                    };
                    (
                        format!(
                            "{} v{} · {action}",
                            lang.tr("发现新版本", "Update available"),
                            avail.version
                        ),
                        rgb(ACCENT_INK),
                    )
                }
                UpdateUiState::Downloading {
                    version,
                    downloaded,
                    total,
                } => {
                    let dl_mb = (*downloaded as f64) / (1024.0 * 1024.0);
                    let txt = if let Some(tot) = total.filter(|&t| t > 0) {
                        let tot_mb = (tot as f64) / (1024.0 * 1024.0);
                        let pct = ((*downloaded as f64 / tot as f64) * 100.0).clamp(0.0, 100.0);
                        format!(
                            "{} v{version} · {pct:.0}% ({dl_mb:.1} / {tot_mb:.1} MB)",
                            lang.tr("正在下载", "Downloading")
                        )
                    } else {
                        format!(
                            "{} v{version} · {dl_mb:.1} MB",
                            lang.tr("正在下载", "Downloading")
                        )
                    };
                    (txt, rgb(ACCENT_AMBER))
                }
                UpdateUiState::Verifying { version } => (
                    format!(
                        "{} v{version} (SHA-256)…",
                        lang.tr("正在校验签名", "Verifying")
                    ),
                    rgb(ACCENT_AMBER),
                ),
                UpdateUiState::Installing { version } => (
                    format!(
                        "{} v{version}…",
                        lang.tr("校验通过 · 正在安装并重启", "Verified · Installing")
                    ),
                    rgb(0x34D399),
                ),
                UpdateUiState::Offline(err) => (
                    format!(
                        "{} ({err})",
                        lang.tr("无法连接更新服务", "Update check unavailable")
                    ),
                    rgb(0xFCA5A5),
                ),
            }
        };

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            // Hero Brand Header
            .child(
                div()
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(rgb(SURFACE_SLATE))
                    .border_1()
                    .border_color(rgba(0xFFFF_FF12))
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(
                        div()
                            .w(px(54.0))
                            .h(px(54.0))
                            .flex_shrink_0()
                            .rounded(px(14.0))
                            .bg(rgb(SURFACE_OBSIDIAN))
                            .border_1()
                            .border_color(rgba(0xFFFF_FF22))
                            .shadow(subtle_shadow())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(ImageSource::Image(self.mark_amber.clone()))
                                    .w(px(34.0))
                                    .h(px(34.0)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .font(self.display_font.clone())
                                            .text_size(px(20.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Saker"),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(1.5))
                                            .rounded(px(999.0))
                                            .bg(rgba(0xFFB5_4724))
                                            .border_1()
                                            .border_color(rgba(0xFFB5_4766))
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(ACCENT_AMBER))
                                            .child(SharedString::from(format!("v{APP_VERSION}"))),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.0))
                                            .py(px(1.5))
                                            .rounded(px(999.0))
                                            .bg(rgba(0xFFFF_FF10))
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(if store_pfn.is_some() {
                                                "Microsoft Store"
                                            } else {
                                                "x64 Native"
                                            }),
                                    ),
                            )
                            .child(div().text_size(px(12.0)).text_color(rgb(TEXT_MUTED)).child(
                                lang.tr(
                                    "零唤醒 · 零拷贝 4K HDR 原生影院与无损音乐播放器",
                                    "Zero-Wakeup, Zero-Copy 4K HDR Native Cinema & Music Player",
                                ),
                            )),
                    ),
            )
            // Update 1: Mach Edge-Scan Full-Width Hardware Update Button (zero AI sparkles, no ✓!)
            .child({
                if let Some(pfn) = store_pfn {
                    let store_uri = format!("ms-windows-store://pdp/?PFN={pfn}");
                    div()
                        .id("open-ms-store-btn")
                        .cursor_pointer()
                        .h(px(38.0))
                        .px(px(14.0))
                        .rounded(px(8.0))
                        .bg(rgba(0x34D3_9914))
                        .border_1()
                        .border_color(rgba(0x34D3_997A))
                        .hover(|s| s.opacity(0.92))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(status_color)
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            open_external_url(&store_uri);
                            cx.stop_propagation();
                        })
                        .child(icon(icons::UPDATE_ARROW, 14.0, status_color))
                        .child(SharedString::from(status_text))
                } else {
                    let is_scanning = matches!(
                        upd,
                        UpdateUiState::Checking | UpdateUiState::Verifying { .. }
                    );
                    let is_uptodate = matches!(
                        upd,
                        UpdateUiState::UpToDate(_) | UpdateUiState::Installing { .. }
                    );
                    let dl_progress: Option<f32> = match &upd {
                        UpdateUiState::Downloading {
                            downloaded, total, ..
                        } => Some(total.filter(|&t| t > 0).map_or(0.15, |t| {
                            (*downloaded as f64 / t as f64).clamp(0.02, 1.0) as f32
                        })),
                        _ => None,
                    };
                    let avail_update = match &upd {
                        UpdateUiState::Available(avail) => Some(avail.clone()),
                        _ => None,
                    };
                    let has_avail = avail_update.is_some();
                    // Oscillating 2px amber laser-scan position (0.0 ..= 0.65) while Checking/Verifying
                    let laser_left = self.update_scan_started_at.map_or(0.0_f32, |t| {
                        let phase = (t.elapsed().as_secs_f32() / 0.68) % 2.0;
                        let tri = if phase <= 1.0 { phase } else { 2.0 - phase };
                        tri * 0.65
                    });

                    div()
                        .id("check-updates-btn")
                        .relative()
                        .overflow_hidden()
                        .cursor_pointer()
                        .h(px(38.0))
                        .px(px(14.0))
                        .rounded(px(8.0))
                        .bg(if has_avail {
                            rgba(0xFFB5_47FF)
                        } else if is_uptodate {
                            rgba(0x34D3_9914)
                        } else {
                            rgba(0x1519_24FF)
                        })
                        .border_1()
                        .border_color(if has_avail {
                            rgba(0xFFE4_ACFF)
                        } else if is_uptodate {
                            rgba(0x34D3_997A)
                        } else if is_scanning || dl_progress.is_some() {
                            rgba(0xFFB5_4773)
                        } else {
                            rgba(0xFFFF_FF21)
                        })
                        .hover(|s| s.opacity(0.94))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(status_color)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(ref avail) = avail_update {
                                    this.trigger_update_install(avail.clone(), cx);
                                } else {
                                    this.trigger_update_check(cx);
                                }
                                cx.stop_propagation();
                            }),
                        )
                        .child(icon(icons::UPDATE_ARROW, 14.0, status_color))
                        .child(SharedString::from(status_text))
                        .when_some(dl_progress, |btn, pct| {
                            btn.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .w(gpui::relative(pct))
                                    .h(px(2.5))
                                    .bg(rgb(ACCENT_AMBER)),
                            )
                        })
                        .when(is_scanning, |btn| {
                            btn.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left(gpui::relative(laser_left))
                                    .w(gpui::relative(0.35))
                                    .h(px(2.0))
                                    .bg(linear_gradient(
                                        90.0,
                                        linear_color_stop(rgba(0xFFB5_4700), 0.0),
                                        linear_color_stop(rgba(0xFFF4_D6FF), 0.5),
                                    )),
                            )
                        })
                }
            })
            // Version & Architecture Metadata Table
            .child(
                div()
                    .rounded(px(10.0))
                    .bg(rgb(SURFACE_SLATE))
                    .border_1()
                    .border_color(rgba(0xFFFF_FF0F))
                    .flex()
                    .flex_col()
                    .child(info_row(
                        lang.tr("应用版本", "Version"),
                        concat!(
                            env!("CARGO_PKG_VERSION"),
                            " · ",
                            env!("SAKER_REV"),
                            " · ",
                            env!("SAKER_TARGET")
                        ),
                    ))
                    .child(div().h(px(1.0)).mx(px(12.0)).bg(rgba(0xFFFF_FF0B)))
                    .child(info_row(
                        lang.tr("图形引擎", "UI Engine"),
                        if cfg!(target_os = "macos") {
                            "Zed GPUI 0.2.2 (Apple Metal · VideoToolbox)"
                        } else {
                            "Zed GPUI 0.2.2 (Direct3D 11 / DirectComposition)"
                        },
                    ))
                    .child(div().h(px(1.0)).mx(px(12.0)).bg(rgba(0xFFFF_FF0B)))
                    .child(info_row(
                        lang.tr("媒体内核", "Media Core"),
                        "Pure-Rust MF/D3D11 Optical + libmpv Fallback",
                    ))
                    .child(div().h(px(1.0)).mx(px(12.0)).bg(rgba(0xFFFF_FF0B)))
                    .child(info_row(
                        lang.tr("音频输出", "Audio Output"),
                        "Windows WASAPI (Shared & Exclusive · Auto-Rate Negotiation)",
                    ))
                    .child(div().h(px(1.0)).mx(px(12.0)).bg(rgba(0xFFFF_FF0B)))
                    .child(info_row(
                        lang.tr("开源许可", "License & Build"),
                        "GPL-3.0 · Rust 2024 Edition",
                    )),
            )
            // Footer Actions: Zero-Telemetry Diagnostics + Minimal Copy Version | GitHub / Discussions / Issues / Releases
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .id("open-diagnostics-from-about-btn")
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .h(px(30.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFB5_4718))
                                    .border_1()
                                    .border_color(rgba(0xFFB5_4744))
                                    .hover(|s| s.bg(rgba(0xFFB5_4728)))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_diagnostics_modal(window, cx);
                                    }))
                                    .child(icon(icons::ACTIVITY, 12.0, rgb(ACCENT_AMBER)))
                                    .child(lang.tr("诊断与反馈…", "Diagnostics…")),
                            )
                            .child(
                                div()
                                    .id("copy-about-info-btn")
                                    .cursor_pointer()
                                    .px(px(9.0))
                                    .h(px(30.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFFF_FF12))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF20)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let summary = format!(
                                            "Saker v{APP_VERSION} ({} · {})",
                                            crate::diagnostics::BUILD_GIT_REV,
                                            crate::diagnostics::BUILD_TARGET,
                                        );
                                        cx.write_to_clipboard(ClipboardItem::new_string(summary));
                                        let msg = this.config.lang().tr(
                                            "已复制版本信息到剪贴板",
                                            "Copied version info to clipboard",
                                        );
                                        this.show_osd(icons::CHECK, msg, cx);
                                    }))
                                    .child(lang.tr("复制版本", "Copy Version")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .id("open-github-btn")
                                    .cursor_pointer()
                                    .px(px(8.5))
                                    .h(px(30.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFFF_FF10))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF1E)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_click(|_, _, _| {
                                        open_external_url(REPO_HOME_URL);
                                    })
                                    .child("GitHub"),
                            )
                            .child(
                                div()
                                    .id("open-discussions-btn")
                                    .cursor_pointer()
                                    .px(px(8.5))
                                    .h(px(30.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFFF_FF10))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF1E)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_click(|_, _, _| {
                                        open_external_url(DISCUSSIONS_PAGE_URL);
                                    })
                                    .child(lang.tr("社区讨论", "Discussions")),
                            )
                            .child(
                                div()
                                    .id("open-issues-btn")
                                    .cursor_pointer()
                                    .px(px(8.5))
                                    .h(px(30.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFFF_FF10))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF1E)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_click(|_, _, _| {
                                        open_external_url(ISSUES_PAGE_URL);
                                    })
                                    .child("Issues"),
                            )
                            .child(
                                div()
                                    .id("open-releases-btn")
                                    .cursor_pointer()
                                    .px(px(8.5))
                                    .h(px(30.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFFF_FF14))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF22)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(|_, _, _| {
                                        open_external_url(RELEASES_PAGE_URL);
                                    })
                                    .child(lang.tr("发行说明", "Releases")),
                            ),
                    ),
            )
    }

    fn setting_section_header(title: &'static str) -> impl IntoElement {
        div()
            .pt(px(4.0))
            .pb(px(1.0))
            .px(px(4.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgba(0xFFFF_FF78))
            .child(title)
    }

    fn setting_toggle_row(
        &self,
        id: &'static str,
        icon_path: &'static str,
        title: &'static str,
        subtitle: &'static str,
        is_on: bool,
        on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let _ = self;
        div()
            .id(id)
            .cursor_pointer()
            .px(px(12.0))
            .py(px(4.5))
            .rounded(px(10.0))
            .bg(rgb(SURFACE_SLATE))
            .border_1()
            .border_color(rgba(0xFFFF_FF0D))
            .hover(|st| st.bg(rgb(SURFACE_RESUME)))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .on_mouse_down(MouseButton::Left, on_click)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(icon(
                        icon_path,
                        15.0,
                        if is_on {
                            rgb(ACCENT_AMBER)
                        } else {
                            rgb(TEXT_MUTED)
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(subtitle),
                            ),
                    ),
            )
            // Toggle 2: Camera Hardware Detent Switch (48×22 darkroom trough + 3×10 amber LED + physical detent knob)
            .child(
                div()
                    .relative()
                    .w(px(48.0))
                    .h(px(22.0))
                    .flex_shrink_0()
                    .rounded(px(5.0))
                    .bg(rgb(0x0D1017))
                    .border_1()
                    .border_color(if is_on {
                        rgba(0xFFB5_478C)
                    } else {
                        rgba(0xFFFF_FF24)
                    })
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .ml(px(6.0))
                            .w(px(3.0))
                            .h(px(10.0))
                            .rounded(px(1.5))
                            .bg(if is_on {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgba(0xFFFF_FF2E)
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(2.0))
                            .left(px(if is_on { 22.0 } else { 2.0 }))
                            .w(px(22.0))
                            .h(px(16.0))
                            .rounded(px(3.0))
                            .bg(if is_on {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgb(0x2A3142)
                            })
                            .border_1()
                            .border_color(if is_on {
                                rgb(0xFFE4AC)
                            } else {
                                rgba(0xFFFF_FF29)
                            }),
                    ),
            )
    }

    // =========================================================================
    // Right-Click Context Menu (Clean & Minimal: Play/Pause, Open, PiP, Stats for Nerds)
    // =========================================================================
}
