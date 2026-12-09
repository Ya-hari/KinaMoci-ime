//! KinaMoci の色(きな粉色の背景と、小豆色の強調)と、窓の共通の指定。値は、Slint 版の `ui/theme.slint` のライト。

use gpui_kit::component::theme::Theme;
use gpui_kit::*;

fn solid(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn tint(hex_with_alpha: u32) -> Hsla {
    rgba(hex_with_alpha).into()
}

pub fn sidebar() -> Hsla {
    solid(0xF3EDE4)
}
pub fn main() -> Hsla {
    solid(0xFBF8F3)
}
pub fn face() -> Hsla {
    solid(0xFFFFFF)
}
pub fn border() -> Hsla {
    solid(0xE3DACD)
}
pub fn text() -> Hsla {
    solid(0x1F1A18)
}
pub fn text_sub() -> Hsla {
    solid(0x5C5550)
}
pub fn hover() -> Hsla {
    tint(0x00000008)
}
pub fn field() -> Hsla {
    tint(0x0000000A)
}
pub fn nav_selected() -> Hsla {
    tint(0xFFFFFFBF)
}
pub fn accent() -> Hsla {
    solid(0x8A3B3B)
}
fn accent_dark() -> Hsla {
    solid(0x753232)
}
pub fn ok() -> Hsla {
    solid(0x3F7A3A)
}
pub fn caution() -> Hsla {
    solid(0xB07A1A)
}
pub fn bad() -> Hsla {
    solid(0xB3372F)
}
pub fn idle() -> Hsla {
    solid(0x9A9086)
}

/// gpui-component の部品の色を、KinaMoci の色にする。`gpui_kit::init` のあとに呼ぶ。
pub fn apply(cx: &mut App) {
    Theme::update(cx, |theme| {
        if cfg!(windows) {
            theme.font_family = "Yu Gothic UI".into();
        }
        theme.font_size = px(14.);
        theme.radius = px(6.);
        let c = &mut theme.colors;
        c.background = main();
        c.foreground = text();
        c.muted = sidebar();
        c.muted_foreground = text_sub();
        c.border = border();
        c.input = border();
        c.ring = accent();
        c.caret = text();
        c.selection = tint(0x8A3B3B40);
        c.progress_bar = accent();
        c.primary = accent();
        c.primary_hover = accent_dark();
        c.primary_active = accent_dark();
        c.primary_foreground = face();
        c.button_primary = accent();
        c.button_primary_hover = accent_dark();
        c.button_primary_active = accent_dark();
        c.button_primary_foreground = face();
        c.secondary = sidebar();
        c.secondary_hover = border();
        c.secondary_active = border();
        c.secondary_foreground = text();
        c.button = sidebar();
        c.button_hover = border();
        c.button_active = border();
        c.button_foreground = text();
    });
}

pub fn window_options(
    title: &'static str,
    preferred: Size<Pixels>,
    minimum: Size<Pixels>,
    cx: &App,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, preferred, cx)),
        window_min_size: Some(minimum),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}
