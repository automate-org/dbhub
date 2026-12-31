use gpui::{Hsla, Rgba, rgb, rgba};

use crate::db::Engine;

pub const UI_FONT: &str = "Noto Sans";
pub const MONO_FONT: &str = "Noto Sans Mono";

pub fn bg() -> Rgba {
    rgb(0x0f1117)
}

pub fn sidebar_bg() -> Rgba {
    rgb(0x121622)
}

pub fn panel() -> Rgba {
    rgb(0x181c29)
}

pub fn panel_alt() -> Rgba {
    rgb(0x1f2435)
}

pub fn panel_hover() -> Rgba {
    rgb(0x262c40)
}

pub fn border() -> Rgba {
    rgb(0x2a3045)
}

pub fn border_strong() -> Rgba {
    rgb(0x3d4764)
}

pub fn grid_line() -> Rgba {
    rgb(0x1f2433)
}

pub fn text() -> Rgba {
    rgb(0xdde1ee)
}

pub fn muted() -> Rgba {
    rgb(0x929bb4)
}

pub fn faint() -> Rgba {
    rgb(0x626b84)
}

pub fn accent() -> Rgba {
    rgb(0x5b8cff)
}

pub fn accent_hover() -> Rgba {
    rgb(0x6f9bff)
}

pub fn cursor() -> Rgba {
    rgb(0x8fb0ff)
}

pub fn selection() -> Rgba {
    rgba(0x3b6ef540)
}

pub fn success() -> Rgba {
    rgb(0x3fbf82)
}

pub fn warning() -> Rgba {
    rgb(0xe3ac52)
}

pub fn danger() -> Rgba {
    rgb(0xf26d6d)
}

pub fn number_color() -> Rgba {
    rgb(0x7fc8ff)
}

pub fn bool_color() -> Rgba {
    rgb(0xc792ea)
}

pub fn null_color() -> Rgba {
    rgb(0x6d7690)
}

pub fn temporal_color() -> Rgba {
    rgb(0x9ad67d)
}

pub fn json_color() -> Rgba {
    rgb(0xe0c07a)
}

pub fn binary_color() -> Rgba {
    rgb(0xb18cff)
}

pub fn sqlite_color() -> Rgba {
    rgb(0x4fb3a6)
}

pub fn postgres_color() -> Rgba {
    rgb(0x5b8cff)
}

pub fn mysql_color() -> Rgba {
    rgb(0xe08a3c)
}

pub fn redis_color() -> Rgba {
    rgb(0xe05252)
}

pub fn engine_color(engine: Engine) -> Rgba {
    match engine {
        Engine::Sqlite => sqlite_color(),
        Engine::Postgres => postgres_color(),
        Engine::MySql => mysql_color(),
        Engine::Redis => redis_color(),
    }
}

pub fn tint(color: Rgba, alpha: f32) -> Hsla {
    Hsla::from(color).opacity(alpha)
}
