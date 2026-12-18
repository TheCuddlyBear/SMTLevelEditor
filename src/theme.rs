use gpui::{Rgba, rgb, rgba};

pub const BG_APP: u32 = 0x0f1117;
pub const BG_TITLEBAR: u32 = 0x0b0d13;
pub const BG_PANEL: u32 = 0x161922;
pub const BG_ELEVATED: u32 = 0x1e222e;
pub const BG_ELEVATED_HOVER: u32 = 0x262b3a;
pub const BG_INPUT: u32 = 0x12151d;
pub const BG_CANVAS: u32 = 0x11141c;
pub const BG_BLACK_KEY_ROW: u32 = 0x131722;
pub const BG_WHITE_KEY_ROW: u32 = 0x171b27;
pub const BG_RULER: u32 = 0x181c28;
pub const BG_WAVEFORM: u32 = 0x121621;

pub const BORDER: u32 = 0x2c3345;
pub const BORDER_SUBTLE: u32 = 0x202636;
pub const BORDER_FOCUS: u32 = 0x4f8cff;

pub const TEXT_PRIMARY: u32 = 0xe8edf7;
pub const TEXT_SECONDARY: u32 = 0xb5bfd4;
pub const TEXT_MUTED: u32 = 0x7a859e;

pub const ACCENT_PRIMARY: u32 = 0x4f8cff;
pub const ACCENT_PRIMARY_HOVER: u32 = 0x679dff;
pub const ACCENT_NOTE: u32 = 0x3b82f6;
pub const ACCENT_NOTE_BORDER: u32 = 0x7fb0ff;
pub const ACCENT_NOTE_SELECTED: u32 = 0xf59e0b;
pub const ACCENT_NOTE_SELECTED_BORDER: u32 = 0xfcd34d;
pub const ACCENT_NOTE_PLAYING: u32 = 0x22c55e;
pub const ACCENT_NOTE_PLAYING_BORDER: u32 = 0xbbf7d0;
pub const ACCENT_PLAYHEAD: u32 = 0xf43f5e;
pub const ACCENT_WAVEFORM: u32 = 0x38bdf8;
pub const ACCENT_ZERO_MARKER: u32 = 0xa855f7;

pub const SUCCESS: u32 = 0x22c55e;
pub const WARNING: u32 = 0xf59e0b;
pub const DANGER: u32 = 0xef4444;
#[cfg(not(target_os = "macos"))]
pub const CLOSE_HOVER: u32 = 0xdc2626;

pub const PIANO_WHITE_KEY: u32 = 0xdbe2ef;
pub const PIANO_WHITE_KEY_ACTIVE: u32 = 0x60a5fa;
pub const PIANO_BLACK_KEY: u32 = 0x1e2433;
pub const PIANO_BLACK_KEY_ACTIVE: u32 = 0x3b82f6;

#[inline]
pub fn c(hex: u32) -> Rgba {
    rgb(hex)
}

#[inline]
pub fn ca(hex_rgba: u32) -> Rgba {
    rgba(hex_rgba)
}
