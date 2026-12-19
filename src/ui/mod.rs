pub mod about_window;
pub mod app;
pub mod inspector;
pub mod midi_import_window;
pub mod piano_roll;
pub mod project_manager;
pub mod settings_window;
pub mod store;
pub mod text_input;
pub mod titlebar;

pub const APP_ID: &str = "smt-level-editor";
pub const APP_IDENTIFIER: &str = "io.github.thecuddlybear.smt-level-editor";
pub const APP_DISPLAY_NAME: &str = "SMT Level Editor";

#[cfg(target_os = "linux")]
pub fn app_window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    use std::sync::{Arc, OnceLock};

    static ICON: OnceLock<Option<Arc<image::RgbaImage>>> = OnceLock::new();
    ICON.get_or_init(|| {
        const ICON_BYTES: &[u8] = include_bytes!("../../assets/icon-128.png");
        image::load_from_memory_with_format(ICON_BYTES, image::ImageFormat::Png)
            .ok()
            .map(|img| Arc::new(img.into_rgba8()))
    })
    .clone()
}

pub fn apply_window_identity(options: &mut gpui::WindowOptions) {
    options.app_id = Some(APP_ID.to_string());
    #[cfg(target_os = "linux")]
    {
        options.icon = app_window_icon();
    }
}
