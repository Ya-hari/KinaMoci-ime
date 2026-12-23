//! 送る前の誤変換の知らせの印(青緑の波線)を、アプリの文字の真下に重ねる、小さな窓。
//!
//! アプリの下線の見た目(表示属性)は、Chromium 系のアプリ(Chrome・VS Code・Claude など)が、線の形も色も無視する。
//! そこで、候補の窓と同じく、KinaMoci が自分の窓に描く。窓は、マウスを素通りさせ(`WS_EX_TRANSPARENT`)、
//! フォーカスも取らない。画素ごとの透明度を持つ(`UpdateLayeredWindow`)。
//!
//! **窓の失敗で、アプリを落とさず、入力も止めない。** 作れない・出せないときは、印を出さないだけ。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, HWND_TOPMOST, IsWindow,
    MA_NOACTIVATE, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetWindowPos, ShowWindow, ULW_ALPHA, UnregisterClassW, UpdateLayeredWindow,
    WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::com::module;

/// ウィンドウプロシージャの中で、パニックした。以後、印は出さない。
static BROKEN: AtomicBool = AtomicBool::new(false);

/// 線の色(B2。明るい画面向け)。暗い画面の見分けは、まだない(分からないときは、明るい画面の色)。
pub const LINE_COLOR: [u8; 3] = [0x0A, 0x66, 0x68];
/// 100% の表示での、線の太さ・波の高さ(中心からの振れ)・波の長さ(画素)。
const THICKNESS: f32 = 3.0;
const AMPLITUDE: f32 = 1.6;
const WAVELENGTH: f32 = 9.0;
/// 文字の下の端から、線の中心までの間(100% の表示での画素)。アプリの下線と重ねすぎない
const GAP: f32 = 2.5;

/// 印を引く、1 行ぶんの所(画面の座標。`bottom` は、その行の文字の下の端)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub left: i32,
    pub right: i32,
    pub bottom: i32,
}

/// 描いた画像。`pixels` は、上の行から並ぶ、透明度で掛けた BGRA(`0xAARRGGBB`)。
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// 窓の左上(画面の座標)
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

/// `segments` の下に、波線を描く。`scale` は表示の拡大率(1.0 = 100%)。描くものがなければ `None`。
pub fn paint(segments: &[Segment], scale: f32, color: [u8; 3]) -> Option<Picture> {
    let segments: Vec<Segment> = segments
        .iter()
        .copied()
        .filter(|s| s.right > s.left)
        .collect();
    if segments.is_empty() {
        return None;
    }
    let thickness = (THICKNESS * scale).max(1.0);
    let amplitude = AMPLITUDE * scale;
    let wavelength = (WAVELENGTH * scale).max(4.0);
    let gap = GAP * scale;
    // 線の中心から、上下に、これだけ描く
    let reach = amplitude + thickness / 2.0 + 1.0;
    let left = segments.iter().map(|s| s.left).min()?;
    let right = segments.iter().map(|s| s.right).max()?;
    let top = segments
        .iter()
        .map(|s| (s.bottom as f32 + gap - reach).floor() as i32)
        .min()?;
    let bottom = segments
        .iter()
        .map(|s| (s.bottom as f32 + gap + reach).ceil() as i32)
        .max()?;
    let (width, height) = (right - left, bottom - top);
    let mut pixels = vec![0u32; (width * height) as usize];
    let k = std::f32::consts::TAU / wavelength;
    for s in &segments {
        let center = s.bottom as f32 + gap - top as f32;
        for x in (s.left - left)..(s.right - left) {
            // 波は、線の左の端から始める(どの行も、同じ形で始まる)
            let along = (x - (s.left - left)) as f32 + 0.5;
            let wave = center + amplitude * (k * along).sin();
            let slope = amplitude * k * (k * along).cos();
            let stretch = (1.0 + slope * slope).sqrt();
            for y in 0..height {
                let distance = ((y as f32 + 0.5) - wave).abs() / stretch;
                let coverage = (thickness / 2.0 + 0.5 - distance).clamp(0.0, 1.0);
                if coverage <= 0.0 {
                    continue;
                }
                let at = (y * width + x) as usize;
                let alpha = ((pixels[at] >> 24) as f32 / 255.0).max(coverage);
                pixels[at] = premultiplied(color, alpha);
            }
        }
    }
    Some(Picture {
        x: left,
        y: top,
        width,
        height,
        pixels,
    })
}

fn premultiplied(color: [u8; 3], alpha: f32) -> u32 {
    let a = (alpha * 255.0).round() as u32;
    let mul = |c: u8| (f32::from(c) * alpha).round() as u32;
    a << 24 | mul(color[0]) << 16 | mul(color[1]) << 8 | mul(color[2])
}

fn wide_z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// クラスの名前。DLL の読み込まれた場所を入れる(別の版の DLL が残したクラスを、使わないため)。
fn class_name() -> Vec<u16> {
    wide_z(&format!("KinaMociReviewMark-{:x}", module().0 as usize))
}

fn instance() -> HINSTANCE {
    HINSTANCE(module().0)
}

fn register_class() -> Result<(), &'static str> {
    let name = class_name();
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance(),
        lpszClassName: PCWSTR(name.as_ptr()),
        ..WNDCLASSEXW::default()
    };
    // SAFETY: `class` と、その指す名前は、呼び出しの間、有効
    if unsafe { RegisterClassExW(&class) } != 0 {
        return Ok(());
    }
    // SAFETY: 直前の呼び出しの失敗の理由を読むだけ
    if unsafe { GetLastError() } == ERROR_CLASS_ALREADY_EXISTS {
        return Ok(());
    }
    Err("could not register the window class")
}

/// 印の窓。アプリのスレッドごとに 1 つ。
#[derive(Default)]
pub struct ReviewOverlay {
    hwnd: Option<HWND>,
    /// いま出している所(同じなら、描き直さない)
    shown: Option<Vec<Segment>>,
}

impl ReviewOverlay {
    fn live(&self) -> Option<HWND> {
        // SAFETY: ハンドルが、まだ窓を指しているかを聞くだけ
        self.hwnd
            .filter(|&hwnd| unsafe { IsWindow(Some(hwnd)) }.as_bool())
    }

    fn create(&mut self, owner: Option<HWND>) -> Result<HWND, &'static str> {
        if let Some(hwnd) = self.live() {
            return Ok(hwnd);
        }
        self.hwnd = None;
        register_class()?;
        let name = class_name();
        let create = |owner: Option<HWND>| {
            // SAFETY: クラスは登録済み。名前は 0 で終わる。持ち主は、`None` か、いまある窓
            unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE
                        | WS_EX_TOPMOST
                        | WS_EX_LAYERED
                        | WS_EX_TRANSPARENT,
                    PCWSTR(name.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    owner,
                    None,
                    Some(instance()),
                    None,
                )
            }
        };
        // 持ち主にできない窓(別のプロセスのものなど)なら、持ち主なしで作る
        let hwnd = create(owner)
            .or_else(|_| create(None))
            .map_err(|_| "could not create the window")?;
        self.hwnd = Some(hwnd);
        Ok(hwnd)
    }

    /// 出しているか。
    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    /// `segments` の下に印を出す(前の印は、置き換える)。同じ所なら、何もしない。
    pub fn show(&mut self, segments: &[Segment], owner: Option<HWND>) -> Result<(), &'static str> {
        if BROKEN.load(Ordering::Relaxed) || segments.is_empty() {
            self.hide();
            return Ok(());
        }
        if self.shown.as_deref() == Some(segments) && self.live().is_some() {
            return Ok(());
        }
        let hwnd = self.create(owner)?;
        // SAFETY: 自分の窓の DPI を聞くだけ
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        let Some(picture) = paint(segments, scale, LINE_COLOR) else {
            self.hide();
            return Ok(());
        };
        present(hwnd, &picture)?;
        self.shown = Some(segments.to_vec());
        Ok(())
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some()
            && let Some(hwnd) = self.live()
        {
            // SAFETY: 自分の窓を隠すだけ
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    /// 窓を壊す(`Deactivate`)。
    pub fn destroy(&mut self) {
        self.shown = None;
        if let Some(hwnd) = self.live() {
            // SAFETY: このスレッドが作った窓
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        if self.hwnd.take().is_some() {
            let name = class_name();
            // ほかのスレッドの窓が残っていれば、失敗する(そのスレッドが壊すときに、消える)
            // SAFETY: 自分が登録したクラスの名前
            let _ = unsafe { UnregisterClassW(PCWSTR(name.as_ptr()), Some(instance())) };
        }
    }
}

impl Drop for ReviewOverlay {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// 画像を窓に渡して、フォーカスを取らずに、手前に出す。
fn present(hwnd: HWND, picture: &Picture) -> Result<(), &'static str> {
    // SAFETY: 画面の DC を借りて、同じ形のメモリの DC を作る。どちらも、この関数の終わりで返す
    let screen = unsafe { GetDC(None) };
    if screen.is_invalid() {
        return Err("could not get the screen");
    }
    // SAFETY: 上で借りた DC
    let memory = unsafe { CreateCompatibleDC(Some(screen)) };
    let result = (|| {
        if memory.is_invalid() {
            return Err("could not create a memory DC");
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: picture.width,
                // 負なら、上の行から並ぶ
                biHeight: -picture.height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: `info` は有効。`bits` に、画像の画素の場所が入る
        let bitmap =
            unsafe { CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
                .map_err(|_| "could not create the bitmap")?;
        if bits.is_null() {
            // SAFETY: 上で作った、どの DC にも選んでいないビットマップ
            let _ = unsafe { DeleteObject(bitmap.into()) };
            return Err("the bitmap has no pixels");
        }
        // SAFETY: `bits` は、幅 × 高さの画素の場所。`pixels` は同じ数で、重ならない
        unsafe {
            std::ptr::copy_nonoverlapping(
                picture.pixels.as_ptr(),
                bits.cast::<u32>(),
                picture.pixels.len(),
            )
        };
        // SAFETY: どちらも有効。終わったら戻す
        let old = unsafe { SelectObject(memory, bitmap.into()) };
        let size = SIZE {
            cx: picture.width,
            cy: picture.height,
        };
        let at = POINT {
            x: picture.x,
            y: picture.y,
        };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: 自分の窓に、画像を渡す。引数は、どれもこの呼び出しの間、有効
        let updated = unsafe {
            UpdateLayeredWindow(
                hwnd,
                Some(screen),
                Some(&at),
                Some(&size),
                Some(memory),
                Some(&source),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        // SAFETY: 前のものに戻して、どの DC にも選んでいないビットマップを消す
        unsafe {
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap.into());
        }
        updated.map_err(|_| "could not update the window")?;
        // SAFETY: 自分の窓を、フォーカスを取らずに出す(位置と大きさは、そのまま)
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            )
        }
        .map_err(|_| "could not show the window")
    })();
    // SAFETY: 上で作った・借りたもの
    unsafe {
        if !memory.is_invalid() {
            let _ = DeleteDC(memory);
        }
        ReleaseDC(None, screen);
    }
    result
}

fn handle(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_ERASEBKGND => LRESULT(1),
        // マウスは、下のアプリに素通りさせる
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: ほかのメッセージは、既定の処理に渡す
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = std::panic::catch_unwind(|| handle(hwnd, message, wparam, lparam));
    result.unwrap_or_else(|_| {
        BROKEN.store(true, Ordering::Relaxed);
        crate::log::write("panic in the review mark window; it will not be shown again");
        // SAFETY: 自分の窓を隠す
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        LRESULT(0)
    })
}

/// 文字ごとの位置(画面の座標の上・下・左・右)を、行ごとの所にまとめる。下の端が、文字の高さの半分より離れたら、別の行。
pub fn group_lines(chars: &[(i32, i32, i32, i32)]) -> Vec<Segment> {
    let mut lines: Vec<(Segment, i32)> = Vec::new();
    for &(left, top, right, bottom) in chars {
        let half = ((bottom - top) / 2).max(1);
        match lines.last_mut() {
            Some((line, _)) if (line.bottom - bottom).abs() < half => {
                line.left = line.left.min(left);
                line.right = line.right.max(right);
                line.bottom = line.bottom.max(bottom);
            }
            _ => lines.push((
                Segment {
                    left,
                    right,
                    bottom,
                },
                top,
            )),
        }
    }
    lines.into_iter().map(|(s, _)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(p: &Picture, x: i32, y: i32) -> u32 {
        p.pixels[(y * p.width + x) as usize] >> 24
    }

    #[test]
    fn the_wave_is_drawn_under_the_text_in_the_line_color() {
        let s = Segment {
            left: 100,
            right: 160,
            bottom: 40,
        };
        let p = paint(&[s], 1.0, LINE_COLOR).unwrap();
        assert_eq!((p.x, p.width), (100, 60));
        // 文字の下の端より下に描く(上に、はみ出しすぎない)
        assert!(
            p.y >= 40 - 2 && p.y + p.height <= 40 + 12,
            "{} {}",
            p.y,
            p.height
        );
        // どの列にも、濃い所がある(線が途切れない)
        for x in 0..p.width {
            let max = (0..p.height).map(|y| alpha(&p, x, y)).max().unwrap();
            assert!(max >= 200, "x = {x}: {max}");
        }
        // 一番濃い画素は、線の色(透明度で掛けたもの)
        let solid = p.pixels.iter().copied().max_by_key(|px| px >> 24).unwrap();
        assert_eq!(solid & 0x00FF_FFFF, 0x000A_6668);
        // 赤い線にしない
        let [r, g, b] = LINE_COLOR;
        assert!(!(r > 0xA0 && g < 0x60 && b < 0x60));
    }

    #[test]
    fn the_wave_moves_up_and_down() {
        let s = Segment {
            left: 0,
            right: 40,
            bottom: 20,
        };
        let p = paint(&[s], 1.0, LINE_COLOR).unwrap();
        let center = |x: i32| {
            let (sum, weight) = (0..p.height).fold((0.0, 0.0), |(s, w), y| {
                let a = alpha(&p, x, y) as f32;
                (s + a * y as f32, w + a)
            });
            sum / weight
        };
        let centers: Vec<f32> = (0..p.width).map(center).collect();
        let (low, high) = centers
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), &c| (l.min(c), h.max(c)));
        assert!(high - low >= 2.0, "{low} {high}");
    }

    #[test]
    fn a_larger_scale_draws_a_thicker_line_and_several_lines_share_a_window() {
        let one = Segment {
            left: 10,
            right: 50,
            bottom: 30,
        };
        let small = paint(&[one], 1.0, LINE_COLOR).unwrap();
        let large = paint(&[one], 2.0, LINE_COLOR).unwrap();
        assert!(large.height > small.height);
        let two = Segment {
            left: 0,
            right: 20,
            bottom: 60,
        };
        let both = paint(&[one, two], 1.0, LINE_COLOR).unwrap();
        assert_eq!((both.x, both.width), (0, 50));
        assert!(both.height > 30);
        assert_eq!(paint(&[], 1.0, LINE_COLOR), None);
        let empty = Segment {
            left: 5,
            right: 5,
            bottom: 5,
        };
        assert_eq!(paint(&[empty], 1.0, LINE_COLOR), None);
    }

    #[test]
    fn characters_are_grouped_by_line() {
        // 1 行目に 2 文字、折り返して 2 行目に 1 文字
        let chars = [(100, 10, 120, 30), (120, 10, 140, 31), (0, 40, 20, 60)];
        assert_eq!(
            group_lines(&chars),
            [
                Segment {
                    left: 100,
                    right: 140,
                    bottom: 31
                },
                Segment {
                    left: 0,
                    right: 20,
                    bottom: 60
                },
            ]
        );
        assert!(group_lines(&[]).is_empty());
    }

    /// 描いた波線を、白地に重ねた画像(PPM)にする。見た目を確かめるときだけ使う(`KINAMOCI_WAVE_PPM` に書く場所)。
    #[test]
    #[ignore]
    fn write_the_wave_for_a_look() {
        let Ok(path) = std::env::var("KINAMOCI_WAVE_PPM") else {
            return;
        };
        let mut out = Vec::new();
        for scale in [1.0, 1.5, 2.0] {
            let s = Segment {
                left: 0,
                right: (120.0 * scale) as i32,
                bottom: 0,
            };
            out.push(paint(&[s], scale, LINE_COLOR).unwrap());
        }
        let width = out.iter().map(|p| p.width).max().unwrap() + 20;
        let height: i32 = out.iter().map(|p| p.height + 10).sum::<i32>() + 10;
        let mut rgb = vec![255u8; (width * height * 3) as usize];
        let mut top = 10;
        for p in &out {
            for y in 0..p.height {
                for x in 0..p.width {
                    let px = p.pixels[(y * p.width + x) as usize];
                    let a = (px >> 24) as f32 / 255.0;
                    let at = (((top + y) * width + x + 10) * 3) as usize;
                    for (i, shift) in [16, 8, 0].into_iter().enumerate() {
                        let c = ((px >> shift) & 0xFF) as f32;
                        rgb[at + i] = (c + 255.0 * (1.0 - a)).round() as u8;
                    }
                }
            }
            top += p.height + 10;
        }
        let mut file = format!("P6\n{width} {height}\n255\n").into_bytes();
        file.extend_from_slice(&rgb);
        std::fs::write(path, file).unwrap();
    }

    /// 実際に窓を作って、出して、隠す。画面のない環境では、作れないことがあるので、そのときは何もしない。
    #[test]
    fn the_window_can_be_shown_moved_hidden_and_destroyed() {
        let mut overlay = ReviewOverlay::default();
        let s = Segment {
            left: 200,
            right: 260,
            bottom: 200,
        };
        if overlay.show(&[s], None).is_err() {
            return;
        }
        assert!(overlay.is_shown());
        let moved = Segment {
            left: 220,
            right: 280,
            bottom: 230,
        };
        overlay.show(&[moved], None).unwrap();
        overlay.hide();
        assert!(!overlay.is_shown());
        overlay.destroy();
    }
}
