#[allow(clippy::wildcard_imports)]
use super::*;

impl PlayerView {
    pub(super) fn render_library_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let tab = self.library_tab;
        let q = self.library_query.as_str();
        let q_display = if q.is_empty() {
            lang.tr(
                "输入歌名、歌手、专辑或格式 (FLAC / DSF / CUE) 搜索…",
                "Search tracks, artists, albums, or format (FLAC / DSF / CUE)…",
            )
            .to_string()
        } else {
            format!("{q}▏")
        };
        let queue_len = self.music_queue.len();
        let smart_filter = self.library_smart_filter;
        let hits: Vec<&crate::music_library::LibraryTrack> =
            crate::music_library::search_tracks_filtered(&self.library_tracks, q, smart_filter, 80);
        let albums = crate::music_library::group_albums(&self.library_tracks);
        let folders = self.config.library_folders.clone();

        div()
            .id("library-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(rgba(0x0000_0088))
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
                    .id("library-card")
                    .w(px(580.0))
                    .max_h(px(520.0))
                    .p(px(16.0))
                    .rounded(px(16.0))
                    .bg(rgba(0x0E12_1AF2))
                    .border_1()
                    .border_color(rgba(GLASS_BORDER))
                    .shadow(subtle_shadow())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Header: Title + Add Folder + Rescan
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(icon(icons::MUSIC, 15.0, rgb(ACCENT_AMBER)))
                                    .child(
                                        div()
                                            .font(self.display_font.clone())
                                            .text_size(px(14.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(format!(
                                                "{} ({})",
                                                lang.tr("闪电音乐库", "Lightning Library"),
                                                self.library_tracks.len()
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("lib-add-folder")
                                            .cursor_pointer()
                                            .h(px(26.0))
                                            .px(px(10.0))
                                            .rounded(px(7.0))
                                            .bg(rgba(0xFFB5_4722))
                                            .border_1()
                                            .border_color(rgba(0xFFB5_4755))
                                            .hover(|st| st.bg(rgba(0xFFB5_4738)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(11.5))
                                            .text_color(rgb(ACCENT_AMBER))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    Self::pick_library_folder(
                                                        this.win_handle,
                                                        this.config.lang(),
                                                        cx,
                                                    );
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(lang.tr("+ 添加目录", "+ Add Folder")),
                                    )
                                    .child(
                                        div()
                                            .id("lib-rescan")
                                            .cursor_pointer()
                                            .h(px(26.0))
                                            .px(px(9.0))
                                            .rounded(px(7.0))
                                            .bg(rgba(0xFFFF_FF0C))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(11.5))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.start_library_scan(cx);
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(if self.library_scanning {
                                                lang.tr("扫描中…", "Scanning…")
                                            } else {
                                                lang.tr("刷新", "Rescan")
                                            }),
                                    ),
                            ),
                    )
                    // Active Indexed Folders Strip (transparent status + 1-click remove)
                    .when(!folders.is_empty(), |card| {
                        card.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.0))
                                .children(folders.into_iter().enumerate().map(|(i, f)| {
                                    let short = Path::new(&f)
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or(&f)
                                        .to_string();
                                    div()
                                        .id(("lib-folder-chip", i))
                                        .h(px(22.0))
                                        .px(px(8.0))
                                        .rounded(px(6.0))
                                        .bg(rgba(0xFFFF_FF0C))
                                        .border_1()
                                        .border_color(rgba(0xFFFF_FF14))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(short)
                                        .child(
                                            div()
                                                .id(("lib-folder-del", i))
                                                .cursor_pointer()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|st| st.text_color(rgb(0xF87171)))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.remove_library_folder(i, cx);
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .child("×"),
                                        )
                                })),
                        )
                    })
                    // Search Bar (`Ctrl+K`)
                    .child(
                        div()
                            .w_full()
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(9.0))
                            .bg(rgba(0x0608_0DFF))
                            .border_1()
                            .border_color(rgba(0xFFB5_4755))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(if q.is_empty() {
                                        rgb(TEXT_MUTED)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .truncate()
                                    .child(q_display),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Ctrl+K"),
                            ),
                    )
                    // Tabs: Tracks / Albums / Up Next Queue
                    .child(
                        div().flex().items_center().gap(px(6.0)).children(
                            [
                                (LibraryTab::Tracks, lang.tr("全部歌曲", "Tracks").to_string()),
                                (
                                    LibraryTab::Albums,
                                    format!("{} ({})", lang.tr("专辑", "Albums"), albums.len()),
                                ),
                                (
                                    LibraryTab::Queue,
                                    format!("{} ({queue_len})", lang.tr("待播队列", "Queue")),
                                ),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(idx, (t_val, lbl))| {
                                let active = tab == t_val;
                                div()
                                    .id(("lib-tab", idx))
                                    .cursor_pointer()
                                    .h(px(26.0))
                                    .px(px(11.0))
                                    .rounded(px(7.0))
                                    .bg(if active {
                                        rgba(0xFFFF_FF1E)
                                    } else {
                                        rgba(0xFFFF_FF08)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgba(0xFFB5_4766)
                                    } else {
                                        rgba(0x0000_0000)
                                    })
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.5))
                                    .text_color(if active {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.library_tab = t_val;
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(lbl)
                            }),
                        )
                        .child(div().flex_1())
                        .children(
                            [
                                (
                                    crate::music_library::LibrarySmartFilter::All,
                                    lang.tr("全部", "All"),
                                ),
                                (
                                    crate::music_library::LibrarySmartFilter::Lossless,
                                    lang.tr("无损", "Lossless"),
                                ),
                                (crate::music_library::LibrarySmartFilter::Dsd, "DSD"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (flt, lbl))| {
                                let active = smart_filter == flt;
                                div()
                                    .id(("lib-smart-flt", i))
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(if active {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgba(0xFFFF_FF08)
                                    })
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.5))
                                    .text_color(if active {
                                        rgb(ACCENT_INK)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.library_smart_filter = flt;
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(lbl)
                            }),
                        ),
                    )
                    // Body List
                    .child(
                        div()
                            .id("lib-scroll-body")
                            .w_full()
                            .h(px(330.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .when(tab == LibraryTab::Tracks, |list| {
                                if hits.is_empty() {
                                    list.child(
                                        div()
                                            .py(px(40.0))
                                            .text_center()
                                            .text_size(px(12.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(lang.tr(
                                                "点击右上角「+ 添加目录」扫描你的本地或 NAS 音乐文件夹",
                                                "Click '+ Add Folder' above to index your local or NAS music",
                                            )),
                                    )
                                } else {
                                    list.children(hits.into_iter().enumerate().map(|(i, tr)| {
                                        let play_path = tr.path.clone();
                                        let queue_path = tr.path.clone();
                                        let q_title = tr.title.clone();
                                        let sub = if tr.artist.is_empty() {
                                            format!("{} · {}", tr.album, tr.ext)
                                        } else {
                                            format!("{} · {} · {}", tr.artist, tr.album, tr.ext)
                                        };
                                        div()
                                            .id(("lib-tr", i))
                                            .w_full()
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .bg(rgba(0xFFFF_FF05))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .id(("lib-tr-play", i))
                                                    .cursor_pointer()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(1.5))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.active_popover =
                                                                ActivePopover::None;
                                                            this.open_media_path(
                                                                &play_path, false, true, cx,
                                                            );
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .truncate()
                                                            .child(tr.title.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .truncate()
                                                            .child(sub),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(("lib-tr-q", i))
                                                    .cursor_pointer()
                                                    .h(px(22.0))
                                                    .px(px(8.0))
                                                    .rounded(px(5.0))
                                                    .bg(rgba(0xFFFF_FF0C))
                                                    .hover(|st| st.bg(rgba(0xFFB5_4733)))
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.enqueue_play_next(
                                                                queue_path.clone(),
                                                                &q_title,
                                                                cx,
                                                            );
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(lang.tr("+ 下一首", "+ Next")),
                                            )
                                    }))
                                }
                            })
                            .when(tab == LibraryTab::Albums, |list| {
                                list.children(albums.into_iter().enumerate().map(|(i, alb)| {
                                    let p = alb.first_track_path;
                                    div()
                                        .id(("lib-alb", i))
                                        .cursor_pointer()
                                        .w_full()
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(0xFFFF_FF05))
                                        .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.active_popover = ActivePopover::None;
                                                this.open_media_path(&p, false, true, cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .truncate()
                                                .child(alb.name),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(ACCENT_AMBER))
                                                .child(format!(
                                                    "{} {}",
                                                    alb.track_count,
                                                    lang.tr("首", "tracks")
                                                )),
                                        )
                                }))
                            })
                            .when(tab == LibraryTab::Queue, |list| {
                                if self.music_queue.is_empty() {
                                    list.child(
                                        div()
                                            .py(px(40.0))
                                            .text_center()
                                            .text_size(px(12.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(lang.tr(
                                                "待播队列为空，可在曲库点击「+ 下一首」插队无缝播放",
                                                "Queue is empty — click '+ Next' on any track for gapless playback",
                                            )),
                                    )
                                } else {
                                    list.children(self.music_queue.iter().enumerate().map(
                                        |(i, qp)| {
                                            let name = Path::new(qp)
                                                .file_stem()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or(qp)
                                                .to_string();
                                            div()
                                                .id(("lib-q-row", i))
                                                .w_full()
                                                .px(px(10.0))
                                                .py(px(7.0))
                                                .rounded(px(8.0))
                                                .bg(rgba(0xFFFF_FF06))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .truncate()
                                                        .child(format!("{}. {name}", i + 1)),
                                                )
                                                .child(
                                                    div()
                                                        .id(("lib-q-rm", i))
                                                        .cursor_pointer()
                                                        .px(px(7.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .bg(rgba(0xFFFF_FF0C))
                                                        .hover(|st| st.bg(rgba(0xFF44_4433)))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                let _ = this.music_queue.remove(i);
                                                                this.refresh_gapless_next();
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(lang.tr("移除", "Remove")),
                                                )
                                        },
                                    ))
                                }
                            }),
                    ),
            )
    }
}
