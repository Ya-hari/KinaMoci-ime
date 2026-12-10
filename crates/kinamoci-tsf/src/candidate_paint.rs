//! 候補ウィンドウの、角丸・縁・影の描画。画素を直接計算する(OS の API を呼ばない)。
//!
//! 文字は GDI が描くので、ここでは、下地(窓の中の塗り・選んでいる行・区切り)と、最後の仕上げ
//! (窓の形でくり抜く・縁・影・透明度)を受け持つ。角のなめらかさは、図形までの距離から求める。
//! 窓は、画素ごとの透明度を持つ(`UpdateLayeredWindow`)ので、仕上げの結果は、透明度を掛けた(premultiplied)色。

use crate::candidate_look::Rgb;

/// 整数の四角(画素)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// 下地。`0x00RRGGBB` の画素を、左上から右へ、上から下へ並べる。
pub struct Surface {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

fn pack(color: Rgb) -> u32 {
    u32::from(color[0]) << 16 | u32::from(color[1]) << 8 | u32::from(color[2])
}

fn unpack(pixel: u32) -> [f32; 3] {
    [
        ((pixel >> 16) & 0xFF) as f32,
        ((pixel >> 8) & 0xFF) as f32,
        (pixel & 0xFF) as f32,
    ]
}

/// 角丸の四角までの、符号つきの距離(中が負)。`(cx, cy)` が中心、`(hw, hh)` が半分の幅と高さ。
fn rounded_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, radius: f32) -> f32 {
    let r = radius.min(hw).min(hh).max(0.0);
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let outside = if qx > 0.0 && qy > 0.0 {
        qx.hypot(qy)
    } else {
        qx.max(0.0).max(qy.max(0.0))
    };
    outside + qx.max(qy).min(0.0) - r
}

/// 図形の中にある割合(境目の 1 画素だけ、中間の値)。
fn coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

impl Surface {
    pub fn new(width: usize, height: usize, color: Rgb) -> Surface {
        Surface {
            width,
            height,
            pixels: vec![pack(color); width * height],
        }
    }

    /// 角丸の四角を、`color` で塗る(境目は、背景となじませる)。`radius` が 0 なら、ふつうの四角。
    pub fn fill_rounded(&mut self, rect: IRect, radius: i32, color: Rgb) {
        let (cx, cy) = (
            rect.x as f32 + rect.w as f32 / 2.0,
            rect.y as f32 + rect.h as f32 / 2.0,
        );
        let (hw, hh) = (rect.w as f32 / 2.0, rect.h as f32 / 2.0);
        let top = rect.y.max(0) as usize;
        let bottom = ((rect.y + rect.h).max(0) as usize).min(self.height);
        let left = rect.x.max(0) as usize;
        let right = ((rect.x + rect.w).max(0) as usize).min(self.width);
        let new = unpack(pack(color));
        for y in top..bottom {
            for x in left..right {
                let d = rounded_box(
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                    cx,
                    cy,
                    hw,
                    hh,
                    radius as f32,
                );
                let c = coverage(d);
                if c <= 0.0 {
                    continue;
                }
                let at = y * self.width + x;
                if c >= 1.0 {
                    self.pixels[at] = pack(color);
                    continue;
                }
                let old = unpack(self.pixels[at]);
                let mix = |i: usize| (old[i] * (1.0 - c) + new[i] * c).round() as u32;
                self.pixels[at] = mix(0) << 16 | mix(1) << 8 | mix(2);
            }
        }
    }

    /// 横の線(`rect` の高さの分の太さ)を引く。
    pub fn fill_rect(&mut self, rect: IRect, color: Rgb) {
        let top = rect.y.max(0) as usize;
        let bottom = ((rect.y + rect.h).max(0) as usize).min(self.height);
        let left = rect.x.max(0) as usize;
        let right = ((rect.x + rect.w).max(0) as usize).min(self.width);
        for y in top..bottom {
            self.pixels[y * self.width + left..y * self.width + right.max(left)].fill(pack(color));
        }
    }
}

/// 影。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub color: Rgb,
    /// いちばん濃いところの不透明度(0〜1)
    pub opacity: f32,
    /// ぼかしの半径(CSS の blur と同じ。標準偏差は、この半分)
    pub blur: f32,
    /// 下へのずれ
    pub dy: f32,
}

/// 誤差関数の補数(Abramowitz and Stegun 7.1.26。誤差は 1.5e-7 以下)。
fn erfc(x: f32) -> f32 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_74 + t * (1.421_413_8 + t * (-1.453_152_1 + t * 1.061_405_4))));
    let value = poly * (-z * z).exp();
    if x >= 0.0 { value } else { 2.0 - value }
}

/// 窓の縁と影。窓の大きさと色が同じなら、中身(文字)が変わっても同じなので、作ったものを使い回せる。
/// 中身の部分(縁より内側)は、空けてある。
pub struct Frame {
    width: usize,
    /// 縁と影の画素(`0xAARRGGBB`、透明度を掛けた色)。中身の部分は 0
    pixels: Vec<u32>,
    /// 行ごとの、中身の部分(`[始まり, 終わり)`)。なければ、空
    spans: Vec<(usize, usize)>,
}

/// 縁と影を作る。`background` は、縁の内側の色(縁となじませる)。
#[allow(clippy::too_many_arguments)]
pub fn frame(
    width: usize,
    height: usize,
    body: IRect,
    radius: i32,
    border: Rgb,
    border_width: i32,
    background: Rgb,
    shadow: Shadow,
) -> Frame {
    let (cx, cy) = (
        body.x as f32 + body.w as f32 / 2.0,
        body.y as f32 + body.h as f32 / 2.0,
    );
    let (hw, hh) = (body.w as f32 / 2.0, body.h as f32 / 2.0);
    let radius = radius as f32;
    let border_width = border_width as f32;
    let sigma = (shadow.blur / 2.0).max(0.001);
    let reach = sigma * 3.0;
    let border_color = unpack(pack(border));
    let content = unpack(pack(background));
    let shadow_color = unpack(pack(shadow.color));
    let mut pixels = vec![0u32; width * height];
    let mut spans = vec![(0usize, 0usize); height];
    for y in 0..height {
        let mut span: Option<(usize, usize)> = None;
        for x in 0..width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = rounded_box(px, py, cx, cy, hw, hh, radius);
            // 縁より内側は、本体の色がそのまま出る(影は、本体の下に隠れる)。中身の部分として覚える
            if d < -border_width - 1.0 {
                span = Some(match span {
                    Some((from, _)) => (from, x + 1),
                    None => (x, x + 1),
                });
                continue;
            }
            let body_coverage = coverage(d);
            // 影: 本体を下にずらした形の外側へ、なだらかに薄くなる
            let ds = rounded_box(px, py, cx, cy + shadow.dy, hw, hh, radius);
            let shadow_alpha = if ds > reach {
                0.0
            } else {
                shadow.opacity * 0.5 * erfc(ds / (sigma * std::f32::consts::SQRT_2))
            };
            let alpha = body_coverage + shadow_alpha * (1.0 - body_coverage);
            if alpha <= 0.0 {
                continue;
            }
            // 縁の幅だけ内側までは、縁の色。その内側は、下地
            let inner = coverage(d + border_width);
            let mut rgb = [0.0f32; 3];
            for i in 0..3 {
                let body_rgb = border_color[i] * (1.0 - inner) + content[i] * inner;
                rgb[i] = body_rgb * body_coverage
                    + shadow_color[i] * shadow_alpha * (1.0 - body_coverage);
            }
            let to_u8 = |v: f32| v.round().clamp(0.0, 255.0) as u32;
            let a = to_u8(alpha * 255.0);
            // 透明度を超える色は、ありえない(丸めの誤差で超えたら、収める)
            pixels[y * width + x] = a << 24
                | to_u8(rgb[0]).min(a) << 16
                | to_u8(rgb[1]).min(a) << 8
                | to_u8(rgb[2]).min(a);
        }
        spans[y] = span.unwrap_or((0, 0));
    }
    Frame {
        width,
        pixels,
        spans,
    }
}

/// 縁と影(`frame`)に、中身(`surface`)をはめる。結果は、透明度を掛けた `0xAARRGGBB`。
pub fn compose(frame: &Frame, surface: &Surface) -> Vec<u32> {
    let mut out = frame.pixels.clone();
    for (y, &(from, to)) in frame.spans.iter().enumerate() {
        let row = y * frame.width;
        for (to_pixel, from_pixel) in out[row + from..row + to]
            .iter_mut()
            .zip(&surface.pixels[row + from..row + to])
        {
            *to_pixel = 0xFF00_0000 | (from_pixel & 0x00FF_FFFF);
        }
    }
    out
}

/// 下地(`surface`)から、窓の画像を作る(`frame` と `compose` を続けたもの。試験で使う)。
#[cfg(test)]
pub fn finish(
    surface: &Surface,
    body: IRect,
    radius: i32,
    border: Rgb,
    border_width: i32,
    shadow: Shadow,
) -> Vec<u32> {
    // 縁の内側の色は、本体の真ん中の画素の色にする
    let middle = surface.pixels[(body.y as usize + body.h as usize / 2) * surface.width
        + body.x as usize
        + body.w as usize / 2];
    let background = [(middle >> 16) as u8, (middle >> 8) as u8, middle as u8];
    let frame = frame(
        surface.width,
        surface.height,
        body,
        radius,
        border,
        border_width,
        background,
        shadow,
    );
    compose(&frame, surface)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgb = [255, 255, 255];
    const RED: Rgb = [200, 0, 0];

    fn alpha(pixel: u32) -> u32 {
        pixel >> 24
    }

    #[test]
    fn a_rounded_rectangle_has_smooth_corners_and_solid_edges() {
        let mut surface = Surface::new(20, 20, WHITE);
        surface.fill_rounded(
            IRect {
                x: 2,
                y: 2,
                w: 16,
                h: 16,
            },
            6,
            RED,
        );
        let at = |x: usize, y: usize| surface.pixels[y * 20 + x];
        // 真ん中は、塗った色。四角の外は、そのまま
        assert_eq!(at(10, 10), pack(RED));
        assert_eq!(at(0, 0), pack(WHITE));
        // 角の頂点(2, 2)は、塗らない。角のなめらかな部分は、中間の色
        assert_eq!(at(2, 2), pack(WHITE));
        let corner = unpack(at(3, 4));
        assert!(corner[1] > 0.0 && corner[1] < 255.0, "{corner:?}");
        // 辺の真ん中は、はっきり塗る
        assert_eq!(at(10, 2), pack(RED));
    }

    #[test]
    fn a_radius_of_zero_is_a_plain_rectangle() {
        let mut surface = Surface::new(10, 10, WHITE);
        surface.fill_rounded(
            IRect {
                x: 1,
                y: 1,
                w: 8,
                h: 8,
            },
            0,
            RED,
        );
        assert_eq!(surface.pixels[11], pack(RED));
        assert_eq!(surface.pixels[88], pack(RED));
        assert_eq!(surface.pixels[0], pack(WHITE));
    }

    fn sample(radius: i32) -> (Vec<u32>, usize) {
        // 本体は (10, 10) から 40 × 30。周りに 10 画素の余白(影)
        let (w, h) = (60usize, 50usize);
        let surface = Surface::new(w, h, WHITE);
        let out = finish(
            &surface,
            IRect {
                x: 10,
                y: 10,
                w: 40,
                h: 30,
            },
            radius,
            [100, 100, 100],
            1,
            Shadow {
                color: [0, 0, 0],
                opacity: 0.5,
                blur: 8.0,
                dy: 3.0,
            },
        );
        (out, w)
    }

    #[test]
    fn the_body_is_opaque_and_the_border_has_its_color() {
        let (out, w) = sample(6);
        let at = |x: usize, y: usize| out[y * w + x];
        // 中は、不透明で、下地の色
        assert_eq!(at(30, 25), 0xFFFF_FFFF_u32);
        // 上の辺の 1 画素目は、縁の色
        assert_eq!(at(30, 10), 0xFF64_6464_u32);
        // 角の外(本体の左上の外)は、ほとんど透明(影は、下にずれるので薄い)
        assert!(alpha(at(10, 10)) < 255);
    }

    #[test]
    fn the_shadow_is_darker_below_and_fades_out() {
        let (out, w) = sample(6);
        let at = |x: usize, y: usize| out[y * w + x];
        let below = alpha(at(30, 42));
        let above = alpha(at(30, 7));
        assert!(below > above, "下にずらした影は、下が濃い: {below} {above}");
        assert!(below > 0);
        // 遠くは、透明
        assert_eq!(alpha(at(0, 0)), 0);
        // 影は黒なので、影の画素の色は 0(透明度を掛けても 0)
        assert_eq!(at(30, 42) & 0x00FF_FFFF, 0);
        // 影が下へ行くほど薄くなる
        assert!(alpha(at(30, 41)) >= alpha(at(30, 44)));
        assert!(alpha(at(30, 44)) >= alpha(at(30, 47)));
    }

    #[test]
    fn colors_never_exceed_the_alpha() {
        let (out, _) = sample(10);
        for pixel in out {
            let a = pixel >> 24;
            assert!(((pixel >> 16) & 0xFF) <= a);
            assert!(((pixel >> 8) & 0xFF) <= a);
            assert!((pixel & 0xFF) <= a);
        }
    }

    #[test]
    fn a_larger_radius_makes_the_corner_more_transparent() {
        let (sharp, w) = sample(0);
        let (round, _) = sample(12);
        // 本体の左上の頂点の画素
        assert!(alpha(round[10 * w + 10]) < alpha(sharp[10 * w + 10]));
        assert_eq!(alpha(sharp[10 * w + 10]), 255);
    }

    #[test]
    fn erfc_matches_known_values() {
        assert!((erfc(0.0) - 1.0).abs() < 1e-6);
        assert!((erfc(1.0) - 0.157_299_2).abs() < 1e-5);
        assert!((erfc(-1.0) - 1.842_700_8).abs() < 1e-5);
        assert!(erfc(4.0) < 1e-6);
    }
}
