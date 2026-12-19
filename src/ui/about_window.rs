use crate::settings::SettingsStore;
use crate::theme;
use crate::ui::store::EditorStore;
use crate::ui::titlebar::{equalizer_mark, render_dialog_titlebar};
use crate::updater::{
    GITHUB_RELEASES_URL, GITHUB_REPO_URL, UpdateState, UpdateStore, app_git_sha, app_target,
    app_version, open_url, version_summary,
};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::sync::atomic::Ordering;

pub fn format_bytes_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

pub fn render_update_card(
    update_store: &Entity<UpdateStore>,
    settings_store: &Entity<SettingsStore>,
    editor_store: &Entity<EditorStore>,
    window: &Window,
    cx: &App,
    id_prefix: &'static str,
) -> Div {
    let state = update_store.read(cx).state.clone();
    let include_prereleases = settings_store.read(cx).settings.include_prereleases;
    let is_dirty = editor_store
        .read(cx)
        .document
        .as_ref()
        .is_some_and(|d| d.dirty);

    let (badge_text, badge_bg, badge_fg) = match &state {
        UpdateState::Idle => (
            "Not checked".to_string(),
            theme::ca(0x64748b22),
            theme::c(theme::TEXT_MUTED),
        ),
        UpdateState::Checking => (
            "Checking...".to_string(),
            theme::ca(0x4f8cff22),
            theme::c(theme::ACCENT_PRIMARY),
        ),
        UpdateState::UpToDate => (
            "Up to date".to_string(),
            theme::ca(0x22c55e22),
            theme::c(theme::SUCCESS),
        ),
        UpdateState::Available(rel) => (
            format!("{} available", rel.tag_name),
            theme::ca(0xf59e0b22),
            theme::c(theme::WARNING),
        ),
        UpdateState::Downloading { .. } => (
            "Downloading...".to_string(),
            theme::ca(0x4f8cff22),
            theme::c(theme::ACCENT_PRIMARY),
        ),
        UpdateState::Installed { .. } => (
            "Ready to restart".to_string(),
            theme::ca(0x22c55e22),
            theme::c(theme::SUCCESS),
        ),
        UpdateState::Error(_) => (
            "Error".to_string(),
            theme::ca(0xef444422),
            theme::c(theme::DANGER),
        ),
    };

    if matches!(state, UpdateState::Downloading { .. }) {
        window.request_animation_frame();
    }

    let update_for_check = update_store.clone();
    let update_for_install = update_store.clone();
    let update_for_restart = update_store.clone();
    let update_for_save_restart = update_store.clone();
    let editor_for_save_restart = editor_store.clone();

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
        // Card header
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(theme::TEXT_PRIMARY))
                                .child("Software Updates"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::c(theme::TEXT_MUTED))
                                .child(format!("v{}", app_version())),
                        ),
                )
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(badge_bg)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(badge_fg)
                        .child(badge_text),
                ),
        )
        // State body
        .child(match state {
            UpdateState::Idle => div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::c(theme::TEXT_MUTED))
                        .child("Check GitHub Releases for newer versions."),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            dialog_btn(
                                SharedString::from(format!("{id_prefix}-upd-releases")),
                                "Releases",
                            )
                            .on_click(|_, _, _| open_url(GITHUB_RELEASES_URL)),
                        )
                        .child(
                            dialog_primary_btn(
                                SharedString::from(format!("{id_prefix}-upd-check")),
                                "Check for Updates",
                            )
                            .on_click(move |_, _, cx| {
                                update_for_check.update(cx, |u, cx| {
                                    u.check_for_updates(include_prereleases, false, cx);
                                });
                            }),
                        ),
                )
                .into_any_element(),
            UpdateState::Checking => div()
                .text_xs()
                .text_color(theme::c(theme::TEXT_SECONDARY))
                .child("Contacting GitHub Releases API...")
                .into_any_element(),
            UpdateState::UpToDate => div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::c(theme::SUCCESS))
                        .child(format!("You are running the latest version (v{}).", app_version())),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            dialog_btn(
                                SharedString::from(format!("{id_prefix}-upd-releases")),
                                "Releases",
                            )
                            .on_click(|_, _, _| open_url(GITHUB_RELEASES_URL)),
                        )
                        .child(
                            dialog_btn(
                                SharedString::from(format!("{id_prefix}-upd-recheck")),
                                "Check Again",
                            )
                            .on_click(move |_, _, cx| {
                                update_for_check.update(cx, |u, cx| {
                                    u.check_for_updates(include_prereleases, false, cx);
                                });
                            }),
                        ),
                )
                .into_any_element(),
            UpdateState::Available(rel) => {
                let has_asset = rel.asset.is_some();
                let asset_meta = rel
                    .asset
                    .as_ref()
                    .map(|a| format!("{} · {}", a.name, format_bytes_mb(a.size)))
                    .unwrap_or_else(|| "No matching binary archive found for this platform.".to_string());
                let notes = {
                    let trimmed = rel.body.trim();
                    if trimmed.is_empty() {
                        "No release notes provided.".to_string()
                    } else if trimmed.len() > 600 {
                        let mut end = 600;
                        while !trimmed.is_char_boundary(end) {
                            end -= 1;
                        }
                        format!("{}…", &trimmed[..end])
                    } else {
                        trimmed.to_string()
                    }
                };
                let html_url = rel.html_url.clone();
                let install_label = format!("Download & Install {}", rel.tag_name);

                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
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
                                    .text_color(theme::c(theme::TEXT_PRIMARY))
                                    .child(rel.name.clone()),
                            )
                            .when(rel.prerelease, |d| {
                                d.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(theme::ca(0xf59e0b22))
                                        .text_xs()
                                        .text_color(theme::c(theme::WARNING))
                                        .child("Pre-release"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id_prefix}-upd-notes")))
                            .w_full()
                            .max_h(px(110.0))
                            .p(px(8.0))
                            .rounded(px(5.0))
                            .bg(theme::c(theme::BG_INPUT))
                            .border_1()
                            .border_color(theme::c(theme::BORDER_SUBTLE))
                            .overflow_y_scroll()
                            .text_xs()
                            .text_color(theme::c(theme::TEXT_SECONDARY))
                            .child(notes),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if has_asset {
                                theme::c(theme::TEXT_MUTED)
                            } else {
                                theme::c(theme::WARNING)
                            })
                            .child(asset_meta),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap(px(6.0))
                            .child(
                                dialog_btn(
                                    SharedString::from(format!("{id_prefix}-upd-open-gh")),
                                    "Open on GitHub",
                                )
                                .on_click(move |_, _, _| open_url(&html_url)),
                            )
                            .when(has_asset, |d| {
                                d.child(
                                    dialog_primary_btn(
                                        SharedString::from(format!("{id_prefix}-upd-install")),
                                        install_label,
                                    )
                                    .on_click(move |_, _, cx| {
                                        update_for_install.update(cx, |u, cx| {
                                            u.install_available(cx);
                                        });
                                    }),
                                )
                            }),
                    )
                    .into_any_element()
            }
            UpdateState::Downloading { release, progress } => {
                let downloaded = progress.downloaded_bytes.load(Ordering::Relaxed);
                let total = progress.total_bytes.load(Ordering::Relaxed);
                let stage = progress.stage_text();
                let frac = if total > 0 {
                    (downloaded as f32 / total as f32).clamp(0.0, 1.0)
                } else {
                    0.35
                };
                let size_text = if total > 0 {
                    format!(
                        "{} / {} ({}%)",
                        format_bytes_mb(downloaded),
                        format_bytes_mb(total),
                        (frac * 100.0).round() as u32
                    )
                } else {
                    format_bytes_mb(downloaded)
                };

                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(theme::c(theme::TEXT_SECONDARY))
                                    .child(format!("Updating to {} — {}", release.tag_name, stage)),
                            )
                            .child(
                                div()
                                    .text_color(theme::c(theme::TEXT_MUTED))
                                    .child(size_text),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(8.0))
                            .rounded(px(4.0))
                            .bg(theme::c(theme::BG_INPUT))
                            .border_1()
                            .border_color(theme::c(theme::BORDER_SUBTLE))
                            .overflow_hidden()
                            .child(
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, _, window, _| {
                                        let w = f32::from(bounds.size.width);
                                        let bar_w = (w * frac).max(8.0).min(w);
                                        window.paint_quad(
                                            fill(
                                                Bounds {
                                                    origin: bounds.origin,
                                                    size: size(px(bar_w), bounds.size.height),
                                                },
                                                theme::c(theme::ACCENT_PRIMARY),
                                            )
                                            .corner_radii(px(3.0)),
                                        );
                                    },
                                )
                                .size_full(),
                            ),
                    )
                    .into_any_element()
            }
            UpdateState::Installed { version, .. } => div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .p(px(10.0))
                        .rounded(px(6.0))
                        .bg(theme::ca(0x22c55e18))
                        .border_1()
                        .border_color(theme::c(theme::SUCCESS))
                        .text_xs()
                        .text_color(theme::c(theme::SUCCESS))
                        .child(format!(
                            "Successfully updated to {version}. Restart the editor to launch the new version."
                        )),
                )
                .when(is_dirty, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(theme::c(theme::WARNING))
                            .child("Warning: your currently open level has unsaved changes."),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(6.0))
                        .when(is_dirty, |d| {
                            d.child(
                                dialog_primary_btn(
                                    SharedString::from(format!("{id_prefix}-upd-save-restart")),
                                    "Save & Restart",
                                )
                                .bg(theme::c(theme::SUCCESS))
                                .text_color(rgb(0x0b1116))
                                .on_click(move |_, _, cx| {
                                    let _ = editor_for_save_restart
                                        .update(cx, |s, cx| s.save_current(cx));
                                    if update_for_save_restart
                                        .read(cx)
                                        .restart_app()
                                        .is_ok()
                                    {
                                        cx.quit();
                                    }
                                }),
                            )
                        })
                        .child(
                            dialog_primary_btn(
                                SharedString::from(format!("{id_prefix}-upd-restart")),
                                "Restart Editor",
                            )
                            .on_click(move |_, _, cx| {
                                if update_for_restart.read(cx).restart_app().is_ok() {
                                    cx.quit();
                                }
                            }),
                        ),
                )
                .into_any_element(),
            UpdateState::Error(msg) => div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .p(px(8.0))
                        .rounded(px(5.0))
                        .bg(theme::ca(0xef444418))
                        .border_1()
                        .border_color(theme::c(theme::DANGER))
                        .text_xs()
                        .text_color(theme::c(theme::DANGER))
                        .child(msg),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(6.0))
                        .child(
                            dialog_btn(
                                SharedString::from(format!("{id_prefix}-upd-releases")),
                                "Releases",
                            )
                            .on_click(|_, _, _| open_url(GITHUB_RELEASES_URL)),
                        )
                        .child(
                            dialog_btn(
                                SharedString::from(format!("{id_prefix}-upd-retry")),
                                "Retry",
                            )
                            .on_click(move |_, _, cx| {
                                update_for_check.update(cx, |u, cx| {
                                    u.check_for_updates(include_prereleases, false, cx);
                                });
                            }),
                        ),
                )
                .into_any_element(),
        })
}

pub struct AboutWindow {
    focus_handle: FocusHandle,
    update_store: Entity<UpdateStore>,
    settings_store: Entity<SettingsStore>,
    editor_store: Entity<EditorStore>,
    copied_feedback: bool,
}

impl Focusable for AboutWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AboutWindow {
    pub fn new(
        update_store: Entity<UpdateStore>,
        settings_store: Entity<SettingsStore>,
        editor_store: Entity<EditorStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&update_store, |_, _, cx| cx.notify()).detach();
        cx.observe(&settings_store, |_, _, cx| cx.notify()).detach();
        cx.observe(&editor_store, |_, _, cx| cx.notify()).detach();

        Self {
            focus_handle: cx.focus_handle(),
            update_store,
            settings_store,
            editor_store,
            copied_feedback: false,
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            window.remove_window();
        }
    }
}

impl Render for AboutWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("about-window-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme::c(theme::BG_APP))
            .border_1()
            .border_color(theme::c(theme::BORDER))
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::on_key_down))
            .child(render_dialog_titlebar("About SMT Level Editor", window))
            .child(
                div()
                    .id("about-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    // Branding card
                    .child(
                        div()
                            .w_full()
                            .p(px(18.0))
                            .rounded(px(8.0))
                            .bg(theme::c(theme::BG_PANEL))
                            .border_1()
                            .border_color(theme::c(theme::BORDER))
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(14.0))
                                    .child(
                                        div()
                                            .w(px(46.0))
                                            .h(px(46.0))
                                            .rounded(px(10.0))
                                            .bg(theme::c(theme::BG_ELEVATED))
                                            .border_1()
                                            .border_color(theme::c(theme::BORDER))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(equalizer_mark(26.0)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_lg()
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(theme::c(theme::TEXT_PRIMARY))
                                                            .child("SMT Level Editor"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(theme::ca(0x4f8cff22))
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(theme::c(theme::ACCENT_PRIMARY))
                                                            .child(format!("v{}", app_version())),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(theme::TEXT_MUTED))
                                                    .child(format!(
                                                        "Commit {} · {}",
                                                        app_git_sha(),
                                                        app_target()
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_SECONDARY))
                                    .child(
                                        "A fast desktop piano-roll level editor for TouchMusic / SMTGame with real-time audio synthesis, waveform preview, and lyrics support.",
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_MUTED))
                                    .child("Built with Rust, GPUI, Symphonia, and CPAL."),
                            ),
                    )
                    // Software Updates card
                    .child(render_update_card(
                        &self.update_store,
                        &self.settings_store,
                        &self.editor_store,
                        window,
                        cx,
                        "about",
                    )),
            )
            // Footer
            .child(
                div()
                    .w_full()
                    .h(px(48.0))
                    .flex_shrink_0()
                    .px(px(20.0))
                    .bg(theme::c(theme::BG_PANEL))
                    .border_t_1()
                    .border_color(theme::c(theme::BORDER))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                dialog_btn("about-github", "GitHub")
                                    .on_click(|_, _, _| open_url(GITHUB_REPO_URL)),
                            )
                            .child(
                                dialog_btn("about-releases", "Releases")
                                    .on_click(|_, _, _| open_url(GITHUB_RELEASES_URL)),
                            )
                            .child(
                                dialog_btn(
                                    "about-copy",
                                    if self.copied_feedback {
                                        "Copied!"
                                    } else {
                                        "Copy Version Info"
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        version_summary(),
                                    ));
                                    this.copied_feedback = true;
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        dialog_btn("about-close", "Close")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
    }
}

pub(crate) fn dialog_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(5.0))
        .bg(theme::c(theme::BG_ELEVATED))
        .hover(|s| s.bg(theme::c(theme::BG_ELEVATED_HOVER)))
        .border_1()
        .border_color(theme::c(theme::BORDER))
        .flex()
        .items_center()
        .text_xs()
        .text_color(theme::c(theme::TEXT_PRIMARY))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn dialog_primary_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px(px(11.0))
        .rounded(px(5.0))
        .bg(theme::c(theme::ACCENT_PRIMARY))
        .hover(|s| s.bg(theme::c(theme::ACCENT_PRIMARY_HOVER)))
        .flex()
        .items_center()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xffffff))
        .cursor_pointer()
        .child(label.into())
}
