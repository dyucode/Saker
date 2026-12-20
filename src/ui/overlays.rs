#[allow(clippy::wildcard_imports)]
use super::*;

impl PlayerView {
    pub(super) fn render_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.config.lang();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width);
        let win_h = f32::from(vp.height);
        let menu_w = 248.0_f32;
        let menu_h = if self.snapshot.is_audio_only {
            196.0_f32
        } else {
            264.0_f32
        };
        let x = self
            .context_menu_pos
            .0
            .clamp(8.0, (win_w - menu_w - 8.0).max(8.0));
        let y = self
            .context_menu_pos
            .1
            .clamp(38.0, (win_h - menu_h - 8.0).max(38.0));
        let is_paused = self.snapshot.is_paused;
        let is_audio = self.snapshot.is_audio_only;
        let stats_on = self.show_stats;
        let pip_on = self.is_pip;

        let item = |id: &'static str,
                    ic: &'static str,
                    label: &'static str,
                    hint: &'static str,
                    checked: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .hover(|st| st.bg(rgba(0xFFFF_FF14)))
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(12.5))
                .text_color(if checked {
                    rgb(ACCENT_AMBER)
                } else {
                    rgb(TEXT_PRIMARY)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .child(icon(
                            ic,
                            13.5,
                            if checked {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgb(TEXT_SECONDARY)
                            },
                        ))
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .when(checked, |r| {
                            r.child(icon(icons::CHECK, 12.0, rgb(ACCENT_AMBER)))
                        })
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(hint),
                        ),
                )
        };

        div()
            .id("player-context-menu")
            .occlude()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(menu_w))
            .p(px(6.0))
            .rounded(px(10.0))
            .bg(rgba(0x0E12_1BEB))
            .border_1()
            .border_color(rgba(0xFFFF_FF22))
            .shadow(elevated_shadow())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                item(
                    "ctx-play-pause",
                    if is_paused { icons::PLAY } else { icons::PAUSE },
                    if is_paused {
                        lang.tr("继续播放", "Resume")
                    } else {
                        lang.tr("暂停播放", "Pause")
                    },
                    "Space",
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        this.toggle_play_or_replay(cx);
                        cx.stop_propagation();
                    }),
                ),
            )
            .child(
                item(
                    "ctx-open-file",
                    icons::UPLOAD,
                    lang.tr("打开文件…", "Open File…"),
                    "O",
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        Self::open_file_dialog(this.win_handle, lang, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
            )
            .child(
                item(
                    "ctx-open-url",
                    icons::PLUS,
                    lang.tr("打开网络链接…", "Open URL…"),
                    "Ctrl+U",
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.open_url_dialog(cx);
                        cx.stop_propagation();
                    }),
                ),
            )
            .when(!is_audio, |m| {
                let sub_ed_on = self.sub_direct_adjust_open;
                m.child(
                    item(
                        "ctx-sub-editor",
                        icons::SUBTITLES,
                        lang.tr("画面字幕位置与样式…", "Adjust Subtitles on Video…"),
                        "Alt+Drag",
                        sub_ed_on,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.active_popover = ActivePopover::None;
                            this.toggle_interactive_subtitle_editor(cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(
                    item(
                        "ctx-pip",
                        icons::PIP_ENTER,
                        lang.tr("画中画模式", "Picture in Picture"),
                        "P",
                        pip_on,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.active_popover = ActivePopover::None;
                            this.toggle_pip(window, cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
            })
            .child(div().my(px(2.0)).h(px(1.0)).bg(rgba(0xFFFF_FF14)))
            .child(
                item(
                    "ctx-stats-nerds",
                    icons::ACTIVITY,
                    lang.tr("统计信息 (Stats for Nerds)", "Stats for Nerds"),
                    "I",
                    stats_on,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        this.toggle_stats_for_nerds(cx);
                        cx.stop_propagation();
                    }),
                ),
            )
            .child(
                item(
                    "ctx-report-issue",
                    icons::SPARKLES,
                    lang.tr("诊断与问题反馈…", "Report Playback Issue…"),
                    "",
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.open_diagnostics_modal(window, cx);
                        cx.stop_propagation();
                    }),
                ),
            )
    }

    // =========================================================================
    // YouTube-Style High-Density `Stats for Nerds` Overlay (Right-Click or `I`)
    // =========================================================================
    pub(super) fn render_stats_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const LABEL_W: f32 = 126.0;
        const STRIP_W: f32 = 180.0; // 60 contiguous 3px columns = 180px solid chart!
        const STRIP_H: f32 = 13.0;

        let s = &self.snapshot;
        let lang = self.config.lang();
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width).round() as i32;
        let vp_h = f32::from(vp.height).round() as i32;
        let scale = window.scale_factor();

        let file_name = Path::new(s.file_path.as_ref())
            .file_name()
            .map_or_else(|| s.title.to_string(), |n| n.to_string_lossy().into_owned());
        let pipeline = if s.is_audio_only {
            format!("vid=no · {}", s.current_ao)
        } else if s.is_zero_copy() {
            format!(
                "dcomp-1hwnd · {} · {} (Zero-Copy)",
                s.current_vo, s.hwdec_current
            )
        } else if !s.hwdec_current.is_empty() && s.hwdec_current.as_ref() != "no" {
            format!("dcomp-1hwnd · {} · {}", s.current_vo, s.hwdec_current)
        } else {
            format!("dcomp-1hwnd · {} · sw-decode", s.current_vo)
        };
        let media_id_line = format!("{file_name} / {pipeline}");

        let viewport_frames_line = if s.is_audio_only {
            format!("{vp_w}x{vp_h}*{scale:.2} / 0 video frames (0% video GPU)")
        } else {
            let total_frames = s.rendered_frames.max(s.dropped_frames);
            format!(
                "{vp_w}x{vp_h}*{scale:.2} / {} dropped of {total_frames}",
                s.dropped_frames
            )
        };

        let res_line = if s.is_audio_only {
            let sr = if s.audio_samplerate > 0 {
                format!("{} Hz", s.audio_samplerate)
            } else {
                "— Hz".into()
            };
            let ch = if s.audio_channels > 0 {
                format!("{}ch", s.audio_channels)
            } else {
                "2ch".into()
            };
            let fmt = if s.audio_format.is_empty() {
                "pcm"
            } else {
                &s.audio_format
            };
            format!("Audio Stream / {sr} · {ch} ({fmt} · {})", s.output_mode())
        } else {
            let phys_w = (vp_w as f32 * scale).round() as i32;
            let phys_h = (vp_h as f32 * scale).round() as i32;
            let disp_hz = if s.display_fps > 1.0 {
                s.display_fps
            } else {
                s.fps
            };
            format!(
                "{}x{}@{:.2} / {phys_w}x{phys_h}@{disp_hz:.2}",
                s.video_width, s.video_height, s.fps
            )
        };

        let vol_line = {
            let v_str = if s.is_muted {
                format!("0% (Muted from {:.0}%)", s.volume)
            } else {
                format!("{:.0}%", s.volume)
            };
            let khz = if s.audio_samplerate > 0 {
                format!("{:.1} kHz", f64::from(s.audio_samplerate) / 1000.0)
            } else {
                "— kHz".into()
            };
            format!(
                "{v_str} / {} ({khz} · A-V {:+.3}s · {:.2}x)",
                s.current_ao, s.av_sync, s.speed
            )
        };

        let codecs_line = {
            let vc = if s.is_audio_only {
                "none (vid=no)".to_string()
            } else if s.video_codec.is_empty() {
                "—".to_string()
            } else if !s.hwdec_current.is_empty() && s.hwdec_current.as_ref() != "no" {
                format!("{} ({})", s.video_codec, s.hwdec_current)
            } else {
                s.video_codec.to_string()
            };
            let ac = if s.audio_codec.is_empty() {
                "none".to_string()
            } else if s.audio_channels > 0 {
                format!("{} ({}ch)", s.audio_codec, s.audio_channels)
            } else {
                s.audio_codec.to_string()
            };
            format!("{vc} / {ac}")
        };

        let color_line = if s.is_audio_only {
            "sRGB / Audio-Only Stage".to_string()
        } else {
            let prim = if s.color_primaries.is_empty() {
                "bt.709"
            } else {
                &s.color_primaries
            };
            let trc = if s.color_gamma.is_empty() {
                "bt.709"
            } else {
                &s.color_gamma
            };
            let pix = if s.pixel_format.is_empty() {
                String::new()
            } else if s.is_hdr() {
                format!(" ({} · HDR)", s.pixel_format)
            } else {
                format!(" ({})", s.pixel_format)
            };
            format!("{prim} / {trc}{pix}")
        };

        let sync_mode = if s.display_resample {
            "display-resample"
        } else {
            "audio"
        };
        let system_line = format!(
            "CPU {:.1}% · RAM {:.1} MB · sync:{sync_mode} · pos:{:.2}/{:.2}s",
            s.cpu_percent, s.ram_mb, s.position, s.duration
        );
        let date_line = format_local_stats_date();

        let text_row = |label: &'static str, value: String| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(px(11.5))
                .line_height(px(15.5))
                .child(
                    div()
                        .w(px(LABEL_W))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xF1F5F9))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(0xE2E8F0))
                        .child(SharedString::from(value)),
                )
        };

        // Contiguous 0-gap YouTube-style two-tone area strip (`Stream Bitrate` & `Buffer Health`)
        // Zero heap allocations: reads lock-free `TelemetryRing<64>` straight onto stack `[f32; GRAPH_SAMPLES]`!
        let area_strip_row = |label: &'static str,
                              ring: &TelemetryRing<64>,
                              ceil_floor: f32,
                              base_hex: u32,
                              crest_hex: u32,
                              text: SharedString| {
            let mut raw = [0.0_f32; 64];
            let count = ring.copy_chronological(&mut raw);
            let window_start = count.saturating_sub(GRAPH_SAMPLES);
            let slice = &raw[window_start..count];
            let peak = slice.iter().copied().fold(ceil_floor, f32::max) * 1.15;
            let pad = GRAPH_SAMPLES.saturating_sub(slice.len());
            let seed_ratio = slice
                .first()
                .copied()
                .map_or(0.0, |v| (v / peak).clamp(0.0, 1.0));
            let mut ratios = [seed_ratio; GRAPH_SAMPLES];
            for (i, &v) in slice.iter().enumerate() {
                ratios[pad + i] = (v / peak).clamp(0.0, 1.0);
            }

            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(px(11.5))
                .line_height(px(15.5))
                .child(
                    div()
                        .w(px(LABEL_W))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xF1F5F9))
                        .child(label),
                )
                .child(
                    div()
                        .w(px(STRIP_W))
                        .h(px(STRIP_H))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .bg(rgb(0x090D14))
                        .flex()
                        .items_end()
                        .children(ratios.into_iter().map(|r| {
                            let total_h = if r <= 0.005 {
                                0.0
                            } else {
                                (r * STRIP_H).clamp(2.0, STRIP_H)
                            };
                            let crest_h = (total_h * 0.44).round();
                            let base_h = (total_h - crest_h).max(0.0);
                            div()
                                .w(px(4.0))
                                .h(px(total_h))
                                .flex()
                                .flex_col()
                                .when(crest_h > 0.5, |c| {
                                    c.child(div().w_full().h(px(crest_h)).bg(rgb(crest_hex)))
                                })
                                .when(base_h > 0.5, |c| {
                                    c.child(div().w_full().h(px(base_h)).bg(rgb(base_hex)))
                                })
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(0xF1F5F9))
                        .child(text),
                )
        };

        // Contiguous 0-gap dark activity pulse strip (`Network / Disk Activity`) — 100% stack-allocated!
        let activity_strip_row =
            |label: &'static str, ring: &TelemetryRing<64>, text: SharedString| {
                let mut raw = [0.0_f32; 64];
                let count = ring.copy_chronological(&mut raw);
                let window_start = count.saturating_sub(GRAPH_SAMPLES);
                let slice = &raw[window_start..count];
                let peak = slice.iter().copied().fold(64.0_f32, f32::max);
                let pad = GRAPH_SAMPLES.saturating_sub(slice.len());
                let mut heights = [0.0_f32; GRAPH_SAMPLES];
                for (i, &v) in slice.iter().enumerate() {
                    let h = if v <= 0.2 {
                        0.0
                    } else {
                        ((v / peak).clamp(0.0, 1.0).sqrt() * STRIP_H).clamp(3.0, STRIP_H)
                    };
                    heights[pad + i] = h;
                }

                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(11.5))
                    .line_height(px(15.5))
                    .child(
                        div()
                            .w(px(LABEL_W))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xF1F5F9))
                            .child(label),
                    )
                    .child(
                        div()
                            .w(px(STRIP_W))
                            .h(px(STRIP_H))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .bg(rgba(0x0000_0038))
                            .flex()
                            .items_end()
                            .children(
                                heights
                                    .into_iter()
                                    .map(|bh| div().w(px(4.0)).h(px(bh)).bg(rgb(0x5EC2B7))),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(0xF1F5F9))
                            .child(text),
                    )
            };

        let bitrate_text = if s.total_bitrate_kbps > 0.5 {
            SharedString::from(format_u64_unit_stack(
                s.total_bitrate_kbps.round() as u64,
                " Kbps",
            ))
        } else {
            SharedString::new_static("0 Kbps")
        };
        let read_text = SharedString::from(format_u64_unit_stack(
            s.read_speed_kbs.max(0.0).round() as u64,
            " KB/s",
        ));
        let buf_text = SharedString::from(format_secs_2dp_stack(s.cache_ahead_secs));

        div()
            .id("stats-overlay")
            .occlude()
            .absolute()
            .left(px(self.stats_pos.0))
            .top(px(self.stats_pos.1))
            .w(px(504.0))
            .max_w(gpui::relative(0.95))
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(6.0))
            .bg(rgba(0x0000_0000))
            .border_1()
            .border_color(rgba(0xFFFF_FF14))
            .cursor_grab()
            .flex()
            .flex_col()
            .gap(px(2.5))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.is_dragging_stats = true;
                    this.stats_drag_anchor = (
                        f32::from(ev.position.x) - this.stats_pos.0,
                        f32::from(ev.position.y) - this.stats_pos.1,
                    );
                    cx.stop_propagation();
                }),
            )
            // Row 1: Media / Engine + inline `[X]` button (no bloated title bar!)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(11.5))
                    .line_height(px(15.5))
                    .child(
                        div()
                            .w(px(LABEL_W))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xF1F5F9))
                            .child("Media / Engine"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(0xE2E8F0))
                            .child(SharedString::from(media_id_line)),
                    )
                    .child(
                        div()
                            .id("stats-report-btn")
                            .cursor_pointer()
                            .px(px(5.0))
                            .rounded(px(4.0))
                            .hover(|st| st.bg(rgba(0xFFB5_4728)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ACCENT_AMBER))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.is_dragging_stats = false;
                                this.open_diagnostics_modal(window, cx);
                            }))
                            .child(lang.tr("[反馈]", "[Report]")),
                    )
                    .child(
                        div()
                            .id("close-stats-btn")
                            .cursor_pointer()
                            .px(px(4.0))
                            .rounded(px(4.0))
                            .hover(|st| st.bg(rgba(0xFFFF_FF1E)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xE2E8F0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.is_dragging_stats = false;
                                    this.show_stats = false;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child("[X]"),
                    ),
            )
            .child(text_row("Viewport / Frames", viewport_frames_line))
            .child(text_row("Current / Optimal Res", res_line))
            .child(text_row("Volume / Audio", vol_line))
            .child(text_row("Codecs", codecs_line))
            .child(text_row("Color", color_line))
            .child(area_strip_row(
                "Stream Bitrate",
                &self.bitrate_history,
                128.0,
                0x2B6CB0,
                0x5EC2B7,
                bitrate_text,
            ))
            .child(activity_strip_row(
                "Read Activity",
                &self.read_history,
                read_text,
            ))
            .child(area_strip_row(
                "Buffer Health",
                &self.buffer_history,
                10.0,
                0xE59856,
                0xDCE68B,
                buf_text,
            ))
            .child(text_row("System / Sync", system_line))
            .child(text_row("Date", date_line))
    }
}

impl Focusable for PlayerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
