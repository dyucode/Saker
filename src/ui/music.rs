#[allow(clippy::wildcard_imports)]
use super::*;

impl PlayerView {
    pub(super) fn render_music_view(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width);
        let win_h = f32::from(vp.height);
        let ml = MusicLayout::compute(win_w, win_h);

        let s = &self.snapshot;
        let show_controls = self.show_chrome
            || s.is_paused
            || self.is_dragging_seek
            || self.is_dragging_volume
            || self.active_popover != ActivePopover::None;

        let duration = s.duration;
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
        let cur_str = format_timestamp_shared(display_secs, false, true);
        let rem_str = format_timestamp_shared((duration - display_secs).max(0.0), true, true);
        let vol_ratio = if s.is_muted {
            0.0_f32
        } else {
            (s.volume / 100.0).clamp(0.0, 1.0) as f32
        };

        let title = if s.title.is_empty() {
            SharedString::new_static("Saker")
        } else {
            s.title.clone()
        };
        let lang = self.config.lang();
        let subtitle: SharedString = match (s.artist.is_empty(), s.album.is_empty()) {
            (false, false) => self.cached_music_subtitle.2.clone(),
            (false, true) => s.artist.clone(),
            (true, false) => s.album.clone(),
            (true, true) => SharedString::new_static(lang.tr("本地音频", "Local Audio")),
        };
        let focus_t = self.album_focus_t;
        let focus_art_max = (win_h - 86.0).min(win_w - 64.0).clamp(160.0, 560.0);
        let base_art_max = ml.art_max + (focus_art_max - ml.art_max) * focus_t;
        let art_sz = (base_art_max * self.music_pause_scale).round();
        let art_radius = ml.art_radius + 6.0 * focus_t;
        let show_art = ml.show_art || focus_t > 0.05;
        let chrome_opacity = (1.0 - focus_t * 1.15).clamp(0.0, 1.0);
        let track_thick = self.is_dragging_seek || self.seek_hover_ratio.is_some();

        // Scheme C: Solid Amber Inversion for active Music controls (`Shuffle`, `Repeat`)
        let ib = |id: &'static str, path: &'static str, sz: f32, active: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .w(px(32.0))
                .h(px(32.0))
                .rounded(px(8.0))
                .when(active, |st| {
                    st.bg(rgb(ACCENT_AMBER)).shadow(subtle_shadow())
                })
                .hover(|st| {
                    if active {
                        st.bg(rgb(0xFFC46B))
                    } else {
                        st.bg(rgba(0xFFFF_FF18))
                    }
                })
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    path,
                    sz,
                    if active {
                        rgb(ACCENT_INK)
                    } else {
                        rgba(0xFFFF_FFE0)
                    },
                ))
        };

        div()
            .id("music-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                165.0,
                linear_color_stop(rgb(0x141722), 0.0),
                linear_color_stop(rgb(CANVAS_VOID), 1.0),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if this.active_popover == ActivePopover::ContextMenu {
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                        return;
                    }
                    if this.active_popover == ActivePopover::None {
                        let scale = window.scale_factor();
                        this.canvas_drag = Some(CanvasDragState {
                            anchor_phys_x: (f32::from(ev.position.x) * scale).round() as i32,
                            anchor_phys_y: (f32::from(ev.position.y) * scale).round() as i32,
                            active: false,
                            toggle_pause_on_click: false,
                            press_seq: 0,
                            boost_activated: false,
                        });
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.context_menu_pos = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.active_popover = ActivePopover::ContextMenu;
                    this.wake_chrome(cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            // Fixed 36px Top Row (`←` Back & Win11 Caption Buttons)
            .child(
                div()
                    .h(px(36.0))
                    .w_full()
                    .flex_shrink_0()
                    .pl(px(8.0))
                    .flex()
                    .items_center()
                    .opacity(if show_controls && focus_t < 0.7 {
                        1.0
                    } else if window.is_fullscreen() {
                        0.0
                    } else {
                        0.38
                    })
                    .child(
                        div()
                            .id("music-back-btn")
                            .cursor_pointer()
                            .w(px(30.0))
                            .h(px(30.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .hover(|st| st.bg(rgba(0xFFFF_FF18)))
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
                    .child(
                        div()
                            .flex_1()
                            .h(px(31.0))
                            .mt(px(5.0))
                            .window_control_area(WindowControlArea::Drag)
                            .block_mouse_except_scroll(),
                    )
                    .child(self.render_caption_buttons(window, cx)),
            )
            // Centered Immersive Stage: Click Album Cover to toggle Pure Album-Centric Minimal Stage!
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .pb(px(ml.stage_pb * (1.0 - focus_t)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .when(show_art, |col| {
                                col.child(
                                    div()
                                        .w(px(base_art_max))
                                        .h(px(base_art_max))
                                        .mb(px(ml.art_mb * (1.0 - focus_t)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            div()
                                                .id("music-album-cover")
                                                .cursor_pointer()
                                                .w(px(art_sz))
                                                .h(px(art_sz))
                                                .rounded(px(art_radius))
                                                .overflow_hidden()
                                                .border_1()
                                                .border_color(if focus_t > 0.5 {
                                                    rgba(0xFFB5_4738)
                                                } else {
                                                    rgba(0xFFFF_FF1A)
                                                })
                                                .shadow(elevated_shadow())
                                                .bg(linear_gradient(
                                                    150.0,
                                                    linear_color_stop(rgb(SURFACE_RESUME), 0.0),
                                                    linear_color_stop(rgb(SURFACE_OBSIDIAN), 1.0),
                                                ))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.music_album_focus =
                                                            !this.music_album_focus;
                                                        let _ = this
                                                            .wake_tx
                                                            .try_send(WakeSignal::StateChanged);
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    }),
                                                )
                                                .when_some(self.album_art.clone(), |box_el, art| {
                                                    box_el.child(
                                                        img(ImageSource::Image(art))
                                                            .size_full()
                                                            .rounded(px(art_radius))
                                                            .object_fit(gpui::ObjectFit::Cover),
                                                    )
                                                })
                                                .when(self.album_art.is_none(), |box_el| {
                                                    box_el.child(icon(
                                                        icons::MUSIC,
                                                        (art_sz * 0.28).clamp(28.0, 112.0),
                                                        rgba(0xFFB5_4766),
                                                    ))
                                                }),
                                        ),
                                )
                            })
                            // Title + Unified Darkroom Optical Control Capsule (dissolves cleanly in Album Focus Mode!)
                            .when(chrome_opacity > 0.01, |col| {
                                let title_box_w = (win_w - 72.0).clamp(ml.col_w, 680.0);
                                col.child(
                                    div()
                                        .opacity(chrome_opacity)
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .child(
                                            div()
                                                .w(px(title_box_w))
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap(px(3.5))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_center()
                                                        .font(self.display_font.clone())
                                                        .text_size(px(ml.title_sz))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .truncate()
                                                        .child(title),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(px(ml.sub_sz))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .truncate()
                                                        .child(subtitle),
                                                ),
                                        )
                                        // Darkroom 120fps Synced Lyrics Stage (`.lrc` + embedded, click any line to seek!)
                                        .when(!self.synced_lyrics.is_empty() && win_h >= 420.0, |box_el| {
                                            let active_idx = self
                                                .synced_lyrics
                                                .active_index(self.snapshot.position);
                                            let cur_i = active_idx.unwrap_or(0);
                                            let prev_line = cur_i
                                                .checked_sub(1)
                                                .and_then(|i| self.synced_lyrics.lines.get(i));
                                            let active_line = self.synced_lyrics.lines.get(cur_i);
                                            let next_line = self.synced_lyrics.lines.get(cur_i + 1);
                                            let mut lyr_col = div()
                                                .mt(px(10.0))
                                                .w(px(title_box_w))
                                                .px(px(12.0))
                                                .py(px(6.0))
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap(px(4.0));
                                            if let Some(pl) = prev_line {
                                                let seek_t = pl.time_secs;
                                                lyr_col = lyr_col.child(
                                                    div()
                                                        .id("lrc-prev")
                                                        .cursor_pointer()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(px(12.0))
                                                        .text_color(rgba(0x94A3_B880))
                                                        .hover(|st| st.text_color(rgb(TEXT_SECONDARY)))
                                                        .truncate()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Some(eng) = this.engine() {
                                                                    eng.seek_exact(seek_t);
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(pl.text.clone()),
                                                );
                                            }
                                            if let Some(al) = active_line {
                                                let seek_t = al.time_secs;
                                                let is_started = active_idx.is_some();
                                                lyr_col = lyr_col.child(
                                                    div()
                                                        .id("lrc-active")
                                                        .cursor_pointer()
                                                        .w_full()
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .gap(px(2.0))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Some(eng) = this.engine() {
                                                                    eng.seek_exact(seek_t);
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .text_center()
                                                                .text_size(px(14.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(if is_started {
                                                                    rgb(ACCENT_AMBER)
                                                                } else {
                                                                    rgb(TEXT_SECONDARY)
                                                                })
                                                                .truncate()
                                                                .child(al.text.clone()),
                                                        )
                                                        .when_some(
                                                            al.translation.clone(),
                                                            |c, tr| {
                                                                c.child(
                                                                    div()
                                                                        .w_full()
                                                                        .text_center()
                                                                        .text_size(px(11.5))
                                                                        .text_color(rgba(
                                                                            0xE2E8_F0B0,
                                                                        ))
                                                                        .truncate()
                                                                        .child(tr),
                                                                )
                                                            },
                                                        ),
                                                );
                                            }
                                            if let Some(nl) = next_line {
                                                let seek_t = nl.time_secs;
                                                lyr_col = lyr_col.child(
                                                    div()
                                                        .id("lrc-next")
                                                        .cursor_pointer()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(px(12.0))
                                                        .text_color(rgba(0x94A3_B880))
                                                        .hover(|st| st.text_color(rgb(TEXT_SECONDARY)))
                                                        .truncate()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Some(eng) = this.engine() {
                                                                    eng.seek_exact(seek_t);
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(nl.text.clone()),
                                                );
                                            }
                                            box_el.child(lyr_col)
                                        })
                                        // Optional 120fps Darkroom Amber FFT Spectrum + Stereo VU Meter (`0%` overhead when off!)
                                        .when(self.config.audio_visualizer, |box_el| {
                                            let (bands, vu_l, vu_r) = self.engine().map_or(
                                                ([0.0; crate::audio_dsp::VIS_BANDS], 0.0, 0.0),
                                                |e| e.visualizer_snapshot(),
                                            );
                                            box_el.child(
                                                div()
                                                    .mt(px(8.0))
                                                    .w(px(ml.col_w))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(5.0))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .h(px(28.0))
                                                            .px(px(6.0))
                                                            .flex()
                                                            .items_end()
                                                            .justify_between()
                                                            .gap(px(3.0))
                                                            .children(bands.into_iter().map(|v| {
                                                                let h_px = (2.0
                                                                    + v.clamp(0.0, 1.0) * 26.0)
                                                                    .clamp(2.0, 28.0);
                                                                div()
                                                                    .flex_1()
                                                                    .h(px(h_px))
                                                                    .rounded(px(2.0))
                                                                    .bg(if v > 0.72 {
                                                                        rgb(ACCENT_AMBER)
                                                                    } else {
                                                                        rgba(0xFFB5_47B8)
                                                                    })
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .px(px(6.0))
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .h(px(3.0))
                                                                    .rounded(px(2.0))
                                                                    .bg(rgba(0xFFFF_FF14))
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(gpui::relative(
                                                                                vu_l.clamp(0.0, 1.0),
                                                                            ))
                                                                            .rounded(px(2.0))
                                                                            .bg(rgb(ACCENT_AMBER)),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .h(px(3.0))
                                                                    .rounded(px(2.0))
                                                                    .bg(rgba(0xFFFF_FF14))
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(gpui::relative(
                                                                                vu_r.clamp(0.0, 1.0),
                                                                            ))
                                                                            .rounded(px(2.0))
                                                                            .bg(rgb(ACCENT_AMBER)),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                        })
                                        // Unified Darkroom Optical Capsule (100% consistent with Video OSC!)
                                        .child(
                                            div()
                                                .mt(px(ml.seek_mt))
                                                .px(px(16.0))
                                                .pt(px(11.0))
                                                .pb(px(11.0))
                                                .rounded(px(12.0))
                                                .bg(rgba(GLASS_OBSIDIAN))
                                                .border_1()
                                                .border_color(rgba(GLASS_BORDER))
                                                .shadow(subtle_shadow())
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .child(
                                                    div()
                                                        .w(px(ml.col_w))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(ml.ctrl_gap.max(7.0)))
                                                        // Row 1: Current Time | Amber Seekbar | Remaining Time
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(MUSIC_SEEK_GAP))
                                                                .text_size(px(ml.time_sz))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .child(
                                                                    div()
                                                                        .w(px(ml.time_col_w))
                                                                        .flex_shrink_0()
                                                                        .flex()
                                                                        .justify_end()
                                                                        .text_color(rgba(
                                                                            0xFFFF_FFE0,
                                                                        ))
                                                                        .child(cur_str),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id("music-seek-hit")
                                                                        .cursor_pointer()
                                                                        .flex_1()
                                                                        .h(px(20.0))
                                                                        .flex()
                                                                        .items_center()
                                                                        .on_hover(cx.listener(
                                                                            |this,
                                                                             hovered: &bool,
                                                                             _,
                                                                             cx| {
                                                                                if !*hovered
                                                                                    && !this
                                                                                        .is_dragging_seek
                                                                                {
                                                                                    this.seek_hover_ratio =
                                                                                        None;
                                                                                    cx.notify();
                                                                                }
                                                                            },
                                                                        ))
                                                                        .on_mouse_move(cx.listener(
                                                                            |this,
                                                                             ev: &MouseMoveEvent,
                                                                             window,
                                                                             cx| {
                                                                                if this
                                                                                    .is_dragging_seek
                                                                                {
                                                                                    return;
                                                                                }
                                                                                let vp = window
                                                                                    .viewport_size();
                                                                                this.seek_hover_ratio =
                                                                                    Some(
                                                                                        this.seek_ratio_from_window_x(
                                                                                            f32::from(
                                                                                                vp.width,
                                                                                            ),
                                                                                            f32::from(
                                                                                                vp.height,
                                                                                            ),
                                                                                            f32::from(
                                                                                                ev.position
                                                                                                    .x,
                                                                                            ),
                                                                                        ),
                                                                                    );
                                                                                this.wake_chrome(cx);
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            cx.listener(
                                                                                |this,
                                                                                 ev: &MouseDownEvent,
                                                                                 window,
                                                                                 cx| {
                                                                                    let vp = window
                                                                                        .viewport_size();
                                                                                    let rel = this
                                                                                        .seek_ratio_from_window_x(
                                                                                            f32::from(
                                                                                                vp.width,
                                                                                            ),
                                                                                            f32::from(
                                                                                                vp.height,
                                                                                            ),
                                                                                            f32::from(
                                                                                                ev.position
                                                                                                    .x,
                                                                                            ),
                                                                                        );
                                                                                    this.begin_seek_drag(
                                                                                        rel, cx,
                                                                                    );
                                                                                    cx.stop_propagation();
                                                                                },
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .relative()
                                                                                .w_full()
                                                                                .h(px(
                                                                                    if track_thick {
                                                                                        5.5
                                                                                    } else {
                                                                                        4.0
                                                                                    },
                                                                                ))
                                                                                .rounded(px(3.0))
                                                                                .bg(rgba(0xFFFF_FF29))
                                                                                .child(
                                                                                    div()
                                                                                        .h_full()
                                                                                        .w(gpui::relative(
                                                                                            display_pct,
                                                                                        ))
                                                                                        .rounded(px(3.0))
                                                                                        .bg(rgb(
                                                                                            ACCENT_AMBER,
                                                                                        )),
                                                                                )
                                                                                .when(
                                                                                    track_thick,
                                                                                    |bar| {
                                                                                        bar.child(
                                                                                            div()
                                                                                                .absolute()
                                                                                                .top(px(
                                                                                                    -3.25,
                                                                                                ))
                                                                                                .left(
                                                                                                    gpui::relative(
                                                                                                        display_pct,
                                                                                                    ),
                                                                                                )
                                                                                                .ml(px(
                                                                                                    -6.0,
                                                                                                ))
                                                                                                .w(px(12.0))
                                                                                                .h(px(12.0))
                                                                                                .rounded(px(
                                                                                                    6.0,
                                                                                                ))
                                                                                                .bg(rgb(
                                                                                                    0xFFFFFF,
                                                                                                ))
                                                                                                .shadow(
                                                                                                    subtle_shadow(),
                                                                                                ),
                                                                                        )
                                                                                    },
                                                                                ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w(px(ml.time_col_w))
                                                                        .flex_shrink_0()
                                                                        .child(rem_str),
                                                                ),
                                                        )
                                                        // Row 2: Unified Transport (Shuffle · Prev · « · Solid Amber Hero Play · » · Next · Repeat)
                                                        .when(show_controls, |capsule| {
                                                            capsule
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .child(
                                                                            ib(
                                                                                "m-shuffle-btn",
                                                                                icons::SHUFFLE,
                                                                                ml.mode_icon_sz,
                                                                                self.music_shuffle,
                                                                            )
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.music_shuffle =
                                                                                            !this
                                                                                                .music_shuffle;
                                                                                        this.refresh_gapless_next();
                                                                                        cx.stop_propagation();
                                                                                        cx.notify();
                                                                                    },
                                                                                ),
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            ib(
                                                                                "m-prev-btn",
                                                                                icons::PREV,
                                                                                ml.prev_next_sz,
                                                                                false,
                                                                            )
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.play_playlist_delta(
                                                                                            -1, cx,
                                                                                        );
                                                                                        cx.stop_propagation();
                                                                                    },
                                                                                ),
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            self.render_speed_transport_button(
                                                                                "m-rew-btn",
                                                                                false,
                                                                                32.0,
                                                                                16.0,
                                                                                cx,
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            self.render_hero_play_button(
                                                                                "m-play-btn",
                                                                                ml.play_sz,
                                                                                ml.play_icon_sz,
                                                                                cx,
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            self.render_speed_transport_button(
                                                                                "m-fwd-btn",
                                                                                true,
                                                                                32.0,
                                                                                16.0,
                                                                                cx,
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            ib(
                                                                                "m-next-btn",
                                                                                icons::NEXT,
                                                                                ml.prev_next_sz,
                                                                                false,
                                                                            )
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.play_playlist_delta(
                                                                                            1, cx,
                                                                                        );
                                                                                        cx.stop_propagation();
                                                                                    },
                                                                                ),
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            ib(
                                                                                "m-repeat-btn",
                                                                                icons::REPEAT,
                                                                                ml.mode_icon_sz,
                                                                                self.music_repeat,
                                                                            )
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.music_repeat =
                                                                                            !this
                                                                                                .music_repeat;
                                                                                        this.refresh_gapless_next();
                                                                                        cx.stop_propagation();
                                                                                        cx.notify();
                                                                                    },
                                                                                ),
                                                                            ),
                                                                        ),
                                                                )
                                                                // Row 3: Unified Single-Mute-Icon Volume Bar + Right Playlist Queue Button
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(MUSIC_SEEK_GAP))
                                                                        .child(
                                                                            div()
                                                                                .id("m-mute-btn")
                                                                                .cursor_pointer()
                                                                                .w(px(ml.time_col_w))
                                                                                .h(px(26.0))
                                                                                .flex_shrink_0()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_end()
                                                                                .on_mouse_down(
                                                                                    MouseButton::Left,
                                                                                    cx.listener(
                                                                                        |this,
                                                                                         _,
                                                                                         _,
                                                                                         cx| {
                                                                                            if let Some(
                                                                                                eng,
                                                                                            ) = this
                                                                                                .engine()
                                                                                            {
                                                                                                eng.toggle_mute();
                                                                                                this.snapshot
                                                                                                    .is_muted = !this
                                                                                                    .snapshot
                                                                                                    .is_muted;
                                                                                                cx.notify();
                                                                                            }
                                                                                            cx.stop_propagation();
                                                                                        },
                                                                                    ),
                                                                                )
                                                                                .child(icon(
                                                                                    volume_icon_for(
                                                                                        s.is_muted,
                                                                                        s.volume,
                                                                                    ),
                                                                                    15.5,
                                                                                    if s.is_muted {
                                                                                        rgb(0xF87171)
                                                                                    } else {
                                                                                        rgba(0xFFFF_FFD9)
                                                                                    },
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .id("music-vol-slider")
                                                                                .cursor_pointer()
                                                                                .flex_1()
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
                                                                                            this.is_dragging_volume =
                                                                                                true;
                                                                                            let vp = window
                                                                                                .viewport_size();
                                                                                            this.apply_volume_from_mouse_x(
                                                                                                f32::from(
                                                                                                    vp.width,
                                                                                                ),
                                                                                                f32::from(
                                                                                                    vp.height,
                                                                                                ),
                                                                                                f32::from(
                                                                                                    ev.position
                                                                                                        .x,
                                                                                                ),
                                                                                                cx,
                                                                                            );
                                                                                            this.wake_chrome(
                                                                                                cx,
                                                                                            );
                                                                                            cx.stop_propagation();
                                                                                        },
                                                                                    ),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .relative()
                                                                                        .w_full()
                                                                                        .h(px(4.0))
                                                                                        .rounded(px(
                                                                                            2.0,
                                                                                        ))
                                                                                        .bg(rgba(
                                                                                            0xFFFF_FF26,
                                                                                        ))
                                                                                        .child(
                                                                                            div()
                                                                                                .h_full()
                                                                                                .w(gpui::relative(
                                                                                                    vol_ratio,
                                                                                                ))
                                                                                                .rounded(
                                                                                                    px(2.0),
                                                                                                )
                                                                                                .bg(rgb(
                                                                                                    ACCENT_AMBER,
                                                                                                )),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .id("m-queue-btn")
                                                                                .cursor_pointer()
                                                                                .w(px(ml.time_col_w))
                                                                                .h(px(26.0))
                                                                                .flex_shrink_0()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_start()
                                                                                .on_mouse_down(
                                                                                    MouseButton::Left,
                                                                                    cx.listener(
                                                                                        |this,
                                                                                         _,
                                                                                         _,
                                                                                         cx| {
                                                                                            this.drawer_tab =
                                                                                                DrawerTab::Queue;
                                                                                            this.toggle_drawer(
                                                                                                cx,
                                                                                            );
                                                                                            cx.stop_propagation();
                                                                                        },
                                                                                    ),
                                                                                )
                                                                                .child(icon(
                                                                                    icons::CHAPTERS,
                                                                                    15.5,
                                                                                    if self
                                                                                        .drawer_open
                                                                                    {
                                                                                        rgb(ACCENT_AMBER)
                                                                                    } else {
                                                                                        rgba(0xFFFF_FFB3)
                                                                                    },
                                                                                )),
                                                                        ),
                                                                )
                                                        }),
                                                ),
                                        ),
                                )
                            }),
                    ),
            )
            // Pure Album-Centric Minimal Stage: 2px whisper-thin bottom amber progress hairline
            .when(focus_t > 0.05, |root| {
                root.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .opacity(focus_t * 0.72)
                        .bg(rgba(0xFFFF_FF14))
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(display_pct))
                                .bg(rgb(ACCENT_AMBER)),
                        ),
                )
            })
            .when(self.drawer_open, |root| root.child(self.render_right_drawer(cx)))
    }

    // =========================================================================
    // Open URL Modal (`打开链接…` — Paste / Edit / Enter to Play)
    // =========================================================================
}
