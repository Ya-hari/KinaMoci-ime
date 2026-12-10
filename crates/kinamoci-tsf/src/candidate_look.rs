//! 候補ウィンドウの色と大きさ。OS の API を呼ばない。
//!
//! 設定画面のプレビュー(`kinamoci-settings/ui/preview/candidate-preview.slint`)と、色(`ui/theme.slint`)・
//! 角丸・行の高さ・余白・番号と読みの出し方を、そろえている。どちらかを変えたら、もう一方も直す。
//! 長さは、96 DPI のときの px で決めて、DPI に合わせて拡大する。

/// 色(赤・緑・青)。
pub type Rgb = [u8; 3];

/// アクセントの色の既定(`settings.rs` の `DEFAULT_ACCENT` と同じ)。読めない値のときに使う。
const DEFAULT_ACCENT: Rgb = [0x8A, 0x3B, 0x3B];

/// 窓の色。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub background: Rgb,
    /// 縁の色(半透明の色を、背景に重ねた結果)
    pub border: Rgb,
    pub text: Rgb,
    /// 番号・読み・キーの名前の、薄い文字
    pub sub: Rgb,
    pub accent: Rgb,
    /// アクセントの上の文字
    pub on_accent: Rgb,
    pub shadow: Rgb,
    /// 影のいちばん濃いところの不透明度(0〜1)
    pub shadow_opacity: f32,
}

/// `#RRGGBB`(大文字・小文字どちらも)を読む。読めなければ、既定のアクセント。
pub fn parse_accent(text: &str) -> Rgb {
    let hex = text.strip_prefix('#').unwrap_or("");
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return DEFAULT_ACCENT;
    }
    let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
    [channel(0), channel(2), channel(4)]
}

/// `base` の上に、`top` を、不透明度 `alpha`(0〜1)で重ねた色。
fn over(base: Rgb, top: Rgb, alpha: f32) -> Rgb {
    let mix = |b: u8, t: u8| (f32::from(b) * (1.0 - alpha) + f32::from(t) * alpha).round() as u8;
    [
        mix(base[0], top[0]),
        mix(base[1], top[1]),
        mix(base[2], top[2]),
    ]
}

/// 暗い配色か、アクセントの色(`#RRGGBB`)に合わせた、窓の色。
pub fn palette(dark: bool, accent: &str) -> Palette {
    let accent = parse_accent(accent);
    if dark {
        let background = [0x34, 0x30, 0x2C];
        Palette {
            background,
            border: over(background, [0xFF, 0xFF, 0xFF], 38.0 / 255.0),
            text: [0xED, 0xE6, 0xDD],
            sub: [0xB3, 0xA9, 0x9E],
            accent,
            on_accent: [0xFF, 0xFF, 0xFF],
            shadow: [0x00, 0x00, 0x00],
            shadow_opacity: 128.0 / 255.0,
        }
    } else {
        let background = [0xFA, 0xF5, 0xEC];
        Palette {
            background,
            border: over(background, [0x7A, 0x5A, 0x3C], 64.0 / 255.0),
            text: [0x1F, 0x1A, 0x18],
            sub: [0x5C, 0x55, 0x50],
            accent,
            on_accent: [0xFF, 0xFF, 0xFF],
            shadow: [0x3C, 0x28, 0x1E],
            shadow_opacity: 41.0 / 255.0,
        }
    }
}

/// 窓の大きさの決まり(画面の px。DPI に合わせ済み)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    /// 候補の文字の大きさ(設定)
    pub font: i32,
    /// 番号・読み・キーの名前の文字の大きさ
    pub small_font: i32,
    /// 窓の角の丸さ(設定)
    pub radius: i32,
    /// 選んでいる行の角の丸さ(窓の角から、枠の余白の分だけ小さい)
    pub row_radius: i32,
    pub border: i32,
    /// 窓の縁と、行の間の余白
    pub padding: i32,
    pub row_height: i32,
    /// 「候補 n/N」の行の高さ
    pub footer_height: i32,
    /// 行の左の余白と、右の余白
    pub left: i32,
    pub right: i32,
    /// 番号の欄の幅と、そのあとの間
    pub number_width: i32,
    pub gap: i32,
    /// 候補の文字と、読み・キーの名前の間
    pub reading_gap: i32,
    pub hint_gap: i32,
    pub min_width: i32,
    pub max_width: i32,
    /// 影の広がり(ぼかしの半径)と、下へのずれ
    pub shadow_blur: i32,
    pub shadow_dy: i32,
    /// 画像の、窓の外側の余白(影が入る)
    pub margin: i32,
}

impl Metrics {
    /// `font_size`(12〜22)と `radius`(0〜16)は、設定の値。範囲の外は、収める。
    pub fn new(font_size: u8, radius: u8, dpi: u32) -> Metrics {
        let scale = |px: i32| (px * dpi.max(96) as i32 + 48) / 96;
        let font_size = i32::from(font_size.clamp(12, 22));
        let radius = i32::from(radius.min(16));
        let padding = scale(4);
        Metrics {
            font: scale(font_size),
            small_font: scale(12),
            radius: scale(radius),
            row_radius: scale((radius - 4).max(0)),
            border: scale(1),
            padding,
            row_height: scale(font_size + 12),
            footer_height: scale(24),
            left: scale(10),
            right: scale(10),
            number_width: scale(12),
            gap: scale(10),
            reading_gap: scale(12),
            hint_gap: scale(16),
            min_width: scale(56 + font_size * 6),
            max_width: scale(600),
            shadow_blur: scale(16),
            shadow_dy: scale(6),
            margin: scale(24),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accent_is_read_from_hex() {
        assert_eq!(parse_accent("#8A3B3B"), [0x8A, 0x3B, 0x3B]);
        assert_eq!(parse_accent("#5e7a3e"), [0x5E, 0x7A, 0x3E]);
        // 読めないときは、既定
        for bad in ["", "8A3B3B", "#8A3B3", "#8A3B3BZ", "#GGGGGG", "red"] {
            assert_eq!(parse_accent(bad), DEFAULT_ACCENT, "{bad}");
        }
    }

    #[test]
    fn light_and_dark_use_the_colors_of_the_settings_theme() {
        let light = palette(false, "#8A3B3B");
        assert_eq!(light.background, [0xFA, 0xF5, 0xEC]);
        assert_eq!(light.text, [0x1F, 0x1A, 0x18]);
        assert_eq!(light.accent, [0x8A, 0x3B, 0x3B]);
        // 縁は、背景より少し濃い茶
        assert!(
            light
                .border
                .iter()
                .zip(light.background)
                .all(|(b, g)| *b < g)
        );
        let dark = palette(true, "#2F4F7A");
        assert_eq!(dark.background, [0x34, 0x30, 0x2C]);
        assert_eq!(dark.text, [0xED, 0xE6, 0xDD]);
        assert_eq!(dark.accent, [0x2F, 0x4F, 0x7A]);
        // 暗い配色の縁は、背景より少し明るい
        assert!(dark.border.iter().zip(dark.background).all(|(b, g)| *b > g));
        assert!(dark.shadow_opacity > light.shadow_opacity);
    }

    #[test]
    fn the_sizes_follow_the_preview_at_100_percent() {
        let m = Metrics::new(17, 8, 96);
        assert_eq!((m.font, m.small_font, m.radius), (17, 12, 8));
        // 選んでいる行の角は、窓の角より 4px 小さい
        assert_eq!(m.row_radius, 4);
        // 行の高さ = 文字の大きさ + 12
        assert_eq!(m.row_height, 29);
        assert_eq!((m.border, m.padding, m.left, m.right), (1, 4, 10, 10));
        assert_eq!((m.number_width, m.gap), (12, 10));
        assert_eq!(m.min_width, 56 + 17 * 6);
        // 角が小さいときは、行の角は 0
        assert_eq!(Metrics::new(17, 3, 96).row_radius, 0);
        assert_eq!(Metrics::new(17, 0, 96).radius, 0);
    }

    #[test]
    fn the_sizes_grow_with_the_dpi_and_stay_in_range() {
        let m = Metrics::new(17, 8, 192);
        assert_eq!((m.font, m.radius, m.padding, m.border), (34, 16, 8, 2));
        // 設定の範囲の外は、収める
        assert_eq!(Metrics::new(100, 99, 96).font, 22);
        assert_eq!(Metrics::new(1, 99, 96).font, 12);
        assert_eq!(Metrics::new(1, 99, 96).radius, 16);
        // DPI が 96 未満でも、96 として扱う
        assert_eq!(Metrics::new(17, 8, 0), Metrics::new(17, 8, 96));
    }
}
