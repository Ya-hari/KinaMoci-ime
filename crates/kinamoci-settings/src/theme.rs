//! KinaMoci の色(きな粉色の背景と、小豆色の強調)と、窓の共通の指定。値は、DLL の候補ウィンドウ(`kinamoci-tsf` の `candidate_look.rs`)とそろえる。
//!
//! 色は、画面のスレッドで作る部品から、関数で引く(`theme::main()` など)。
//! 配色(ライト・ダーク)とアクセントの色は、`set` で切り替える。

use std::sync::RwLock;

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;

fn solid(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn tint(hex_with_alpha: u32) -> Hsla {
    rgba(hex_with_alpha).into()
}

/// 画面の色の一式。
#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    sidebar: Hsla,
    main: Hsla,
    border: Hsla,
    text: Hsla,
    text_sub: Hsla,
    text_hint: Hsla,
    hover: Hsla,
    field: Hsla,
    field_hover: Hsla,
    nav_selected: Hsla,
    control_off: Hsla,
    control_border: Hsla,
    control_face: Hsla,
    preview_bg: Hsla,
    candidate_bg: Hsla,
    candidate_border: Hsla,
    candidate_shadow: Hsla,
    ok: Hsla,
    caution: Hsla,
    bad: Hsla,
    idle: Hsla,
    accent: Hsla,
}

impl Palette {
    fn new(dark: bool, accent: Hsla) -> Palette {
        if dark {
            Palette {
                dark,
                sidebar: solid(0x1E1B19),
                main: solid(0x262220),
                border: solid(0x3A3430),
                text: solid(0xEDE6DD),
                text_sub: solid(0xB3A99E),
                text_hint: solid(0x9A9085),
                hover: tint(0xFFFFFF0D),
                field: tint(0xFFFFFF10),
                field_hover: tint(0xFFFFFF1C),
                nav_selected: tint(0xFFFFFF1A),
                control_off: solid(0x5A524B),
                control_border: solid(0xA39889),
                control_face: solid(0x2A2623),
                preview_bg: solid(0x1E1B19),
                candidate_bg: solid(0x34302C),
                candidate_border: tint(0xFFFFFF26),
                candidate_shadow: tint(0x00000080),
                ok: solid(0x6FB36A),
                caution: solid(0xD9A441),
                bad: solid(0xE0706A),
                idle: solid(0x7C736A),
                accent,
            }
        } else {
            Palette {
                dark,
                sidebar: solid(0xF3EDE4),
                main: solid(0xFBF8F3),
                border: solid(0xE3DACD),
                text: solid(0x1F1A18),
                text_sub: solid(0x5C5550),
                text_hint: solid(0x6E655E),
                hover: tint(0x00000008),
                field: tint(0x0000000A),
                field_hover: tint(0x00000012),
                nav_selected: tint(0xFFFFFFBF),
                control_off: solid(0xC9BFB1),
                control_border: solid(0x8C8278),
                control_face: solid(0xFFFFFF),
                preview_bg: solid(0xF3EDE4),
                candidate_bg: solid(0xFAF5EC),
                candidate_border: tint(0x7A5A3C40),
                candidate_shadow: tint(0x3C281E29),
                ok: solid(0x3F7A3A),
                caution: solid(0xB07A1A),
                bad: solid(0xB3372F),
                idle: solid(0x9A9086),
                accent,
            }
        }
    }
}

static PALETTE: RwLock<Option<Palette>> = RwLock::new(None);

fn palette() -> Palette {
    // 毒された(別のスレッドが書いている途中で止まった)ときも、値は読める
    let guard = PALETTE.read().unwrap_or_else(|e| e.into_inner());
    (*guard).unwrap_or_else(|| Palette::new(false, solid(0x8A3B3B)))
}

macro_rules! colors {
    ($($name:ident),* $(,)?) => {
        $(pub fn $name() -> Hsla { palette().$name })*
    };
}

colors!(
    sidebar,
    main,
    border,
    text,
    text_sub,
    text_hint,
    hover,
    field,
    field_hover,
    nav_selected,
    control_off,
    control_border,
    control_face,
    preview_bg,
    candidate_bg,
    candidate_border,
    candidate_shadow,
    ok,
    caution,
    bad,
    idle,
    accent,
);

/// 強調の色の上に載せる文字の色。
pub fn on_accent() -> Hsla {
    solid(0xFFFFFF)
}

fn darker(accent: Hsla) -> Hsla {
    Hsla {
        l: (accent.l * 0.85).clamp(0., 1.),
        ..accent
    }
}

/// ボタンを押す・重ねたときの、アクセントの暗い色。
pub fn accent_pressed() -> Hsla {
    darker(palette().accent)
}

/// 配色とアクセントの色(`#RRGGBB`)を切り替えて、gpui-component の部品の色にも反映する。
pub fn set(dark: bool, accent_hex: &str, cx: &mut App) {
    let accent = crate::model::parse_hex(accent_hex)
        .map(|(r, g, b)| solid(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)))
        .unwrap_or_else(|| solid(0x8A3B3B));
    let next = Palette::new(dark, accent);
    *PALETTE.write().unwrap_or_else(|e| e.into_inner()) = Some(next);
    apply(cx);
}

/// gpui-component の部品の色を、今の色の一式にする。`gpui_kit::init` のあとに呼ぶ。
pub fn apply(cx: &mut App) {
    let p = palette();
    Theme::change(
        if p.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let pressed = darker(p.accent);
    Theme::update(cx, |theme| {
        if cfg!(windows) {
            theme.font_family = "Yu Gothic UI".into();
        }
        theme.font_size = px(14.);
        theme.radius = px(6.);
        let c = &mut theme.colors;
        c.background = p.main;
        c.foreground = p.text;
        c.muted = p.sidebar;
        c.muted_foreground = p.text_sub;
        c.border = p.border;
        c.input = p.border;
        c.ring = p.accent;
        c.caret = p.text;
        c.selection = Hsla {
            a: 0.25,
            ..p.accent
        };
        c.progress_bar = p.accent;
        c.slider_bar = p.accent;
        c.slider_thumb = p.accent;
        c.primary = p.accent;
        c.primary_hover = pressed;
        c.primary_active = pressed;
        c.primary_foreground = on_accent();
        c.button_primary = p.accent;
        c.button_primary_hover = pressed;
        c.button_primary_active = pressed;
        c.button_primary_foreground = on_accent();
        c.secondary = p.sidebar;
        c.secondary_hover = p.border;
        c.secondary_active = p.border;
        c.secondary_foreground = p.text;
        c.button = p.sidebar;
        c.button_hover = p.border;
        c.button_active = p.border;
        c.button_foreground = p.text;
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
