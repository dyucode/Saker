#[allow(clippy::wildcard_imports)]
use super::*;

impl PlayerView {
    pub(super) fn render_video_top_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.snapshot;
        let title = if s.title.is_empty() {
            SharedString::new_static("Saker")
        } else {
            s.title.clone()
        };
        let chapter_suffix = if s.current_chapter >= 0 {
            self.chapter_suffixes
                .get(s.current_chapter as usize)
                .cloned()
        } else {
            None
        };

        let badge_alpha = self.transient_badge_alpha();

        div()
            .absolute()
            .top(px(-10.0 * (1.0 - self.chrome_alpha)))
            .left_0()
            .right_0()
            .h(px(88.0))
            .opacity(self.chrome_alpha)
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgba(0x080A_0FC0), 0.0),
                linear_color_stop(rgba(0x080A_0F00), 1.0),
            ))
            .child(
                div()
                    .h(px(36.0))
                    .pl(px(8.0))
                    .flex()
                    .items_center()
                    // Back button STRICTLY OUTSIDE WindowControlArea::Drag!
                    .child(
                        div()
                            .id("video-back-btn")
                            .occlude()
                            .cursor_pointer()
                            .w(px(30.0))
                            .h(px(30.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.return_to_welcome(cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(icon(icons::BACK, 15.0, rgba(0xFFFF_FFE0))),
                    )
                    // Pure Drag Region (inset 5px from top so top-border resize works!)
                    .child(
                        div()
                            .flex_1()
                            .h(px(31.0))
                            .mt(px(5.0))
                            .pl(px(6.0))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .window_control_area(WindowControlArea::Drag)
                            .block_mouse_except_scroll()
                            .child(
                                div()
                                    .max_w(px(420.0))
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgba(0xFFFF_FFE6))
                                    .truncate()
                                    .child(title),
                            )
                            .when_some(chapter_suffix, |row, ch| {
                                row.child(
                                    div()
                                        .max_w(px(220.0))
                                        .text_size(px(12.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .truncate()
                                        .child(ch),
                                )
                            })
                            // Persistent-on-hover Premium Format Pills (DOLBY VISION / HLG / HDR10+ / DOLBY ATMOS / TRUEHD / DTS-HD)
                            // + transient HW+ / HQ optical pills on load.
                            .when(!self.is_pip, |row| {
                                let premium = self.current_premium_badges();
                                row.when(!premium.is_empty(), |r| {
                                    r.child(div().flex().items_center().gap(px(5.0)).children(
                                        premium.into_iter().map(|b| {
                                            let (bg_c, border_c, text_c) =
                                                Self::badge_palette(b.kind);
                                            div()
                                                .px(px(6.0))
                                                .h(px(18.0))
                                                .rounded(px(4.0))
                                                .bg(rgba(bg_c))
                                                .border_1()
                                                .border_color(rgba(border_c))
                                                .flex()
                                                .items_center()
                                                .text_size(px(9.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(text_c))
                                                .child(b.label)
                                        }),
                                    ))
                                })
                                .when(badge_alpha > 0.01, |r| {
                                    r.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .opacity(badge_alpha)
                                            .when(self.snapshot.is_zero_copy(), |b| {
                                                b.child(
                                                    div()
                                                        .px(px(5.5))
                                                        .h(px(18.0))
                                                        .rounded(px(4.0))
                                                        .bg(rgba(0x0E12_1BD9))
                                                        .border_1()
                                                        .border_color(rgba(0x34D3_9966))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(3.5))
                                                        .text_size(px(10.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(0x34D399))
                                                        .child(icon(
                                                            icons::HW_CHIP,
                                                            11.0,
                                                            rgb(0x34D399),
                                                        ))
                                                        .child("HW+"),
                                                )
                                            })
                                            .when(self.snapshot.hq_mode, |b| {
                                                b.child(
                                                    div()
                                                        .px(px(5.5))
                                                        .h(px(18.0))
                                                        .rounded(px(4.0))
                                                        .bg(rgba(0xFFB5_4722))
                                                        .border_1()
                                                        .border_color(rgba(0xFFB5_4780))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(3.0))
                                                        .text_size(px(10.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(ACCENT_AMBER))
                                                        .child(icon(
                                                            icons::HQ_OPTICAL_ON,
                                                            10.5,
                                                            rgb(ACCENT_AMBER),
                                                        ))
                                                        .child("HQ"),
                                                )
                                            }),
                                    )
                                })
                            }),
                    )
                    // Right: PiP exit pill + Caption cluster (STRICTLY OUTSIDE Drag!)
                    .child(
                        div()
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .when(self.is_pip, |el| {
                                el.child(
                                    div()
                                        .id("exit-pip-top-btn")
                                        .occlude()
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .h(px(26.0))
                                        .rounded(px(7.0))
                                        .bg(rgb(ACCENT_AMBER))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(ACCENT_INK))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                this.toggle_pip(window, cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(icon(icons::PIP_EXIT, 12.0, rgb(ACCENT_INK)))
                                        .child(self.config.lang().tr("返回", "Restore")),
                                )
                            })
                            .child(self.render_caption_buttons(window, cx)),
                    ),
            )
    }

    // =========================================================================
    // Page 2B: Pure Transparent 2-Row Edge-to-Edge Video OSC (Netflix / YouTube Layout)
    // =========================================================================
    pub(super) fn render_video_osc(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.snapshot;
        let duration = s.duration;
        let win_w = f32::from(window.viewport_size().width);
        let dock_w = self.video_osc_width(win_w);

        let live_pct = if duration > 0.1 {
            (s.position / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let display_pct = self.seek_drag_ratio.unwrap_or(live_pct);
        let display_secs = if let Some(r) = self.seek_drag_ratio {
            f64::from(r) * duration
        } else {
            s.position
        };
        let cur_str = format_timestamp_shared(display_secs, false, false);
        let rem_str = format_timestamp_shared((duration - display_secs).max(0.0), true, false);
        let vol_ratio = if s.is_muted {
            0.0_f32
        } else {
            (s.volume / 100.0).clamp(0.0, 1.0) as f32
        };
        let is_fs = window.is_fullscreen();
        let hover_ratio = self.seek_hover_ratio;
        let track_thick = self.is_dragging_seek || hover_ratio.is_some();

        let has_active_sub = self.tracks.iter().any(|t| t.kind == "sub" && t.selected);
        let seek_pad_x = if self.is_pip { 12.0 } else { VIDEO_OSC_PAD_X };
        let seek_track_w = if self.is_pip {
            (dock_w - 2.0 * seek_pad_x).max(80.0)
        } else {
            (dock_w - 2.0 * (seek_pad_x + VIDEO_TIME_COL_W + VIDEO_SEEK_GAP)).max(80.0)
        };

        // Minimalist optical active indicator (amber icon + 4px glowing dot)
        let ib = |id: &'static str, path: &'static str, sz: f32, active: bool| {
            div()
                .id(id)
                .relative()
                .cursor_pointer()
                .w(px(34.0))
                .h(px(34.0))
                .rounded(px(8.0))
                .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    path,
                    sz,
                    if active {
                        rgb(ACCENT_AMBER)
                    } else {
                        rgba(0xFFFF_FFE0)
                    },
                ))
                .when(active, |el| {
                    el.child(
                        div()
                            .absolute()
                            .bottom(px(2.5))
                            .w(px(4.0))
                            .h(px(4.0))
                            .rounded(px(2.0))
                            .bg(rgb(ACCENT_AMBER)),
                    )
                })
        };

        div()
            .absolute()
            .bottom(px(-10.0 * (1.0 - self.chrome_alpha)))
            .left_0()
            .right_0()
            .opacity(self.chrome_alpha)
            // Pure transparent bottom vignette (zero top border, zero gray frosted slab!)
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgba(0x080A_0F00), 0.0),
                linear_color_stop(rgba(0x080A_0FA8), 1.0),
            ))
            .flex()
            .items_end()
            .justify_center()
            .pt(px(if self.is_pip { 12.0 } else { 28.0 }))
            .pb(px(if self.is_pip { 10.0 } else { 14.0 }))
            .child(
                div()
                    .id("video-osc-capsule")
                    .occlude()
                    .relative()
                    .w(px(dock_w))
                    .px(px(seek_pad_x))
                    .flex()
                    .flex_col_reverse()
                    .gap(px(10.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(self.active_popover == ActivePopover::Tracks, |el| {
                        let win_h = f32::from(window.viewport_size().height);
                        el.child(self.render_tracks_popover(dock_w, win_h, cx))
                    })
                    // Row 2 (Bottom): Netflix / YouTube Left-Aligned Transport + Compact 92px Volume | Fitts-Ordered Right Cluster
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(self.render_hero_play_button("play-btn", 42.0, 19.0, cx))
                                    .when(!self.is_pip, |row| {
                                        row.child(self.render_speed_transport_button(
                                            "seek-back",
                                            false,
                                            34.0,
                                            17.0,
                                            cx,
                                        ))
                                        .child(self.render_speed_transport_button(
                                            "seek-fwd", true, 34.0, 17.0, cx,
                                        ))
                                        .child(
                                            div()
                                                .id("vol-hover-group")
                                                .ml(px(6.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .id("mute-btn")
                                                        .cursor_pointer()
                                                        .w(px(32.0))
                                                        .h(px(32.0))
                                                        .rounded(px(8.0))
                                                        .border_1()
                                                        .border_color(if s.is_muted {
                                                            rgba(0xF871_7173)
                                                        } else {
                                                            rgba(0x0000_0000)
                                                        })
                                                        .when(s.is_muted, |st| {
                                                            st.bg(rgba(0xF871_711F))
                                                        })
                                                        .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(icon(
                                                            volume_icon_for(s.is_muted, s.volume),
                                                            17.0,
                                                            if s.is_muted {
                                                                rgb(0xF87171)
                                                            } else {
                                                                rgba(0xFFFF_FFE0)
                                                            },
                                                        ))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                if let Some(eng) = this.engine() {
                                                                    eng.toggle_mute();
                                                                    this.snapshot.is_muted =
                                                                        !this.snapshot.is_muted;
                                                                    cx.notify();
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("vol-slider")
                                                        .cursor_pointer()
                                                        .w(px(VOL_TRACK_W))
                                                        .h(px(20.0))
                                                        .flex()
                                                        .items_center()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(
                                                                |this,
                                                                 ev: &MouseDownEvent,
                                                                 window,
                                                                 cx| {
                                                                    this.is_dragging_volume = true;
                                                                    let vp = window.viewport_size();
                                                                    this.apply_volume_from_mouse_x(
                                                                        f32::from(vp.width),
                                                                        f32::from(vp.height),
                                                                        f32::from(ev.position.x),
                                                                        cx,
                                                                    );
                                                                    this.wake_chrome(cx);
                                                                    cx.stop_propagation();
                                                                },
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .relative()
                                                                .w_full()
                                                                .h(px(3.0))
                                                                .rounded(px(2.0))
                                                                .bg(rgba(0xFFFF_FF38))
                                                                .child(
                                                                    div()
                                                                        .h_full()
                                                                        .w(gpui::relative(
                                                                            vol_ratio,
                                                                        ))
                                                                        .rounded(px(2.0))
                                                                        .bg(rgb(0xF8FAFC)),
                                                                ),
                                                        ),
                                                ),
                                        )
                                    }),
                            )
                            .child(div().flex_1())
                            .when(!self.is_pip, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(4.0))
                                        .child(
                                            ib(
                                                "tracks-btn",
                                                if has_active_sub {
                                                    icons::SUBTITLES_ON
                                                } else {
                                                    icons::SUBTITLES
                                                },
                                                17.0,
                                                self.active_popover == ActivePopover::Tracks
                                                    || has_active_sub,
                                            )
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_popover(ActivePopover::Tracks, cx);
                                                    cx.stop_propagation();
                                                }),
                                            ),
                                        )
                                        .child(
                                            ib(
                                                "osc-drawer-btn",
                                                icons::CHAPTERS,
                                                17.0,
                                                self.drawer_open,
                                            )
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_drawer(cx);
                                                    cx.stop_propagation();
                                                }),
                                            ),
                                        )
                                        .when(dock_w >= 460.0, |r| {
                                            r.child(
                                                ib("pip-btn", icons::PIP_ENTER, 17.0, false)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, window, cx| {
                                                            this.toggle_pip(window, cx);
                                                            cx.stop_propagation();
                                                        }),
                                                    ),
                                            )
                                        })
                                        .child(
                                            ib(
                                                "fs-btn",
                                                if is_fs {
                                                    icons::FS_EXIT
                                                } else {
                                                    icons::FS_ENTER
                                                },
                                                16.5,
                                                is_fs,
                                            )
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, window, cx| {
                                                    window.toggle_fullscreen();
                                                    if let Some(h) = this.video_host() {
                                                        h.sync_now();
                                                    }
                                                    cx.stop_propagation();
                                                }),
                                            ),
                                        ),
                                )
                            }),
                    )
                    // Row 2: Current Time | Amber Seek Track | Remaining Time
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(VIDEO_SEEK_GAP))
                            .text_size(px(12.0))
                            .when(!self.is_pip, |row| {
                                row.child(
                                    div()
                                        .w(px(VIDEO_TIME_COL_W))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .text_color(rgba(0xFFFF_FFE6))
                                        .child(cur_str),
                                )
                            })
                            .child(
                                div()
                                    .id("seekbar-hit")
                                    .relative()
                                    .cursor_pointer()
                                    .flex_1()
                                    .h(px(20.0))
                                    .flex()
                                    .items_center()
                                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                        if !*hovered && !this.is_dragging_seek {
                                            this.seek_hover_ratio = None;
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_move(cx.listener(
                                        |this, ev: &MouseMoveEvent, window, cx| {
                                            if this.is_dragging_seek {
                                                return;
                                            }
                                            let vp = window.viewport_size();
                                            let rel = this.seek_ratio_from_window_x(
                                                f32::from(vp.width),
                                                f32::from(vp.height),
                                                f32::from(ev.position.x),
                                            );
                                            this.seek_hover_ratio = Some(rel);
                                            if this.snapshot.duration > 1.0
                                                && let Some(eng) = this.engine()
                                            {
                                                eng.prefetch_gop_at_secs(
                                                    f64::from(rel) * this.snapshot.duration,
                                                );
                                            }
                                            this.wake_chrome(cx);
                                            cx.notify();
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                            let vp = window.viewport_size();
                                            let rel = this.seek_ratio_from_window_x(
                                                f32::from(vp.width),
                                                f32::from(vp.height),
                                                f32::from(ev.position.x),
                                            );
                                            this.begin_seek_drag(rel, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .when_some(
                                        hover_ratio.filter(|_| duration > 1.0 && !self.is_pip),
                                        |bar, hr| {
                                            let hover_secs = f64::from(hr) * duration;
                                            let t_str =
                                                format_timestamp_shared(hover_secs, false, false);
                                            let ch = self
                                                .chapter_title_at(hover_secs)
                                                .map(ToString::to_string);
                                            let suppress_thumb_decode = self.is_dragging_seek
                                                || self
                                                    .post_seek_quiet_until
                                                    .is_some_and(|t| Instant::now() < t);
                                            let thumb = if suppress_thumb_decode {
                                                self.thumbnailer
                                                    .lookup_cached_only(hover_secs, duration)
                                            } else {
                                                self.thumbnailer
                                                    .request_and_get(hover_secs, duration)
                                            };

                                            if let Some(frame_img) = thumb {
                                                let smooth_hr =
                                                    self.thumb_smooth_ratio.unwrap_or(hr);
                                                let card_w = 168.0_f32;
                                                let card_left = (smooth_hr * seek_track_w
                                                    - card_w * 0.5)
                                                    .clamp(0.0, (seek_track_w - card_w).max(0.0));
                                                bar.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(-140.0))
                                                        .left(px(card_left))
                                                        .w(px(card_w))
                                                        .p(px(4.0))
                                                        .rounded(px(8.0))
                                                        .bg(rgba(0x0B0E_16F2))
                                                        .border_1()
                                                        .border_color(rgba(0xFFB5_474D))
                                                        .shadow(elevated_shadow())
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .w(px(160.0))
                                                                .h(px(90.0))
                                                                .rounded(px(5.0))
                                                                .overflow_hidden()
                                                                .bg(rgb(CANVAS_VOID))
                                                                .child(
                                                                    img(ImageSource::Render(
                                                                        frame_img,
                                                                    ))
                                                                    .w(px(160.0))
                                                                    .h(px(90.0)),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(3.0))
                                                                .h(px(20.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(6.0))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.5))
                                                                        .font_weight(
                                                                            FontWeight::BOLD,
                                                                        )
                                                                        .text_color(rgb(
                                                                            ACCENT_AMBER,
                                                                        ))
                                                                        .child(t_str),
                                                                )
                                                                .when_some(ch, |row, title| {
                                                                    row.child(
                                                                        div()
                                                                            .flex_1()
                                                                            .truncate()
                                                                            .text_right()
                                                                            .text_size(px(10.5))
                                                                            .text_color(rgba(
                                                                                0xFFFF_FFB3,
                                                                            ))
                                                                            .child(
                                                                                SharedString::from(
                                                                                    title,
                                                                                ),
                                                                            ),
                                                                    )
                                                                }),
                                                        ),
                                                )
                                            } else {
                                                bar.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(-98.0))
                                                        .left(gpui::relative(hr.clamp(0.05, 0.78)))
                                                        .px(px(9.0))
                                                        .h(px(28.0))
                                                        .rounded(px(6.0))
                                                        .bg(rgba(GLASS_OBSIDIAN))
                                                        .border_1()
                                                        .border_color(rgba(GLASS_BORDER))
                                                        .shadow(subtle_shadow())
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(ACCENT_AMBER))
                                                                .child(t_str),
                                                        )
                                                        .when_some(ch, |tip, title| {
                                                            tip.child(
                                                                div()
                                                                    .max_w(px(140.0))
                                                                    .truncate()
                                                                    .text_size(px(12.0))
                                                                    .text_color(rgba(0xFFFF_FFB3))
                                                                    .child(SharedString::from(
                                                                        title,
                                                                    )),
                                                            )
                                                        }),
                                                )
                                            }
                                        },
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .w_full()
                                            .h(px(if track_thick { 6.0 } else { 4.0 }))
                                            .rounded(px(3.0))
                                            .bg(rgba(0xFFFF_FF2E))
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(gpui::relative(display_pct))
                                                    .rounded(px(3.0))
                                                    .bg(rgb(ACCENT_AMBER)),
                                            )
                                            // Scheme A: Velocity-scaled amber Mach light-blade trail during fast scrub!
                                            .when(self.seek_drag_vel.abs() > 0.02, |bar| {
                                                let vel = self.seek_drag_vel;
                                                let trail_w = (vel.abs() * 64.0).clamp(8.0, 64.0);
                                                let trail_alpha =
                                                    (vel.abs() * 0.92).clamp(0.15, 0.92);
                                                let left_px = if vel > 0.0 {
                                                    (display_pct * seek_track_w - trail_w).max(0.0)
                                                } else {
                                                    (display_pct * seek_track_w)
                                                        .min((seek_track_w - trail_w).max(0.0))
                                                };
                                                let angle = if vel > 0.0 { 90.0 } else { 270.0 };
                                                bar.child(
                                                    div()
                                                        .absolute()
                                                        .top_0()
                                                        .bottom_0()
                                                        .left(px(left_px))
                                                        .w(px(trail_w))
                                                        .rounded(px(3.0))
                                                        .opacity(trail_alpha)
                                                        .bg(linear_gradient(
                                                            angle,
                                                            linear_color_stop(
                                                                rgba(0xFFD0_7A00),
                                                                0.0,
                                                            ),
                                                            linear_color_stop(
                                                                rgba(0xFFE6_ADFF),
                                                                1.0,
                                                            ),
                                                        )),
                                                )
                                            })
                                            .when(
                                                duration > 1.0 && !self.chapters.is_empty(),
                                                |bar| {
                                                    bar.children(self.chapters.iter().filter_map(
                                                        |c| {
                                                            let r = (c.time_secs / duration) as f32;
                                                            if r > 0.01 && r < 0.99 {
                                                                Some(
                                                                    div()
                                                                        .absolute()
                                                                        .top_0()
                                                                        .bottom_0()
                                                                        .left(gpui::relative(r))
                                                                        .w(px(2.0))
                                                                        .bg(rgba(0x0000_00B3)),
                                                                )
                                                            } else {
                                                                None
                                                            }
                                                        },
                                                    ))
                                                },
                                            )
                                            .when_some(
                                                self.ab_loop_ui.filter(|_| duration > 1.0),
                                                |bar, (a_s, b_opt)| {
                                                    let a_pct =
                                                        ((a_s / duration) as f32).clamp(0.0, 1.0);
                                                    let b_pct = b_opt.map_or(a_pct, |b| {
                                                        ((b / duration) as f32).clamp(a_pct, 1.0)
                                                    });
                                                    bar.when(b_pct > a_pct + 0.002, |el| {
                                                        el.child(
                                                            div()
                                                                .absolute()
                                                                .top(px(-1.0))
                                                                .bottom(px(-1.0))
                                                                .left(gpui::relative(a_pct))
                                                                .w(gpui::relative(b_pct - a_pct))
                                                                .rounded(px(3.0))
                                                                .bg(rgba(0x34D3_9955)),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .top(px(-3.0))
                                                            .bottom(px(-3.0))
                                                            .left(gpui::relative(a_pct))
                                                            .w(px(2.5))
                                                            .rounded(px(1.5))
                                                            .bg(rgb(0x0034_D399)),
                                                    )
                                                    .when(b_opt.is_some(), |el| {
                                                        el.child(
                                                            div()
                                                                .absolute()
                                                                .top(px(-3.0))
                                                                .bottom(px(-3.0))
                                                                .left(gpui::relative(b_pct))
                                                                .w(px(2.5))
                                                                .rounded(px(1.5))
                                                                .bg(rgb(0x0034_D399)),
                                                        )
                                                    })
                                                },
                                            )
                                            .when(track_thick, |bar| {
                                                bar.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(-3.0))
                                                        .left(gpui::relative(display_pct))
                                                        .ml(px(-6.0))
                                                        .w(px(12.0))
                                                        .h(px(12.0))
                                                        .rounded(px(6.0))
                                                        .bg(rgb(0xFFFFFF))
                                                        .shadow(subtle_shadow()),
                                                )
                                            }),
                                    ),
                            )
                            .when(!self.is_pip, |row| {
                                row.child(
                                    div()
                                        .w(px(VIDEO_TIME_COL_W))
                                        .flex_shrink_0()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(rem_str),
                                )
                            }),
                    ),
            )
    }

    // =========================================================================
    // Page 3: Immersive Centered Saker Music Player (Scales Mini -> 900x560 -> 4K Maximized!)
    // =========================================================================
}
