use crate::level::SnapDivision;
use crate::projects::{default_levels_dir, reveal_in_explorer};
use crate::settings::{SettingsStore, settings_file_path};
use crate::theme;
use crate::ui::about_window::{dialog_btn, render_update_card};
use crate::ui::store::EditorStore;
use crate::ui::titlebar::render_dialog_titlebar;
use crate::updater::UpdateStore;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Audio,
    Editor,
    Updates,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VolumeSlider {
    Master,
    Song,
    Notes,
    Metronome,
    Preview,
}

impl VolumeSlider {
    fn max_gain(self) -> f32 {
        match self {
            VolumeSlider::Master | VolumeSlider::Preview => 1.5,
            VolumeSlider::Song | VolumeSlider::Notes | VolumeSlider::Metronome => 1.25,
        }
    }

    fn accent_color(self) -> u32 {
        match self {
            VolumeSlider::Master => theme::ACCENT_PRIMARY,
            VolumeSlider::Song => theme::ACCENT_WAVEFORM,
            VolumeSlider::Notes => theme::ACCENT_NOTE,
            VolumeSlider::Metronome => theme::ACCENT_ZERO_MARKER,
            VolumeSlider::Preview => theme::ACCENT_NOTE_SELECTED,
        }
    }
}

pub struct SettingsWindow {
    focus_handle: FocusHandle,
    tab: SettingsTab,
    settings_store: Entity<SettingsStore>,
    editor_store: Entity<EditorStore>,
    update_store: Entity<UpdateStore>,
    dragging_slider: Option<VolumeSlider>,
    master_bounds: Rc<Cell<Bounds<Pixels>>>,
    song_bounds: Rc<Cell<Bounds<Pixels>>>,
    notes_bounds: Rc<Cell<Bounds<Pixels>>>,
    metro_bounds: Rc<Cell<Bounds<Pixels>>>,
    preview_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Focusable for SettingsWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsWindow {
    pub fn new(
        settings_store: Entity<SettingsStore>,
        editor_store: Entity<EditorStore>,
        update_store: Entity<UpdateStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&settings_store, |_, _, cx| cx.notify()).detach();
        cx.observe(&editor_store, |_, _, cx| cx.notify()).detach();
        cx.observe(&update_store, |_, _, cx| cx.notify()).detach();

        Self {
            focus_handle: cx.focus_handle(),
            tab: SettingsTab::Audio,
            settings_store,
            editor_store,
            update_store,
            dragging_slider: None,
            master_bounds: Rc::new(Cell::new(Bounds::default())),
            song_bounds: Rc::new(Cell::new(Bounds::default())),
            notes_bounds: Rc::new(Cell::new(Bounds::default())),
            metro_bounds: Rc::new(Cell::new(Bounds::default())),
            preview_bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }

    fn slider_bounds(&self, slider: VolumeSlider) -> &Rc<Cell<Bounds<Pixels>>> {
        match slider {
            VolumeSlider::Master => &self.master_bounds,
            VolumeSlider::Song => &self.song_bounds,
            VolumeSlider::Notes => &self.notes_bounds,
            VolumeSlider::Metronome => &self.metro_bounds,
            VolumeSlider::Preview => &self.preview_bounds,
        }
    }

    fn update_slider_from_x(&mut self, slider: VolumeSlider, win_x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.slider_bounds(slider).get();
        let w = f32::from(bounds.size.width).max(1.0);
        let frac = (f32::from(win_x - bounds.origin.x) / w).clamp(0.0, 1.0);
        let gain = frac * slider.max_gain();
        self.settings_store.update(cx, |s, cx| {
            s.update_live(cx, |cfg| match slider {
                VolumeSlider::Master => cfg.master_volume = gain,
                VolumeSlider::Song => cfg.song_volume = gain,
                VolumeSlider::Notes => cfg.notes_volume = gain,
                VolumeSlider::Metronome => cfg.metronome_volume = gain,
                VolumeSlider::Preview => cfg.preview_volume = gain,
            });
        });
    }

    fn browse_default_levels_dir(&mut self, cx: &mut Context<Self>) {
        let current = self
            .settings_store
            .read(cx)
            .settings
            .default_levels_dir
            .clone()
            .unwrap_or_else(default_levels_dir);
        let task = cx.background_executor().spawn(async move {
            rfd::FileDialog::new()
                .set_title("Select Default Levels Folder")
                .set_directory(&current)
                .pick_folder()
        });
        cx.spawn(async move |this, cx| {
            if let Some(folder) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.settings_store
                        .update(cx, |s, cx| s.set_levels_dir(Some(folder), cx));
                });
            }
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            window.remove_window();
        }
    }

    fn render_sidebar_tab(
        &self,
        id: &'static str,
        label: &'static str,
        tab: SettingsTab,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.tab == tab;
        div()
            .id(id)
            .w_full()
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .bg(if active {
                theme::c(theme::ACCENT_PRIMARY)
            } else {
                rgba(0x00000000)
            })
            .hover(|s| {
                if active {
                    s.bg(theme::c(theme::ACCENT_PRIMARY_HOVER))
                } else {
                    s.bg(theme::c(theme::BG_ELEVATED_HOVER))
                }
            })
            .flex()
            .items_center()
            .text_xs()
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(if active {
                rgb(0xffffff)
            } else {
                theme::c(theme::TEXT_SECONDARY)
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                cx.notify();
            }))
            .child(label)
    }

    fn render_volume_slider(
        &self,
        id: &'static str,
        label: &'static str,
        slider: VolumeSlider,
        value: f32,
        muted: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let max_gain = slider.max_gain();
        let pct = (value / max_gain).clamp(0.0, 1.0);
        let unity_frac = (1.0 / max_gain).clamp(0.0, 1.0);
        let fill_color = if muted {
            theme::c(theme::TEXT_MUTED)
        } else {
            theme::c(slider.accent_color())
        };
        let bounds_cell = Rc::clone(self.slider_bounds(slider));
        let readout = if muted {
            "Muted".to_string()
        } else {
            format!("{}%", (value * 100.0).round() as u32)
        };

        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(theme::TEXT_SECONDARY))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if muted {
                                theme::c(theme::WARNING)
                            } else {
                                theme::c(theme::TEXT_PRIMARY)
                            })
                            .child(readout),
                    ),
            )
            .child(
                div()
                    .id(id)
                    .w_full()
                    .h(px(20.0))
                    .rounded(px(5.0))
                    .bg(theme::c(theme::BG_INPUT))
                    .border_1()
                    .border_color(theme::c(theme::BORDER))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.dragging_slider = Some(slider);
                            this.update_slider_from_x(slider, event.position.x, cx);
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                bounds_cell.set(bounds);
                            },
                            move |bounds, _, window, _| {
                                let inner_w = (f32::from(bounds.size.width) - 4.0).max(0.0);
                                let fill_w = inner_w * pct;
                                if fill_w > 0.5 {
                                    window.paint_quad(
                                        fill(
                                            Bounds {
                                                origin: point(
                                                    bounds.origin.x + px(2.0),
                                                    bounds.origin.y + px(3.0),
                                                ),
                                                size: size(
                                                    px(fill_w),
                                                    bounds.size.height - px(6.0),
                                                ),
                                            },
                                            fill_color,
                                        )
                                        .corner_radii(px(3.0)),
                                    );
                                }
                                // 100% unity gain tick mark
                                let tick_x =
                                    f32::from(bounds.origin.x) + 2.0 + inner_w * unity_frac;
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(tick_x), bounds.origin.y + px(1.0)),
                                        size: size(px(1.0), bounds.size.height - px(2.0)),
                                    },
                                    theme::ca(0xffffff55),
                                ));
                            },
                        )
                        .size_full(),
                    ),
            )
    }

    fn render_audio_tab(&self, cx: &mut Context<Self>) -> Div {
        let cfg = self.settings_store.read(cx).settings.clone();
        let has_device = self.settings_store.read(cx).audio.has_device();
        let audio_for_test = self.settings_store.read(cx).audio.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            // Master volume card
            .child(
                section_card("Overall / Master Volume")
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_MUTED))
                                    .child("Scales song, synthesized notes, metronome, and preview tones (100% tick mark)."),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        toggle_pill(
                                            "set-master-mute",
                                            if cfg.master_muted { "Muted" } else { "Mute" },
                                            cfg.master_muted,
                                            theme::DANGER,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings_store.update(cx, |s, cx| {
                                                s.update_and_save(cx, |c| {
                                                    c.master_muted = !c.master_muted;
                                                });
                                            });
                                        })),
                                    )
                                    .child(
                                        dialog_btn("set-test-tone", "Test Tone").on_click(
                                            move |_, _, _| {
                                                audio_for_test.trigger_preview_always(72);
                                            },
                                        ),
                                    ),
                            ),
                    )
                    .child(self.render_volume_slider(
                        "set-slider-master",
                        "Master Gain",
                        VolumeSlider::Master,
                        cfg.master_volume,
                        cfg.master_muted,
                        cx,
                    )),
            )
            // Channel Mixers card
            .child(
                section_card("Channel Mixers")
                    .child(self.render_volume_slider(
                        "set-slider-song",
                        "Song Volume",
                        VolumeSlider::Song,
                        cfg.song_volume,
                        false,
                        cx,
                    ))
                    .child(self.render_volume_slider(
                        "set-slider-notes",
                        "Synthesized Notes Volume",
                        VolumeSlider::Notes,
                        cfg.notes_volume,
                        false,
                        cx,
                    ))
                    .child(self.render_volume_slider(
                        "set-slider-metro",
                        "Metronome Click Volume",
                        VolumeSlider::Metronome,
                        cfg.metronome_volume,
                        false,
                        cx,
                    ))
                    .child(self.render_volume_slider(
                        "set-slider-preview",
                        "Note Preview Volume",
                        VolumeSlider::Preview,
                        cfg.preview_volume,
                        false,
                        cx,
                    )),
            )
            // Audition toggle card
            .child(
                section_card("Playback & Audition")
                    .child(render_toggle_row(
                        "set-audition",
                        "Audition notes on edit",
                        "Play a preview tone when placing, selecting, or transposing notes.",
                        cfg.audition_on_edit,
                        cx.listener(|this, _, _, cx| {
                            this.settings_store.update(cx, |s, cx| {
                                s.update_and_save(cx, |c| {
                                    c.audition_on_edit = !c.audition_on_edit;
                                });
                            });
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .pt(px(6.0))
                            .border_t_1()
                            .border_color(theme::c(theme::BORDER_SUBTLE))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_SECONDARY))
                                    .child("Audio Output Status"),
                            )
                            .child(
                                div()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(if has_device {
                                        theme::ca(0x22c55e22)
                                    } else {
                                        theme::ca(0xf59e0b22)
                                    })
                                    .text_xs()
                                    .text_color(if has_device {
                                        theme::c(theme::SUCCESS)
                                    } else {
                                        theme::c(theme::WARNING)
                                    })
                                    .child(if has_device {
                                        "Audio output active"
                                    } else {
                                        "No audio device (virtual clock)"
                                    }),
                            ),
                    ),
            )
    }

    fn render_editor_tab(&self, cx: &mut Context<Self>) -> Div {
        let cfg = self.settings_store.read(cx).settings.clone();
        let active_dir_label = cfg
            .default_levels_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| format!("Default ({})", default_levels_dir().display()));
        let folder_to_open = cfg
            .default_levels_dir
            .clone()
            .unwrap_or_else(default_levels_dir);
        let has_custom_dir = cfg.default_levels_dir.is_some();
        let settings_path = settings_file_path();
        let settings_path_label = settings_path.display().to_string();

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            // Default snap grid
            .child(
                section_card("Default Snap Grid")
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(theme::TEXT_MUTED))
                            .child("Grid division selected on startup and applied immediately."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(4.0))
                            .children(SnapDivision::ALL.iter().enumerate().map(|(i, &div_opt)| {
                                let active = cfg.default_snap == div_opt;
                                toggle_pill(
                                    ("set-snap", i),
                                    div_opt.label(),
                                    active,
                                    theme::ACCENT_PRIMARY,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.settings_store.update(cx, |s, cx| {
                                        s.update_and_save(cx, |c| {
                                            c.default_snap = div_opt;
                                        });
                                    });
                                    this.editor_store.update(cx, |e, cx| {
                                        e.snap = div_opt;
                                        cx.notify();
                                    });
                                }))
                            })),
                    ),
            )
            // View & Playback defaults
            .child(
                section_card("View & Playback Defaults")
                    .child(render_toggle_row(
                        "set-wave",
                        "Show waveform track",
                        "Display the decoded audio waveform lane above the piano roll.",
                        cfg.show_waveform,
                        cx.listener(|this, _, _, cx| {
                            let next = !this.settings_store.read(cx).settings.show_waveform;
                            this.settings_store.update(cx, |s, cx| {
                                s.update_and_save(cx, |c| c.show_waveform = next);
                            });
                            this.editor_store.update(cx, |e, cx| {
                                e.show_waveform = next;
                                cx.notify();
                            });
                        }),
                    ))
                    .child(render_toggle_row(
                        "set-insp",
                        "Show inspector panel",
                        "Keep the right-side metadata and note inspector visible.",
                        cfg.show_inspector,
                        cx.listener(|this, _, _, cx| {
                            let next = !this.settings_store.read(cx).settings.show_inspector;
                            this.settings_store.update(cx, |s, cx| {
                                s.update_and_save(cx, |c| c.show_inspector = next);
                            });
                            this.editor_store.update(cx, |e, cx| {
                                e.show_inspector = next;
                                cx.notify();
                            });
                        }),
                    ))
                    .child(render_toggle_row(
                        "set-follow",
                        "Follow playhead during playback",
                        "Auto-scroll the piano roll to keep the playhead in view.",
                        cfg.follow_playhead,
                        cx.listener(|this, _, _, cx| {
                            let next = !this.settings_store.read(cx).settings.follow_playhead;
                            this.settings_store.update(cx, |s, cx| {
                                s.update_and_save(cx, |c| c.follow_playhead = next);
                            });
                            this.editor_store.update(cx, |e, cx| {
                                e.follow_playhead = next;
                                cx.notify();
                            });
                        }),
                    )),
            )
            // Library & storage
            .child(
                section_card("Default Levels Folder")
                    .child(
                        div()
                            .p(px(8.0))
                            .rounded(px(5.0))
                            .bg(theme::c(theme::BG_INPUT))
                            .border_1()
                            .border_color(theme::c(theme::BORDER_SUBTLE))
                            .text_xs()
                            .text_color(theme::c(theme::TEXT_SECONDARY))
                            .child(active_dir_label),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                dialog_btn("set-dir-browse", "Browse...").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.browse_default_levels_dir(cx);
                                    },
                                )),
                            )
                            .child(
                                dialog_btn("set-dir-open", "Open Folder").on_click(
                                    move |_, _, _| {
                                        reveal_in_explorer(&folder_to_open);
                                    },
                                ),
                            )
                            .when(has_custom_dir, |d| {
                                d.child(dialog_btn("set-dir-reset", "Reset").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.settings_store
                                            .update(cx, |s, cx| s.set_levels_dir(None, cx));
                                    }),
                                ))
                            }),
                    ),
            )
            .child(
                section_card("Settings Storage").child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .text_xs()
                                .text_color(theme::c(theme::TEXT_MUTED))
                                .child(settings_path_label),
                        )
                        .child(
                            dialog_btn("set-reveal-file", "Reveal File").on_click(
                                move |_, _, _| {
                                    reveal_in_explorer(&settings_path);
                                },
                            ),
                        ),
                ),
            )
    }

    fn render_updates_tab(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let cfg = self.settings_store.read(cx).settings.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                section_card("Update Preferences")
                    .child(render_toggle_row(
                        "set-upd-startup",
                        "Check for updates on startup",
                        "Quietly check GitHub Releases when launching SMT Level Editor.",
                        cfg.check_updates_on_startup,
                        cx.listener(|this, _, _, cx| {
                            this.settings_store.update(cx, |s, cx| {
                                s.update_and_save(cx, |c| {
                                    c.check_updates_on_startup = !c.check_updates_on_startup;
                                });
                            });
                        }),
                    ))
                    .child(render_toggle_row(
                        "set-upd-pre",
                        "Include pre-release builds",
                        "Opt into beta, alpha, and release-candidate tags.",
                        cfg.include_prereleases,
                        cx.listener(|this, _, _, cx| {
                            this.settings_store.update(cx, |s, cx| {
                                s.update_and_save(cx, |c| {
                                    c.include_prereleases = !c.include_prereleases;
                                });
                            });
                        }),
                    )),
            )
            .child(render_update_card(
                &self.update_store,
                &self.settings_store,
                &self.editor_store,
                window,
                cx,
                "settings",
            ))
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let save_err = self.settings_store.read(cx).last_save_error.clone();

        div()
            .id("settings-window-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme::c(theme::BG_APP))
            .border_1()
            .border_color(theme::c(theme::BORDER))
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(slider) = this.dragging_slider {
                    this.update_slider_from_x(slider, event.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_slider.take().is_some() {
                        this.settings_store.update(cx, |s, cx| s.save_now(cx));
                    }
                }),
            )
            .child(render_dialog_titlebar("Settings", window))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    // Sidebar
                    .child(
                        div()
                            .w(px(152.0))
                            .h_full()
                            .flex_shrink_0()
                            .p(px(12.0))
                            .bg(theme::c(theme::BG_PANEL))
                            .border_r_1()
                            .border_color(theme::c(theme::BORDER))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(self.render_sidebar_tab(
                                        "set-tab-audio",
                                        "Audio",
                                        SettingsTab::Audio,
                                        cx,
                                    ))
                                    .child(self.render_sidebar_tab(
                                        "set-tab-editor",
                                        "Editor",
                                        SettingsTab::Editor,
                                        cx,
                                    ))
                                    .child(self.render_sidebar_tab(
                                        "set-tab-updates",
                                        "Updates",
                                        SettingsTab::Updates,
                                        cx,
                                    )),
                            )
                            .child(
                                dialog_btn("set-reset-all", "Reset Defaults")
                                    .w_full()
                                    .justify_center()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_store
                                            .update(cx, |s, cx| s.reset_defaults(cx));
                                        let defaults = this.settings_store.read(cx).settings.clone();
                                        this.editor_store.update(cx, |e, cx| {
                                            e.snap = defaults.default_snap;
                                            e.show_waveform = defaults.show_waveform;
                                            e.show_inspector = defaults.show_inspector;
                                            e.follow_playhead = defaults.follow_playhead;
                                            cx.notify();
                                        });
                                    })),
                            ),
                    )
                    // Main content
                    .child(
                        div()
                            .id("settings-content")
                            .flex_1()
                            .h_full()
                            .overflow_y_scroll()
                            .p(px(18.0))
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .when_some(save_err, |d, err| {
                                d.child(
                                    div()
                                        .p(px(8.0))
                                        .rounded(px(5.0))
                                        .bg(theme::ca(0xef444418))
                                        .border_1()
                                        .border_color(theme::c(theme::DANGER))
                                        .text_xs()
                                        .text_color(theme::c(theme::DANGER))
                                        .child(format!("Could not save settings: {err}")),
                                )
                            })
                            .child(match self.tab {
                                SettingsTab::Audio => self.render_audio_tab(cx),
                                SettingsTab::Editor => self.render_editor_tab(cx),
                                SettingsTab::Updates => self.render_updates_tab(window, cx),
                            }),
                    ),
            )
    }
}

fn section_card(title: &'static str) -> Div {
    div()
        .w_full()
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(theme::c(theme::BG_PANEL))
        .border_1()
        .border_color(theme::c(theme::BORDER))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::c(theme::TEXT_PRIMARY))
                .child(title),
        )
}

fn toggle_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    active_hex: u32,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(5.0))
        .bg(if active {
            theme::c(active_hex)
        } else {
            theme::c(theme::BG_ELEVATED)
        })
        .hover(|s| {
            if active {
                s.opacity(0.9)
            } else {
                s.bg(theme::c(theme::BG_ELEVATED_HOVER))
            }
        })
        .border_1()
        .border_color(if active {
            theme::c(active_hex)
        } else {
            theme::c(theme::BORDER)
        })
        .flex()
        .items_center()
        .text_xs()
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active {
            rgb(0xffffff)
        } else {
            theme::c(theme::TEXT_SECONDARY)
        })
        .cursor_pointer()
        .child(label.into())
}

fn render_toggle_row(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::c(theme::TEXT_PRIMARY))
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::c(theme::TEXT_MUTED))
                        .child(description),
                ),
        )
        .child(
            toggle_pill(
                id,
                if enabled { "On" } else { "Off" },
                enabled,
                theme::ACCENT_PRIMARY,
            )
            .on_click(on_click),
        )
}
