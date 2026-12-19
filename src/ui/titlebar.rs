use crate::theme;
use gpui::prelude::FluentBuilder;
use gpui::*;

pub const TITLEBAR_HEIGHT: f32 = 34.0;
#[cfg(not(target_os = "macos"))]
const CONTROL_BTN_WIDTH: f32 = 44.0;

pub fn render_titlebar(
    subtitle: Option<(String, bool)>,
    right_actions: Option<AnyElement>,
    window: &Window,
) -> impl IntoElement {
    #[cfg(target_os = "macos")]
    let _ = window;
    #[cfg(not(target_os = "macos"))]
    let is_maximized = window.is_maximized();
    let left_pad = if cfg!(target_os = "macos") { 78.0 } else { 12.0 };
    let actions_pr = if cfg!(target_os = "macos") { 10.0 } else { 4.0 };

    div()
        .id("custom-titlebar")
        .w_full()
        .h(px(TITLEBAR_HEIGHT))
        .flex_shrink_0()
        .bg(theme::c(theme::BG_TITLEBAR))
        .border_b_1()
        .border_color(theme::c(theme::BORDER_SUBTLE))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        // Draggable left + center area
        .child(
            div()
                .id("titlebar-drag-area")
                .flex_1()
                .h_full()
                .pl(px(left_pad))
                .pr(px(12.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(9.0))
                .overflow_hidden()
                .window_control_area(WindowControlArea::Drag)
                .child(equalizer_mark(14.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::c(theme::TEXT_SECONDARY))
                        .child("SMT Level Editor"),
                )
                .when_some(subtitle, |d, (text, dirty)| {
                    d.child(
                        div()
                            .w(px(1.0))
                            .h(px(13.0))
                            .bg(theme::c(theme::BORDER)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(theme::c(theme::BG_PANEL))
                            .border_1()
                            .border_color(theme::c(theme::BORDER_SUBTLE))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_PRIMARY))
                                    .child(text),
                            )
                            .when(dirty, |d| {
                                d.child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded(px(3.0))
                                        .bg(theme::c(theme::WARNING)),
                                )
                            }),
                    )
                }),
        )
        // Non-draggable right actions (Update / Settings / About)
        .when_some(right_actions, |d, actions| {
            d.child(
                div()
                    .h_full()
                    .flex_shrink_0()
                    .pr(px(actions_pr))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(actions),
            )
        })
        // Right-aligned window controls (macOS uses native traffic lights)
        .when(!cfg!(target_os = "macos"), |d| {
            #[cfg(not(target_os = "macos"))]
            {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .h_full()
                        .flex_shrink_0()
                        .child(minimize_button())
                        .child(maximize_button(is_maximized))
                        .child(close_button()),
                )
            }
            #[cfg(target_os = "macos")]
            {
                d
            }
        })
}

pub fn render_dialog_titlebar(title: impl Into<SharedString>, window: &Window) -> impl IntoElement {
    let _ = window;
    let left_pad = if cfg!(target_os = "macos") { 78.0 } else { 12.0 };

    div()
        .id("dialog-titlebar")
        .w_full()
        .h(px(TITLEBAR_HEIGHT))
        .flex_shrink_0()
        .bg(theme::c(theme::BG_TITLEBAR))
        .border_b_1()
        .border_color(theme::c(theme::BORDER_SUBTLE))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .id("dialog-titlebar-drag")
                .flex_1()
                .h_full()
                .pl(px(left_pad))
                .pr(px(12.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .overflow_hidden()
                .window_control_area(WindowControlArea::Drag)
                .child(equalizer_mark(13.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::c(theme::TEXT_SECONDARY))
                        .child(title.into()),
                ),
        )
        .when(!cfg!(target_os = "macos"), |d| {
            #[cfg(not(target_os = "macos"))]
            {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .h_full()
                        .flex_shrink_0()
                        .child(close_button()),
                )
            }
            #[cfg(target_os = "macos")]
            {
                d
            }
        })
}

pub fn equalizer_mark(size_px: f32) -> Div {
    let scale = size_px / 14.0;
    div()
        .w(px(size_px))
        .h(px(size_px))
        .flex()
        .flex_row()
        .items_end()
        .justify_center()
        .gap(px(2.0 * scale))
        .child(
            div()
                .w(px(3.0 * scale))
                .h(px(8.0 * scale))
                .rounded(px(1.0 * scale))
                .bg(theme::c(theme::ACCENT_WAVEFORM)),
        )
        .child(
            div()
                .w(px(3.0 * scale))
                .h(px(13.0 * scale))
                .rounded(px(1.0 * scale))
                .bg(theme::c(theme::ACCENT_PRIMARY)),
        )
        .child(
            div()
                .w(px(3.0 * scale))
                .h(px(10.0 * scale))
                .rounded(px(1.0 * scale))
                .bg(theme::c(theme::ACCENT_NOTE_SELECTED)),
        )
}

#[cfg(not(target_os = "macos"))]
fn minimize_button() -> impl IntoElement {
    let base = div()
        .id("win-btn-min")
        .w(px(CONTROL_BTN_WIDTH))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(theme::c(theme::BG_ELEVATED_HOVER)))
        .active(|s| s.bg(theme::c(theme::BORDER)))
        .window_control_area(WindowControlArea::Min)
        .child(
            canvas(
                |_, _, _| {},
                |bounds, _, window, _| {
                    let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                    let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(px(cx - 5.0), px(cy)),
                            size: size(px(10.0), px(1.25)),
                        },
                        theme::c(theme::TEXT_SECONDARY),
                    ));
                },
            )
            .size_full(),
        );

    #[cfg(not(target_os = "windows"))]
    let base = base.on_click(|_, window, _| window.minimize_window());

    base
}

#[cfg(not(target_os = "macos"))]
fn maximize_button(is_maximized: bool) -> impl IntoElement {
    let base = div()
        .id("win-btn-max")
        .w(px(CONTROL_BTN_WIDTH))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(theme::c(theme::BG_ELEVATED_HOVER)))
        .active(|s| s.bg(theme::c(theme::BORDER)))
        .window_control_area(WindowControlArea::Max)
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                    let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
                    let stroke = theme::c(theme::TEXT_SECONDARY);
                    if is_maximized {
                        // Back square (offset top-right)
                        let mut back = PathBuilder::stroke(px(1.1));
                        back.move_to(point(px(cx - 2.5), px(cy - 3.5)));
                        back.line_to(point(px(cx - 2.5), px(cy - 5.0)));
                        back.line_to(point(px(cx + 5.0), px(cy - 5.0)));
                        back.line_to(point(px(cx + 5.0), px(cy + 2.5)));
                        back.line_to(point(px(cx + 3.5), px(cy + 2.5)));
                        if let Ok(path) = back.build() {
                            window.paint_path(path, stroke);
                        }
                        // Front square
                        window.paint_quad(
                            outline(
                                Bounds {
                                    origin: point(px(cx - 5.0), px(cy - 2.5)),
                                    size: size(px(8.0), px(8.0)),
                                },
                                stroke,
                                BorderStyle::Solid,
                            ),
                        );
                    } else {
                        window.paint_quad(
                            outline(
                                Bounds {
                                    origin: point(px(cx - 5.0), px(cy - 5.0)),
                                    size: size(px(10.0), px(10.0)),
                                },
                                stroke,
                                BorderStyle::Solid,
                            ),
                        );
                    }
                },
            )
            .size_full(),
        );

    #[cfg(not(target_os = "windows"))]
    let base = base.on_click(|_, window, _| window.zoom_window());

    base
}

#[cfg(not(target_os = "macos"))]
fn close_button() -> impl IntoElement {
    let base = div()
        .id("win-btn-close")
        .w(px(CONTROL_BTN_WIDTH))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(theme::c(theme::CLOSE_HOVER)))
        .active(|s| s.bg(theme::c(0xb91c1c)))
        .window_control_area(WindowControlArea::Close)
        .child(
            canvas(
                |_, _, _| {},
                |bounds, _, window, _| {
                    let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                    let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
                    let mut x_path = PathBuilder::stroke(px(1.25));
                    x_path.move_to(point(px(cx - 4.75), px(cy - 4.75)));
                    x_path.line_to(point(px(cx + 4.75), px(cy + 4.75)));
                    x_path.move_to(point(px(cx + 4.75), px(cy - 4.75)));
                    x_path.line_to(point(px(cx - 4.75), px(cy + 4.75)));
                    if let Ok(path) = x_path.build() {
                        window.paint_path(path, theme::c(theme::TEXT_PRIMARY));
                    }
                },
            )
            .size_full(),
        );

    #[cfg(not(target_os = "windows"))]
    let base = base.on_click(|_, window, _| window.remove_window());

    base
}
