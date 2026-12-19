#[allow(clippy::wildcard_imports)]
use super::*;

impl PlayerView {
    pub(super) fn render_open_url_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let has_text = !self.url_input.is_empty();
        let display_text = if has_text {
            self.url_input.clone()
        } else {
            lang.tr(
                "粘贴或输入 http(s)://、rtsp:// 或 \\\\NAS 媒体链接…",
                "Paste or enter http(s)://, rtsp://, or \\\\NAS media URL…",
            )
            .into()
        };

        div()
            .id("open-url-backdrop")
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
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("open-url-card")
                    .w(px(440.0))
                    .max_w(gpui::relative(0.92))
                    .p(px(20.0))
                    .rounded(px(14.0))
                    .bg(rgb(SURFACE_OBSIDIAN))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .shadow(elevated_shadow())
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(lang.tr("打开网络链接", "Open Network URL")),
                            )
                            .child(
                                div()
                                    .id("close-url-modal-btn")
                                    .cursor_pointer()
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(6.0))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.active_popover = ActivePopover::None;
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(icon(icons::CLOSE, 12.0, rgb(TEXT_MUTED))),
                            ),
                    )
                    // Input Box
                    .child(
                        div()
                            .h(px(40.0))
                            .px(px(12.0))
                            .rounded(px(9.0))
                            .bg(rgb(SURFACE_SLATE))
                            .border_1()
                            .border_color(rgb(ACCENT_AMBER))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.5))
                                            .text_color(if has_text {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .child(SharedString::from(display_text)),
                                    )
                                    .when(has_text, |row| {
                                        row.child(
                                            div()
                                                .ml(px(1.5))
                                                .w(px(1.5))
                                                .h(px(16.0))
                                                .bg(rgb(ACCENT_AMBER)),
                                        )
                                    }),
                            )
                            .when(has_text, |box_el| {
                                box_el.child(
                                    div()
                                        .id("clear-url-input-btn")
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .hover(|s| s.bg(rgba(0xFFFF_FF16)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.url_input.clear();
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(lang.tr("清空", "Clear")),
                                )
                            }),
                    )
                    // NAS / WebDAV / Jellyfin Server Browser (P1-1)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("browse-remote-btn")
                                    .cursor_pointer()
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFB5_471E))
                                    .border_1()
                                    .border_color(rgba(0xFFB5_4748))
                                    .hover(|s| s.bg(rgba(0xFFB5_4734)))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_size(px(12.0))
                                    .text_color(rgb(ACCENT_AMBER))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let u = this.url_input.clone();
                                            this.trigger_remote_server_browse(&u, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(icon(icons::CHAPTERS, 12.0, rgb(ACCENT_AMBER)))
                                    .child(if self.remote_browse_loading {
                                        lang.tr("正在连接服务器…", "Browsing server…")
                                    } else {
                                        lang.tr(
                                            "浏览 NAS / WebDAV / Jellyfin",
                                            "Browse NAS / WebDAV / Jellyfin",
                                        )
                                    }),
                            )
                            .when_some(self.remote_browse_error.clone(), |row, err| {
                                row.child(
                                    div()
                                        .truncate()
                                        .max_w(px(260.0))
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xF87171))
                                        .child(SharedString::from(err)),
                                )
                            }),
                    )
                    .when(!self.remote_browse_items.is_empty(), |card| {
                        card.child(
                            div()
                                .id("remote-browse-list")
                                .max_h(px(190.0))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .children(
                                    self.remote_browse_items.iter().take(40).enumerate().map(
                                        |(i, item)| {
                                            let is_dir = item.is_dir;
                                            let label = item.name.clone();
                                            let target = if is_dir {
                                                item.next_cursor.clone()
                                            } else {
                                                item.play_url.clone()
                                            };
                                            div()
                                                .id(("remote-item", i))
                                                .cursor_pointer()
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .rounded(px(6.0))
                                                .bg(rgb(SURFACE_SLATE))
                                                .hover(|s| s.bg(rgba(0xFFFF_FF18)))
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if is_dir {
                                                            this.url_input.clone_from(&target);
                                                            this.trigger_remote_server_browse(
                                                                &target, cx,
                                                            );
                                                        } else {
                                                            this.active_popover =
                                                                ActivePopover::None;
                                                            this.open_media_path(
                                                                &target, true, true, cx,
                                                            );
                                                        }
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .child(icon(
                                                    if is_dir {
                                                        icons::CHAPTERS
                                                    } else {
                                                        icons::FILM
                                                    },
                                                    13.0,
                                                    rgb(if is_dir {
                                                        ACCENT_AMBER
                                                    } else {
                                                        TEXT_MUTED
                                                    }),
                                                ))
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(12.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(SharedString::from(label)),
                                                )
                                        },
                                    ),
                                ),
                        )
                    })
                    // Actions: Paste Clipboard | Cancel + Play
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("paste-url-btn")
                                    .cursor_pointer()
                                    .h(px(34.0))
                                    .px(px(13.0))
                                    .rounded(px(8.0))
                                    .bg(rgba(0xFFFF_FF12))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF20)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(13.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(clip) = read_clipboard_trimmed(cx) {
                                                this.url_input = clip;
                                            } else {
                                                let msg = this
                                                    .config
                                                    .lang()
                                                    .tr("剪贴板为空", "Clipboard is empty");
                                                this.show_osd(icons::CLOSE, msg, cx);
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        lang.tr("粘贴剪贴板 (Ctrl+V)", "Paste Clipboard (Ctrl+V)"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("cancel-url-btn")
                                            .cursor_pointer()
                                            .h(px(34.0))
                                            .px(px(14.0))
                                            .rounded(px(8.0))
                                            .bg(rgba(0xFFFF_FF10))
                                            .hover(|s| s.bg(rgba(0xFFFF_FF1E)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(13.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.active_popover = ActivePopover::None;
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(lang.tr("取消", "Cancel")),
                                    )
                                    .child(
                                        div()
                                            .id("play-url-btn")
                                            .cursor_pointer()
                                            .h(px(34.0))
                                            .px(px(18.0))
                                            .rounded(px(8.0))
                                            .bg(rgb(ACCENT_AMBER))
                                            .hover(|s| s.opacity(0.9))
                                            .flex()
                                            .items_center()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(ACCENT_INK))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.submit_url_dialog(cx);
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(lang.tr("播放", "Play")),
                                    ),
                            ),
                    ),
            )
    }

    // =========================================================================
    // Stage 3: Pure-Rust DirectWrite Crisp Vector Subtitle Overlay (`0` extra GPU passes!)
    // =========================================================================
    pub(super) fn render_native_subtitle_overlay(
        &self,
        window: &Window,
        show_video_chrome: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use crate::rust_subtitle::SubtitleAlign;

        let vp = window.viewport_size();
        let win_h = f32::from(vp.height).max(240.0);
        let win_w = f32::from(vp.width).max(320.0);
        let sub_layout = self.effective_sub_layout();
        let base_font_px = (win_h * 0.033 * sub_layout.scale.clamp(0.45, 2.0)).clamp(12.0, 54.0);
        let base_bottom_margin = if show_video_chrome {
            if self.is_pip { 98.0 } else { 108.0 }
        } else if self.is_pip {
            10.0
        } else {
            (sub_layout.margin_y as f32).clamp(6.0, 48.0)
        };
        let sub_pos_offset = ((100 - sub_layout.pos.clamp(50, 135)) as f32) * (win_h * 0.008);
        let min_margin =
            if show_video_chrome && !self.is_dragging_subtitle && !self.sub_direct_adjust_open {
                base_bottom_margin
            } else {
                6.0
            };
        let bottom_margin = (base_bottom_margin + sub_pos_offset).clamp(min_margin, win_h * 0.75);
        let top_margin = if show_video_chrome { 54.0 } else { 24.0 };
        let max_line_w = (win_w * 0.88).max(240.0);

        let top_cues = &self.sub_layout_cache.top;
        let mid_cues = &self.sub_layout_cache.mid;
        let bot_cues = &self.sub_layout_cache.bot;

        let user_sub_rgb = crate::storage::parse_sub_color_rgb(&self.config.sub_color);
        let user_overrode_color = !self
            .config
            .sub_color
            .eq_ignore_ascii_case(crate::storage::DEFAULT_SUB_COLOR);
        let render_cue_transparent = |cue: &CachedSubtitleCue, fpx: f32, max_w: f32| {
            let text_col = if user_overrode_color {
                rgb(user_sub_rgb)
            } else {
                cue.color_rgb.map_or(rgb(user_sub_rgb), rgb)
            };
            let align_row = match cue.align {
                SubtitleAlign::TopLeft | SubtitleAlign::MidLeft | SubtitleAlign::BottomLeft => {
                    div().w_full().flex().justify_start()
                }
                SubtitleAlign::TopRight | SubtitleAlign::MidRight | SubtitleAlign::BottomRight => {
                    div().w_full().flex().justify_end()
                }
                SubtitleAlign::TopCenter
                | SubtitleAlign::MidCenter
                | SubtitleAlign::BottomCenter => div().w_full().flex().justify_center(),
            };
            let align_mode = match cue.align {
                SubtitleAlign::TopLeft | SubtitleAlign::MidLeft | SubtitleAlign::BottomLeft => 0_u8,
                SubtitleAlign::TopRight | SubtitleAlign::MidRight | SubtitleAlign::BottomRight => {
                    2_u8
                }
                SubtitleAlign::TopCenter
                | SubtitleAlign::MidCenter
                | SubtitleAlign::BottomCenter => 1_u8,
            };
            let weight = if cue.bold {
                FontWeight::BOLD
            } else {
                FontWeight::SEMIBOLD
            };
            let italic = cue.italic;
            let make_text_layer = |line_text: SharedString, col: gpui::Rgba| {
                let mut el = div()
                    .text_size(px(fpx))
                    .line_height(px(fpx * 1.28))
                    .font_weight(weight)
                    .text_color(col);
                el = match align_mode {
                    0 => el.text_left(),
                    2 => el.text_right(),
                    _ => el.text_center(),
                };
                if italic {
                    el = el.italic();
                }
                el.child(line_text)
            };

            // 100% transparent background (no dark box) with crisp 4-direction cinema halo + drop shadow.
            // Zero per-frame String/Vec allocations: borrows pre-split `SharedString` lines from cache!
            let mut stack = div()
                .max_w(px(max_w))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0));
            for shared in &cue.lines {
                let outline_col = rgba(0x0000_00B8);
                let shadow_col = rgba(0x0000_00E6);
                let line_box = div()
                    .relative()
                    .max_w(px(max_w))
                    .child(
                        make_text_layer(shared.clone(), shadow_col)
                            .absolute()
                            .top(px(1.8))
                            .left(px(1.2))
                            .w_full(),
                    )
                    .child(
                        make_text_layer(shared.clone(), outline_col)
                            .absolute()
                            .top(px(-1.0))
                            .left(px(-1.0))
                            .w_full(),
                    )
                    .child(
                        make_text_layer(shared.clone(), outline_col)
                            .absolute()
                            .top(px(-1.0))
                            .left(px(1.0))
                            .w_full(),
                    )
                    .child(
                        make_text_layer(shared.clone(), outline_col)
                            .absolute()
                            .top(px(1.0))
                            .left(px(-1.0))
                            .w_full(),
                    )
                    .child(
                        make_text_layer(shared.clone(), text_col)
                            .relative()
                            .w_full(),
                    );
                stack = stack.child(line_box);
            }
            align_row.child(stack)
        };

        div()
            .absolute()
            .inset_0()
            .when(!top_cues.is_empty(), |root| {
                let mut col = div()
                    .absolute()
                    .top(px(top_margin))
                    .left(px(28.0))
                    .right(px(28.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0));
                for c in top_cues {
                    col = col.child(render_cue_transparent(
                        c,
                        (base_font_px * 0.88).max(14.0),
                        max_line_w,
                    ));
                }
                root.child(col)
            })
            .when(!mid_cues.is_empty(), |root| {
                let mut col = div()
                    .absolute()
                    .inset_0()
                    .px(px(28.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0));
                for c in mid_cues {
                    col = col.child(render_cue_transparent(c, base_font_px, max_line_w));
                }
                root.child(col)
            })
            .when(!bot_cues.is_empty(), |root| {
                let mut col = div()
                    .id("native-sub-drag-zone")
                    .cursor_ns_resize()
                    .absolute()
                    .bottom(px(bottom_margin))
                    .left(px(28.0))
                    .right(px(28.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            this.begin_subtitle_drag(f32::from(ev.position.y), cx);
                            cx.stop_propagation();
                        }),
                    );
                for c in bot_cues {
                    col = col.child(render_cue_transparent(c, base_font_px, max_line_w));
                }
                root.child(col)
            })
            // Native Pure-Rust Blu-ray HDMV PGS Bitmap Subtitle Layer (zero-swizzle BGRA8 RenderImage)
            .when(!self.sub_layout_cache.bitmaps.is_empty(), |mut root| {
                let user_sub_scale = sub_layout.scale.clamp(0.45, 1.50);
                for bmp in &self.sub_layout_cache.bitmaps {
                    let vw = f32::from(bmp.video_w.max(1));
                    let vh = f32::from(bmp.video_h.max(1));
                    let base_scale = (win_w / vw).min(win_h / vh);
                    let orig_bw = f32::from(bmp.width) * base_scale;
                    let orig_bh = f32::from(bmp.height) * base_scale;
                    let bw = orig_bw * user_sub_scale;
                    let bh = orig_bh * user_sub_scale;
                    let anchor_cx = (win_w - vw * base_scale) * 0.5
                        + f32::from(bmp.x) * base_scale
                        + orig_bw * 0.5;
                    let left = (anchor_cx - bw * 0.5).clamp(4.0, (win_w - bw - 4.0).max(4.0));
                    let raw_top = (win_h - vh * base_scale) * 0.5
                        + f32::from(bmp.y) * base_scale
                        + (orig_bh - bh) * 0.5
                        - sub_pos_offset;
                    let top = raw_top.clamp(8.0, (win_h - bh - min_margin).max(8.0));
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(left))
                            .top(px(top))
                            .w(px(bw))
                            .h(px(bh))
                            .child(img(ImageSource::Render(bmp.image.clone())).size_full()),
                    );
                }
                root
            })
    }

    /// Floating on-video subtitle direct-adjust pill: grab `↕` to drag subtitle vertical position
    /// directly on the video canvas, or click any color swatch to recolor subtitles live.
    pub(super) fn render_direct_subtitle_adjust_bar(
        &self,
        window: &Window,
        show_video_chrome: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.config.lang();
        let vp = window.viewport_size();
        let win_h = f32::from(vp.height).max(240.0);
        let sub_layout = self.effective_sub_layout();
        let base_bottom = if show_video_chrome { 114.0 } else { 32.0 };
        let offset = ((100 - sub_layout.pos.clamp(50, 135)) as f32) * (win_h * 0.008);
        let pill_bottom = (base_bottom + offset).clamp(24.0, (win_h - 110.0).max(40.0));
        let cur_hex = self.config.sub_color.clone();
        let cur_pos = self.config.sub_pos.clamp(50, 135);

        div()
            .absolute()
            .bottom(px(pill_bottom))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("direct-sub-adjust-pill")
                    .occlude()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(999.0))
                    .bg(rgba(0x0E13_1EE6))
                    .border_1()
                    .border_color(rgba(0xFFB5_4766))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("direct-sub-drag-handle")
                            .cursor_ns_resize()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(999.0))
                            .bg(rgba(0xFFB5_4722))
                            .hover(|s| s.bg(rgba(0xFFB5_4738)))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(ACCENT_AMBER))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    this.begin_subtitle_drag(f32::from(ev.position.y), cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(format!(
                                "↕ {} {}%",
                                lang.tr("上下拖动字幕", "Drag Subtitle"),
                                cur_pos
                            )),
                    )
                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xFFFF_FF24)))
                    .children(
                        crate::storage::SUBTITLE_COLOR_PRESETS
                            .iter()
                            .enumerate()
                            .map(|(idx, (hex, _, _, col_rgb))| {
                                let h = (*hex).to_string();
                                let active = cur_hex.eq_ignore_ascii_case(hex);
                                div()
                                    .id(("direct-sub-color", idx))
                                    .cursor_pointer()
                                    .w(px(18.0))
                                    .h(px(18.0))
                                    .rounded(px(999.0))
                                    .bg(rgb(*col_rgb))
                                    .border_2()
                                    .border_color(if active {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgba(0x0000_0088)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.apply_subtitle_color(&h, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                            }),
                    )
                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xFFFF_FF24)))
                    .child(
                        div()
                            .id("direct-sub-adjust-done")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(999.0))
                            .bg(rgba(0xFFFF_FF14))
                            .hover(|s| s.bg(rgba(0xFFFF_FF28)))
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.sub_direct_adjust_open = false;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(lang.tr("完成", "Done")),
                    ),
            )
    }

    // =========================================================================
    // Anchored Parallel Tracks & Speed Popover (Side-by-Side Subtitles | Audio + Speed)
    // =========================================================================
    pub(super) fn render_tracks_popover(
        &self,
        dock_w: f32,
        win_h: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.config.lang();
        let audio: Vec<MediaTrack> = self
            .tracks
            .iter()
            .filter(|t| t.kind == "audio")
            .cloned()
            .collect();
        let subs: Vec<MediaTrack> = self
            .tracks
            .iter()
            .filter(|t| t.kind == "sub")
            .cloned()
            .collect();
        // Only show the parallel Audio Track column when the video actually has audio options!
        let show_audio_col = !audio.is_empty();
        let popover_w = if show_audio_col {
            dock_w.clamp(352.0, 504.0)
        } else {
            dock_w.min(284.0)
        };
        let col_scroll_h = (win_h - 210.0).clamp(132.0, 248.0);
        let no_sub_selected = !subs.iter().any(|t| t.selected);
        let cur_speed = self.snapshot.speed;
        let speeds = [0.75_f64, 1.0, 1.25, 1.5, 2.0];
        let win_handle = self.win_handle;

        div()
            .id("tracks-popover")
            .occlude()
            .absolute()
            .bottom(px(92.0))
            .right(px(0.0))
            .w(px(popover_w))
            .p(px(10.0))
            .rounded(px(12.0))
            .bg(rgba(GLASS_OBSIDIAN))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .shadow(elevated_shadow())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // Top Row: Parallel Two-Column Layout (`字幕` Left | `音轨` Right when `show_audio_col` is true!)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    // Left Column: Subtitles + `+ 加载…` + Independent Scroll List
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .pt(px(2.0))
                                    .pb(px(3.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .child(icon(icons::SUBTITLES, 12.0, rgb(TEXT_MUTED)))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(lang.tr("字幕", "Subtitles")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("load-ext-sub-btn")
                                            .cursor_pointer()
                                            .h(px(22.0))
                                            .px(px(7.0))
                                            .rounded(px(5.0))
                                            .bg(rgba(0xFFFF_FF0E))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF20)))
                                            .flex()
                                            .items_center()
                                            .gap(px(3.5))
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |_, _, _, cx| {
                                                    Self::open_external_track_dialog(
                                                        win_handle, lang, false, cx,
                                                    );
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(icon(icons::PLUS, 10.0, rgb(ACCENT_AMBER)))
                                            .child(lang.tr("加载…", "Load…")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("tracks-sub-scroll")
                                    .max_h(px(col_scroll_h))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .id("sub-off-item")
                                            .cursor_pointer()
                                            .h(px(31.0))
                                            .px(px(9.0))
                                            .flex_shrink_0()
                                            .rounded(px(7.0))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .text_size(px(12.5))
                                            .text_color(if no_sub_selected {
                                                rgb(ACCENT_AMBER)
                                            } else {
                                                rgb(TEXT_SECONDARY)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(eng) = this.engine() {
                                                        eng.select_sub_track(0);
                                                        this.tracks = eng.query_tracks();
                                                        let (cg, tg) = eng.subtitle_state_gens();
                                                        this.last_sub_cue_gen = cg;
                                                        this.last_sub_tracks_gen = tg;
                                                        this.set_active_sub_cues(
                                                            eng.active_subtitle_cues(),
                                                        );
                                                    }
                                                    this.active_popover = ActivePopover::None;
                                                    let msg = this
                                                        .config
                                                        .lang()
                                                        .tr("关闭字幕", "Subtitles: Off");
                                                    this.show_osd(icons::SUBTITLES, msg, cx);
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(lang.tr("关闭", "Off"))
                                            .when(no_sub_selected, |r| {
                                                r.child(icon(icons::CHECK, 12.5, rgb(ACCENT_AMBER)))
                                            }),
                                    )
                                    .children(subs.into_iter().enumerate().map(|(i, t)| {
                                        let id = t.id;
                                        let sel = t.selected;
                                        div()
                                            .id(("sub-track", i))
                                            .cursor_pointer()
                                            .h(px(31.0))
                                            .px(px(9.0))
                                            .flex_shrink_0()
                                            .rounded(px(7.0))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .text_size(px(12.5))
                                            .text_color(if sel {
                                                rgb(ACCENT_AMBER)
                                            } else {
                                                rgb(TEXT_PRIMARY)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    if let Some(eng) = this.engine() {
                                                        eng.select_sub_track(id);
                                                        this.tracks = eng.query_tracks();
                                                        let (cg, tg) = eng.subtitle_state_gens();
                                                        this.last_sub_cue_gen = cg;
                                                        this.last_sub_tracks_gen = tg;
                                                        this.set_active_sub_cues(
                                                            eng.active_subtitle_cues(),
                                                        );
                                                    }
                                                    this.active_popover = ActivePopover::None;
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(SharedString::from(t.label)),
                                            )
                                            .when(!sel, |r| {
                                                let is_sec = self.secondary_sub_id == id;
                                                r.child(
                                                    div()
                                                        .id(("sub-sec-btn", id as usize))
                                                        .cursor_pointer()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(if is_sec {
                                                            rgba(0xFFB5_4733)
                                                        } else {
                                                            rgba(0xFFFF_FF0C)
                                                        })
                                                        .hover(|st| st.bg(rgba(0xFFB5_4744)))
                                                        .text_size(px(10.0))
                                                        .text_color(if is_sec {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                let next_sec = if this.secondary_sub_id == id {
                                                                    0
                                                                } else {
                                                                    id
                                                                };
                                                                this.secondary_sub_id = next_sec;
                                                                if let Some(eng) = this.engine() {
                                                                    eng.set_secondary_subtitle_track(next_sec);
                                                                }
                                                                this.show_osd(
                                                                    icons::SUBTITLES,
                                                                    if next_sec > 0 {
                                                                        this.config.lang().tr(
                                                                            "双语副字幕已开启",
                                                                            "Secondary Subtitle ON",
                                                                        )
                                                                    } else {
                                                                        this.config.lang().tr(
                                                                            "双语副字幕已关闭",
                                                                            "Secondary Subtitle OFF",
                                                                        )
                                                                    },
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(lang.tr("副", "2nd")),
                                                )
                                            })
                                            .when(sel, |r| {
                                                r.child(icon(icons::CHECK, 12.5, rgb(ACCENT_AMBER)))
                                            })
                                    })),
                            ),
                    )
                    // Right Column: Parallel Audio Track Selector (ONLY rendered when `show_audio_col` is true!)
                    .when(show_audio_col, |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(px(8.0))
                                .border_l_1()
                                .border_color(rgba(0xFFFF_FF14))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .pt(px(2.0))
                                        .pb(px(3.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .child(icon(
                                                    icons::AUDIO_LINES,
                                                    12.0,
                                                    rgb(TEXT_MUTED),
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(lang.tr("音轨", "Audio Track")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("load-ext-aud-btn")
                                                .cursor_pointer()
                                                .h(px(22.0))
                                                .px(px(7.0))
                                                .rounded(px(5.0))
                                                .bg(rgba(0xFFFF_FF0E))
                                                .hover(|st| st.bg(rgba(0xFFFF_FF20)))
                                                .flex()
                                                .items_center()
                                                .gap(px(3.5))
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |_, _, _, cx| {
                                                        Self::open_external_track_dialog(
                                                            win_handle, lang, true, cx,
                                                        );
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .child(icon(icons::PLUS, 10.0, rgb(ACCENT_AMBER)))
                                                .child(lang.tr("加载…", "Load…")),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("tracks-aud-scroll")
                                        .max_h(px(col_scroll_h))
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .children(audio.into_iter().enumerate().map(|(i, t)| {
                                            let id = t.id;
                                            let sel = t.selected;
                                            let label_for_osd = t.label.clone();
                                            div()
                                                .id(("aud-track", i))
                                                .cursor_pointer()
                                                .h(px(31.0))
                                                .px(px(9.0))
                                                .flex_shrink_0()
                                                .rounded(px(7.0))
                                                .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
                                                .text_size(px(12.5))
                                                .text_color(if sel {
                                                    rgb(ACCENT_AMBER)
                                                } else {
                                                    rgb(TEXT_PRIMARY)
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if let Some(eng) = this.engine() {
                                                            eng.select_audio_track(id);
                                                            this.tracks = eng.query_tracks();
                                                        }
                                                        this.active_popover = ActivePopover::None;
                                                        let msg = format!(
                                                            "{}: {label_for_osd}",
                                                            this.config.lang().tr("请求切换音轨", "Switching audio")
                                                        );
                                                        this.show_osd(icons::AUDIO_LINES, msg, cx);
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(SharedString::from(t.label)),
                                                )
                                                .when(sel, |r| {
                                                    r.child(icon(
                                                        icons::CHECK,
                                                        12.5,
                                                        rgb(ACCENT_AMBER),
                                                    ))
                                                })
                                        })),
                                ),
                        )
                    }),
            )
            // Auto Letterbox-Fit Row (auto-scales 2 lines into bottom black bar, or manual override)
            .child(
                div()
                    .my(px(7.0))
                    .mx(px(6.0))
                    .h(px(1.0))
                    .bg(rgba(0xFFFF_FF14)),
            )
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(5.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(lang.tr("黑边自动适配", "Auto-Fit Black Bar")),
                    )
                    .child({
                        let auto_on = self.config.sub_auto_fit;
                        div()
                            .id("sub-auto-fit-toggle")
                            .cursor_pointer()
                            .h(px(24.0))
                            .px(px(10.0))
                            .rounded(px(6.0))
                            .bg(if auto_on {
                                rgba(0xFFB5_4722)
                            } else {
                                rgba(0xFFFF_FF0C)
                            })
                            .border_1()
                            .border_color(if auto_on {
                                rgba(0xFFB5_4780)
                            } else {
                                rgba(0x0000_0000)
                            })
                            .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .font_weight(if auto_on {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if auto_on {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    let next = !this.config.sub_auto_fit;
                                    this.config.sub_auto_fit = next;
                                    this.apply_auto_subtitle_fit();
                                    save_config(&this.config);
                                    let msg = if next {
                                        this.config
                                            .lang()
                                            .tr("字幕：自动适配黑边", "Subtitles: Auto-Fit Black Bar")
                                    } else {
                                        this.config
                                            .lang()
                                            .tr("字幕：手动调节模式", "Subtitles: Manual Mode")
                                    };
                                    this.show_osd(icons::SUBTITLES, msg, cx);
                                    cx.notify();
                                    cx.stop_propagation();
                                }),
                            )
                            .child(if auto_on {
                                lang.tr("自动（已开启）", "Auto (On)")
                            } else {
                                lang.tr("手动（点此自动）", "Manual")
                            })
                    }),
            )
            // Subtitle Size Preset + Fine-Tune Row (Small / Medium / Large + -/+, switches to Manual)
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(lang.tr("字幕大小", "Subtitle Size")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id("sub-size-minus")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(7.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let next = (this.config.sub_scale - 0.05).clamp(0.45, 2.0);
                                            this.config.sub_auto_fit = false;
                                            this.config.sub_scale = next;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_scale(next);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: {:.0}%",
                                                    this.config.lang().tr("字幕大小", "Subtitle"),
                                                    next * 100.0
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("-"),
                            )
                            .children(
                                [
                                    (0_usize, 0.66_f32, lang.tr("小", "S")),
                                    (1_usize, 0.86_f32, lang.tr("中", "M")),
                                    (2_usize, 1.15_f32, lang.tr("大", "L")),
                                ]
                                .into_iter()
                                .map(|(idx, preset_scale, label)| {
                                    let cur_s = self.config.sub_scale;
                                    let active = !self.config.sub_auto_fit
                                        && match idx {
                                            0 => cur_s < 0.76,
                                            1 => (0.76..=1.00).contains(&cur_s),
                                            _ => cur_s > 1.00,
                                        };
                                    div()
                                        .id(("sub-size-preset", idx))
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
                                        .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.5))
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            rgb(ACCENT_AMBER)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.config.sub_auto_fit = false;
                                                this.config.sub_scale = preset_scale;
                                                save_config(&this.config);
                                                if let Some(eng) = this.engine() {
                                                    eng.set_sub_scale(preset_scale);
                                                }
                                                let msg = format!(
                                                    "{}: {label}",
                                                    this.config.lang().tr("字幕大小", "Subtitle")
                                                );
                                                this.show_osd(icons::SUBTITLES, msg, cx);
                                                cx.notify();
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(label)
                                }),
                            )
                            .child(
                                div()
                                    .id("sub-size-plus")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(7.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let next = (this.config.sub_scale + 0.05).clamp(0.45, 2.0);
                                            this.config.sub_auto_fit = false;
                                            this.config.sub_scale = next;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_scale(next);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: {:.0}%",
                                                    this.config.lang().tr("字幕大小", "Subtitle"),
                                                    next * 100.0
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("+"),
                            ),
                    ),
            )
            // Subtitle Vertical Position Row: Up / Reset (%) / Down / Black-Bar Preset (108%)
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(4.0))
                    .pb(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(lang.tr("字幕位置", "Subtitle Pos")),
                    )
                    .child({
                        let cur_pos = self.config.sub_pos.clamp(50, 135);
                        let is_bar = cur_pos >= 106;
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id("sub-pos-up")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.5))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let next = (this.config.sub_pos - 2).clamp(50, 135);
                                            this.config.sub_auto_fit = false;
                                            this.config.sub_pos = next;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_pos(next);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: {next}%",
                                                    this.config
                                                        .lang()
                                                        .tr("字幕位置", "Sub Position")
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("↑"),
                            )
                            .child(
                                div()
                                    .id("sub-pos-reset")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(if cur_pos == 100 {
                                        rgba(0xFFFF_FF1F)
                                    } else {
                                        rgba(0xFFFF_FF0C)
                                    })
                                    .border_1()
                                    .border_color(if cur_pos == 100 {
                                        rgba(0xFFB5_4766)
                                    } else {
                                        rgba(0x0000_0000)
                                    })
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .text_color(if cur_pos == 100 {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.config.sub_pos = 100;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_pos(100);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: 100%",
                                                    this.config
                                                        .lang()
                                                        .tr("字幕位置", "Sub Position")
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(format!("{cur_pos}%")),
                            )
                            .child(
                                div()
                                    .id("sub-pos-down")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.5))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let next = (this.config.sub_pos + 2).clamp(50, 135);
                                            this.config.sub_auto_fit = false;
                                            this.config.sub_pos = next;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_pos(next);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: {next}%",
                                                    this.config
                                                        .lang()
                                                        .tr("字幕位置", "Sub Position")
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("↓"),
                            )
                            .child(
                                div()
                                    .id("sub-pos-blackbar")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(if is_bar {
                                        rgba(0xFFFF_FF1F)
                                    } else {
                                        rgba(0xFFFF_FF0C)
                                    })
                                    .border_1()
                                    .border_color(if is_bar {
                                        rgba(0xFFB5_4766)
                                    } else {
                                        rgba(0x0000_0000)
                                    })
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .font_weight(if is_bar {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_bar {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let target = if this
                                                .engine()
                                                .is_some_and(|e| e.active_subtitle_is_bitmap())
                                            {
                                                113
                                            } else {
                                                100
                                            };
                                            this.config.sub_auto_fit = false;
                                            this.config.sub_pos = target;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_pos(target);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{} ({target}%)",
                                                    this.config.lang().tr(
                                                        "字幕位置: 底部黑边",
                                                        "Sub Position: Black Bar",
                                                    )
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(lang.tr("黑边", "Bar")),
                            )
                    }),
            )
            // Subtitle Delay Row: -0.1s / Reset / +0.1s (synced with Z/X shortcuts!)
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(2.0))
                    .pb(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(lang.tr("字幕延迟", "Sub Delay")),
                    )
                    .child({
                        let delay_s = self
                            .engine()
                            .map_or(0.0, |e| (e.sub_delay_ms() as f64) / 1000.0);
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id("sub-delay-minus")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine()
                                                && let Some(secs) = eng.adjust_sub_delay_ms(-100)
                                            {
                                                this.show_osd(
                                                    icons::SUBTITLES,
                                                    format!(
                                                        "{}: {secs:+.1}s",
                                                        this.config.lang().tr("字幕延迟", "Sub Delay")
                                                    ),
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("-0.1s"),
                            )
                            .child(
                                div()
                                    .id("sub-delay-reset")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(if delay_s.abs() > 0.01 {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine() {
                                                let _ = eng.reset_sub_delay();
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: 0.0s",
                                                    this.config.lang().tr("字幕延迟", "Sub Delay")
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(format!("{delay_s:+.1}s")),
                            )
                            .child(
                                div()
                                    .id("sub-delay-plus")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine()
                                                && let Some(secs) = eng.adjust_sub_delay_ms(100)
                                            {
                                                this.show_osd(
                                                    icons::SUBTITLES,
                                                    format!(
                                                        "{}: {secs:+.1}s",
                                                        this.config.lang().tr("字幕延迟", "Sub Delay")
                                                    ),
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("+0.1s"),
                            )
                    }),
            )
            // Subtitle Color Picker + Direct On-Video Drag & Recolor Bar
            .child(
                div()
                    .px(px(6.0))
                    .pt(px(6.0))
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
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(lang.tr("字幕颜色", "Subtitle Color")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .children(
                                        crate::storage::SUBTITLE_COLOR_PRESETS
                                            .iter()
                                            .enumerate()
                                            .map(|(idx, (hex, _, _, col_rgb))| {
                                                let h = (*hex).to_string();
                                                let active = self
                                                    .config
                                                    .sub_color
                                                    .eq_ignore_ascii_case(hex);
                                                div()
                                                    .id(("popover-sub-color", idx))
                                                    .cursor_pointer()
                                                    .w(px(18.0))
                                                    .h(px(18.0))
                                                    .rounded(px(999.0))
                                                    .bg(rgb(*col_rgb))
                                                    .border_2()
                                                    .border_color(if active {
                                                        rgb(ACCENT_AMBER)
                                                    } else {
                                                        rgba(0xFFFF_FF30)
                                                    })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.apply_subtitle_color(&h, cx);
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("direct-sub-adjust-open-btn")
                            .cursor_pointer()
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .bg(rgba(0xFFB5_4718))
                            .hover(|s| s.bg(rgba(0xFFB5_472E)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .text_size(px(11.5))
                            .text_color(rgb(ACCENT_AMBER))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.sub_direct_adjust_open = !this.sub_direct_adjust_open;
                                    this.active_popover = ActivePopover::None;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(icon(icons::SUBTITLES, 12.0, rgb(ACCENT_AMBER)))
                            .child(lang.tr(
                                "在画面上直接拖动位置 / 换色 (或 Alt+拖动)",
                                "Drag Position & Color on Video (or Alt+Drag)",
                            )),
                    ),
            )
            // Bottom Footer: Playback Speed Quick Pills
            .child(
                div()
                    .my(px(7.0))
                    .mx(px(6.0))
                    .h(px(1.0))
                    .bg(rgba(0xFFFF_FF14)),
            )
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(4.0))
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(lang.tr("倍速", "Playback Speed")),
            )
            .child(div().px(px(4.0)).pb(px(2.0)).flex().gap(px(4.0)).children(
                speeds.into_iter().enumerate().map(|(i, sp)| {
                    let active = (cur_speed - sp).abs() < 0.05;
                    let clean_lbl = match i {
                        0 => "0.75×",
                        1 => "1.0×",
                        2 => "1.25×",
                        3 => "1.5×",
                        _ => "2.0×",
                    };
                    div()
                        .id(("sp-pill", i))
                        .flex_1()
                        .cursor_pointer()
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .bg(rgba(if active { 0xFFFF_FF1F } else { 0x0000_0000 }))
                        .hover(|s| s.bg(rgba(0xFFFF_FF16)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(if active {
                            rgb(ACCENT_AMBER)
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.hold_boost_prev_speed = None;
                                if let Some(eng) = this.engine() {
                                    eng.set_speed(sp);
                                }
                                this.snapshot.speed = sp;
                                this.active_popover = ActivePopover::None;
                                let msg = format!(
                                    "{} {clean_lbl}",
                                    this.config.lang().tr("倍速", "Speed")
                                );
                                this.show_osd(icons::GAUGE, msg, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .child(clean_lbl)
                }),
            ))
    }

    // =========================================================================
    // Right Chapters & Playlist Sidebar (280px Obsidian Glass, True Scroll)
    // =========================================================================
    pub(super) fn render_right_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let tab = self.drawer_tab;
        let cur_ch = self.snapshot.current_chapter;

        div()
            .id("right-drawer")
            .occlude()
            .absolute()
            .top(px(44.0))
            .bottom(px(122.0))
            .right(px(12.0))
            .w(px(280.0))
            .p(px(10.0))
            .rounded(px(12.0))
            .bg(rgba(GLASS_OBSIDIAN))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .shadow(elevated_shadow())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .p(px(2.0))
                    .rounded(px(8.0))
                    .bg(rgba(0x0000_0040))
                    .flex()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id("tab-chapters")
                            .flex_1()
                            .cursor_pointer()
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .bg(rgba(if tab == DrawerTab::Chapters {
                                0xFFFF_FF1F
                            } else {
                                0x0000_0000
                            }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.0))
                            .text_color(if tab == DrawerTab::Chapters {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_tab = DrawerTab::Chapters;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(lang.tr("章节", "Chapters")),
                    )
                    .child(
                        div()
                            .id("tab-queue")
                            .flex_1()
                            .cursor_pointer()
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .bg(rgba(if tab == DrawerTab::Queue {
                                0xFFFF_FF1F
                            } else {
                                0x0000_0000
                            }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.0))
                            .text_color(if tab == DrawerTab::Queue {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_tab = DrawerTab::Queue;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(lang.tr("播放列表", "Playlist")),
                    ),
            )
            .child(
                div()
                    .id("drawer-scroll-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .when(tab == DrawerTab::Chapters, |el| {
                        let chs = self.chapters.clone();
                        el.when(chs.is_empty(), |inner| {
                            inner.child(
                                div()
                                    .py(px(28.0))
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(
                                        lang.tr(
                                            "当前影片无章节信息",
                                            "No chapters in current media",
                                        ),
                                    ),
                            )
                        })
                        .children(chs.into_iter().map(|ch| {
                            let target_t = ch.time_secs;
                            let active = cur_ch >= 0 && cur_ch as usize == ch.index;
                            div()
                                .id(("drawer-ch", ch.index))
                                .cursor_pointer()
                                .h(px(40.0))
                                .px(px(10.0))
                                .flex_shrink_0()
                                .rounded(px(8.0))
                                .bg(rgba(if active { 0xFFFF_FF14 } else { 0x0000_0000 }))
                                .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.snapshot.position = target_t;
                                        this.seek_settle_target = Some((target_t, Instant::now()));
                                        if let Some(eng) = this.engine() {
                                            eng.hot()
                                                .position_bits
                                                .store(target_t.to_bits(), Ordering::Relaxed);
                                            eng.seek_exact(target_t);
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .w(px(20.0))
                                        .flex_shrink_0()
                                        .text_size(px(12.0))
                                        .text_color(if active {
                                            rgb(ACCENT_AMBER)
                                        } else {
                                            rgba(0xFFFF_FF59)
                                        })
                                        .child(SharedString::from(format!("{:02}", ch.index + 1))),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .font_weight(if active {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(TEXT_LIST)
                                        })
                                        .child(SharedString::from(ch.title)),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(12.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(SharedString::from(format_time(target_t))),
                                )
                        }))
                    })
                    .when(tab == DrawerTab::Queue, |el| {
                        let list = self.playlist.clone();
                        let cur_idx = self.playlist_index;
                        el.children(list.into_iter().enumerate().map(|(i, p)| {
                            let active = i == cur_idx;
                            let name = Path::new(&p)
                                .file_name()
                                .map_or_else(|| p.clone(), |n| n.to_string_lossy().into_owned());
                            div()
                                .id(("drawer-q", i))
                                .cursor_pointer()
                                .h(px(36.0))
                                .px(px(10.0))
                                .flex_shrink_0()
                                .rounded(px(8.0))
                                .bg(rgba(if active { 0xFFFF_FF14 } else { 0x0000_0000 }))
                                .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.play_playlist_index(i, true, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(
                                    div()
                                        .w(px(20.0))
                                        .flex_shrink_0()
                                        .text_size(px(12.0))
                                        .text_color(if active {
                                            rgb(ACCENT_AMBER)
                                        } else {
                                            rgba(0xFFFF_FF59)
                                        })
                                        .child(SharedString::from(format!("{:02}", i + 1))),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .font_weight(if active {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(TEXT_LIST)
                                        })
                                        .child(SharedString::from(name)),
                                )
                        }))
                    }),
            )
            .when(tab == DrawerTab::Queue, |el| {
                el.child(
                    div()
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(rgba(0xFFFF_FF14))
                        .flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("queue-add-btn")
                                .flex_1()
                                .cursor_pointer()
                                .h(px(30.0))
                                .rounded(px(7.0))
                                .bg(rgba(0xFFFF_FF14))
                                .hover(|st| st.bg(rgba(0xFFFF_FF22)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(5.0))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        Self::add_files_to_queue_dialog(this.win_handle, lang, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(icon(icons::PLUS, 12.0, rgb(TEXT_PRIMARY)))
                                .child(lang.tr("添加", "Add")),
                        )
                        .child(
                            div()
                                .id("queue-clear-btn")
                                .cursor_pointer()
                                .px(px(12.0))
                                .h(px(30.0))
                                .rounded(px(7.0))
                                .bg(rgba(0xFFFF_FF0C))
                                .hover(|st| st.bg(rgba(0xFFFF_FF1C)))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(cur) =
                                            this.playlist.get(this.playlist_index).cloned()
                                        {
                                            this.playlist = vec![cur];
                                            this.playlist_index = 0;
                                        } else {
                                            this.playlist.clear();
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(icon(icons::TRASH, 12.0, rgb(TEXT_MUTED)))
                                .child(lang.tr("清空", "Clear")),
                        ),
                )
            })
    }

    // =========================================================================
    // Tabbed Preferences & About Modal (`⚙`, `Ctrl+,`, or Welcome version badge)
    // =========================================================================
}
