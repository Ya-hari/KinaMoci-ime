//! 候補ウィンドウ。打っているアプリの中(DLL)で、描く。ページと位置の計算は `candidate_layout.rs`、
//! 色と大きさは `candidate_look.rs`、角丸・縁・影は `candidate_paint.rs`。
//!
//! 見た目は、設定画面のプレビューと同じ。窓は、画素ごとの透明度を持つ(`UpdateLayeredWindow`)。
//! 文字は GDI で、メモリ上の画像に描く。画像は、そのつど作って、窓に渡す(窓は、描き直しの要求を受けない)。
//!
//! **窓の失敗で、アプリを落とさず、入力も止めない。**
//! - 作れないとき・動かせないときは、窓を出さないだけ(呼ぶ側には、ログ用の理由を返す)
//! - ウィンドウプロシージャの中のパニックは、受け止める(外に出すと、アプリが落ちる)。以後、このプロセスでは窓を出さない
//! - 呼ぶ側(`text_service.rs`)も、`catch_unwind` で包む
//!
//! 窓は、フォーカスを取らない(`WS_EX_NOACTIVATE`)。アプリの窓を持ち主にして、その手前に出す。
//! マウスでの選択は、まだない(キーで選ぶ)。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use kinamoci_ipc::ime::WindowLook;
use kinamoci_ipc::settings::Theme;
use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, CreateFontIndirectW, DEFAULT_CHARSET,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, ETO_OPTIONS, ExtTextOutW, GdiFlush, GetDC,
    GetMonitorInfoW, GetTextExtentPoint32W, GetTextMetricsW, HBITMAP, HDC, HFONT, HGDIOBJ,
    LOGFONTW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, ReleaseDC, SelectObject,
    SetBkMode, SetTextAlign, SetTextColor, TA_LEFT, TA_RIGHT, TA_TOP, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, IsWindow, IsWindowVisible,
    KillTimer, MA_NOACTIVATE, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetTimer, SetWindowPos, ShowWindow, ULW_ALPHA, UnregisterClassW,
    UpdateLayeredWindow, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::candidate_layout::{self, Lines, Rect, Style};
use crate::candidate_look::{self, Metrics, Palette, Rgb};
use crate::candidate_paint::{self, IRect, Shadow, Surface};
use crate::com::module;

/// ウィンドウプロシージャの中で、パニックした。以後、窓は出さない。
static BROKEN: AtomicBool = AtomicBool::new(false);

/// モードの知らせ(`Style::Mode`)を消すタイマーの番号と、出しておく時間(ミリ秒)。
const HIDE_TIMER: usize = 1;
const MODE_POPUP_MILLIS: u32 = 1000;

/// UTF-16 の文字列(末尾の 0 なし)。
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn wide_z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// クラスの名前。DLL の読み込まれた場所を入れる(別の版の DLL が残したクラスを、使わないため)。
fn class_name() -> Vec<u16> {
    wide_z(&format!("KinaMociCandidates-{:x}", module().0 as usize))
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

/// 色(`0x00RRGGBB` の並びの赤・緑・青)を、GDI の色にする。
fn colorref(color: Rgb) -> COLORREF {
    COLORREF(u32::from(color[2]) << 16 | u32::from(color[1]) << 8 | u32::from(color[0]))
}

fn make_font(pixels: i32) -> HFONT {
    let mut logfont = LOGFONTW {
        lfHeight: -pixels,
        lfCharSet: DEFAULT_CHARSET,
        // 文字は、色のついた下地の上に描く。色のにじみ(ClearType)は使わない
        lfQuality: ANTIALIASED_QUALITY,
        ..LOGFONTW::default()
    };
    for (to, from) in logfont
        .lfFaceName
        .iter_mut()
        .zip("Yu Gothic UI".encode_utf16())
    {
        *to = from;
    }
    // SAFETY: `logfont` は有効。作れなければ、無効なハンドルが返る(既定のフォントで描く)
    unsafe { CreateFontIndirectW(&logfont) }
}

/// フォントの、1 行の高さ。
fn font_height(dc: HDC, font: HFONT) -> i32 {
    let mut metrics = TEXTMETRICW::default();
    // SAFETY: `dc` は有効。選んだフォントは、下で戻す
    unsafe {
        let old = SelectObject(dc, font.into());
        let _ = GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, old);
    }
    metrics.tmHeight
}

fn delete_font(font: HFONT) {
    if !font.is_invalid() {
        // SAFETY: このモジュールが作って、どの DC にも選んでいないフォント
        let _ = unsafe { DeleteObject(font.into()) };
    }
}

/// 候補の文字と、小さい文字(番号・読み・キー)のフォント。大きさが変わるまで、使い回す。
#[derive(Default)]
struct Fonts {
    key: (i32, i32),
    main: HFONT,
    small: HFONT,
    /// 文字の高さ(上下の真ん中に置くため)
    main_height: i32,
    small_height: i32,
}

impl Fonts {
    fn ensure(&mut self, dc: HDC, metrics: &Metrics) {
        let key = (metrics.font, metrics.small_font);
        if self.key != key || self.main.is_invalid() {
            self.release();
            self.main = make_font(metrics.font);
            self.small = make_font(metrics.small_font);
            self.main_height = font_height(dc, self.main);
            self.small_height = font_height(dc, self.small);
            self.key = key;
        }
    }

    fn release(&mut self) {
        delete_font(self.main);
        delete_font(self.small);
        self.main = HFONT::default();
        self.small = HFONT::default();
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        self.release();
    }
}

/// 暗い配色にするか。`System` は、Windows の「アプリのモード」に合わせる(読めなければ、明るい)。
fn is_dark(theme: Theme) -> bool {
    match theme {
        Theme::Light => false,
        Theme::Dark => true,
        Theme::System => {
            let mut value: u32 = 1;
            let mut size = std::mem::size_of::<u32>() as u32;
            // SAFETY: `value` は、`size` バイトの有効な書き込み先
            let result = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                    w!("AppsUseLightTheme"),
                    RRF_RT_REG_DWORD,
                    None,
                    Some((&raw mut value).cast::<c_void>()),
                    Some(&mut size),
                )
            };
            result.is_ok() && value == 0
        }
    }
}

/// 文字列の幅(`font` で)。
fn text_width(dc: HDC, font: HFONT, text: &[u16]) -> i32 {
    if text.is_empty() {
        return 0;
    }
    // SAFETY: `dc` は有効。選んだフォントは、下で戻す
    let old = unsafe { SelectObject(dc, font.into()) };
    let mut size = SIZE::default();
    // SAFETY: `text` と `size` は有効
    let _ = unsafe { GetTextExtentPoint32W(dc, text, &mut size) };
    // SAFETY: 選んだフォントを戻す
    unsafe { SelectObject(dc, old) };
    size.cx
}

/// 文字を描く(フォントと、揃え方は、呼ぶ前に決めてある)。`x` は、左寄せなら左端、右寄せなら右端。`y` は上端。
fn draw_text(dc: HDC, text: &[u16], x: i32, y: i32, color: Rgb) {
    if text.is_empty() {
        return;
    }
    // SAFETY: `dc`・`text` は有効
    unsafe {
        SetTextColor(dc, colorref(color));
        let _ = ExtTextOutW(
            dc,
            x,
            y,
            ETO_OPTIONS(0),
            None,
            PCWSTR(text.as_ptr()),
            text.len() as u32,
            None,
        );
    }
}

/// `anchor` がある画面の、作業領域。分からなければ、`anchor` の周りを広めに取る。
fn work_area(anchor: Rect) -> Rect {
    let rect = RECT {
        left: anchor.left,
        top: anchor.top,
        right: anchor.right,
        bottom: anchor.bottom,
    };
    // SAFETY: `rect` は有効
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: `info` は、大きさを入れた有効な書き込み先
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        Rect {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
        }
    } else {
        Rect {
            left: anchor.left - 4000,
            top: anchor.top - 4000,
            right: anchor.left + 4000,
            bottom: anchor.top + 4000,
        }
    }
}

/// 1 行ぶんの文字(UTF-16)。
struct RowText {
    number: Option<Vec<u16>>,
    text: Vec<u16>,
    /// 右に薄く出すもの(キーの名前。なければ、読み)
    side: Vec<u16>,
}

/// 下の 1 行。
struct Footer {
    /// 左に出す、キーの説明や知らせ
    note: Vec<u16>,
    /// 右に出す「候補 n/N」
    count: Vec<u16>,
}

impl Footer {
    fn is_empty(&self) -> bool {
        self.note.is_empty() && self.count.is_empty()
    }
}

/// 窓の中の並び(画像の座標。左上は、影の余白の分だけ内側)。
struct Geometry {
    width: i32,
    height: i32,
    /// 窓の本体(影を除く)
    body: IRect,
}

fn row_texts(lines: &Lines, reading: &str, look: &WindowLook) -> Vec<RowText> {
    let reading = if look.show_reading { reading } else { "" };
    lines
        .rows
        .iter()
        .map(|row| RowText {
            number: row.number.map(|n| wide(&n.to_string())),
            text: wide(&row.text),
            side: wide(row.hint.unwrap_or_else(|| {
                if candidate_layout::shows_reading(&row.text, reading) {
                    reading
                } else {
                    ""
                }
            })),
        })
        .collect()
}

/// 窓の幅(本体)。いちばん長い行に合わせる。
fn measure(dc: HDC, fonts: &Fonts, m: &Metrics, rows: &[RowText], footer: &Footer) -> i32 {
    let numbered = rows.iter().any(|r| r.number.is_some());
    let mut inner = 0;
    for row in rows {
        let mut width = m.left + m.right + text_width(dc, fonts.main, &row.text);
        if numbered {
            width += m.number_width + m.gap;
        }
        let side = text_width(dc, fonts.small, &row.side);
        if side > 0 {
            width += m.reading_gap + side;
        }
        inner = inner.max(width);
    }
    let (note, count) = (
        text_width(dc, fonts.small, &footer.note),
        text_width(dc, fonts.small, &footer.count),
    );
    let gap = if note > 0 && count > 0 { m.hint_gap } else { 0 };
    let footer_width = note + gap + count;
    if footer_width > 0 {
        inner = inner.max(footer_width + m.left + m.right);
    }
    (inner + 2 * (m.border + m.padding)).clamp(m.min_width, m.max_width)
}

/// 下地(窓の中の塗り・選んでいる行・区切り)を作る。文字は、あとで GDI が描く(`draw_texts`)。
fn render(
    m: &Metrics,
    p: &Palette,
    lines: &Lines,
    rows: &[RowText],
    footer: &Footer,
    body_width: i32,
) -> (Geometry, Surface) {
    let footer_height = if footer.is_empty() {
        0
    } else {
        m.footer_height
    };
    let body_height = 2 * (m.border + m.padding) + rows.len() as i32 * m.row_height + footer_height;
    let width = body_width + 2 * m.margin;
    let height = body_height + 2 * m.margin;
    let body = IRect {
        x: m.margin,
        y: m.margin,
        w: body_width,
        h: body_height,
    };
    let mut surface = Surface::new(width as usize, height as usize, p.background);
    let inset = m.border + m.padding;
    let left = body.x + inset;
    let inner_width = body_width - 2 * inset;
    let top = body.y + inset;
    for i in 0..rows.len() {
        let row = IRect {
            x: left,
            y: top + i as i32 * m.row_height,
            w: inner_width,
            h: m.row_height,
        };
        if lines.selected == Some(i) {
            surface.fill_rounded(row, m.row_radius, p.accent);
        }
        if lines.separators.contains(&i) {
            surface.fill_rect(
                IRect {
                    x: left + m.left,
                    y: row.y,
                    w: inner_width - m.left - m.right,
                    h: m.border.max(1),
                },
                p.border,
            );
        }
    }
    (
        Geometry {
            width,
            height,
            body,
        },
        surface,
    )
}

/// 文字を、画像(`dc` に選んである)に描く。フォントごとにまとめて描く(選び直しを減らす)。
#[allow(clippy::too_many_arguments)]
fn draw_texts(
    dc: HDC,
    fonts: &Fonts,
    m: &Metrics,
    p: &Palette,
    lines: &Lines,
    rows: &[RowText],
    footer: &Footer,
    geometry: &Geometry,
) {
    let inset = m.border + m.padding;
    let left = geometry.body.x + inset;
    let inner_width = geometry.body.w - 2 * inset;
    let top = geometry.body.y + inset;
    let numbered = rows.iter().any(|r| r.number.is_some());
    let right_edge = left + inner_width - m.right;
    let colors = |i: usize| {
        if lines.selected == Some(i) {
            (p.on_accent, p.on_accent)
        } else {
            (p.text, p.sub)
        }
    };
    // 行の上端から、文字の上端まで(上下の真ん中)
    let y_of = |i: usize, height: i32| top + i as i32 * m.row_height + (m.row_height - height) / 2;
    // SAFETY: `dc` は有効。選んだフォントは、下で戻す
    let old = unsafe {
        SetBkMode(dc, TRANSPARENT);
        SelectObject(dc, fonts.main.into())
    };
    // 候補の文字(左寄せ)
    // SAFETY: `dc` は有効
    unsafe { SetTextAlign(dc, TA_LEFT | TA_TOP) };
    let x = left + m.left + if numbered { m.number_width + m.gap } else { 0 };
    for (i, row) in rows.iter().enumerate() {
        draw_text(dc, &row.text, x, y_of(i, fonts.main_height), colors(i).0);
    }
    // 番号(左寄せ)・右に薄く出すもの(右寄せ)・「候補 n/N」
    // SAFETY: `dc` は有効
    unsafe { SelectObject(dc, fonts.small.into()) };
    for (i, row) in rows.iter().enumerate() {
        if let Some(number) = &row.number {
            draw_text(
                dc,
                number,
                left + m.left,
                y_of(i, fonts.small_height),
                colors(i).1,
            );
        }
    }
    // SAFETY: `dc` は有効
    unsafe { SetTextAlign(dc, TA_RIGHT | TA_TOP) };
    for (i, row) in rows.iter().enumerate() {
        draw_text(
            dc,
            &row.side,
            right_edge,
            y_of(i, fonts.small_height),
            colors(i).1,
        );
    }
    if !footer.is_empty() {
        let y = top + rows.len() as i32 * m.row_height + (m.footer_height - fonts.small_height) / 2;
        draw_text(dc, &footer.count, right_edge, y, p.sub);
        // SAFETY: `dc` は有効
        unsafe { SetTextAlign(dc, TA_LEFT | TA_TOP) };
        draw_text(dc, &footer.note, left + m.left, y, p.sub);
    }
    // SAFETY: 選んだフォントを戻す
    unsafe { SelectObject(dc, old) };
}

/// 候補ウィンドウ。アプリのスレッドごとに 1 つ。窓は、最初に出すときに作る。
#[derive(Default)]
pub struct CandidateWindow {
    hwnd: Option<HWND>,
    fonts: Fonts,
    /// 縁と影。窓の大きさと色が同じなら、使い回す(毎回の計算を避ける)
    frame: Option<(FrameKey, candidate_paint::Frame)>,
    /// 次に出すときに、窓の下の左に出すもの(「登録しました」やキーの説明)
    note: Option<&'static str>,
    /// 次に出すときに、一番上に足す「もしかして」の候補(送る前の誤変換の知らせ)
    suggestion: Option<String>,
}

/// DC に選んだ、32 ビットの画像。GDI も同じ画素に描くので、画素の参照(`&mut [u32]`)は作らず、写して読み書きする。
/// 手放すと、DC から外して消す(途中で失敗しても、残らない)。
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    /// 前に DC に選んであったもの
    old: HGDIOBJ,
    bits: *mut u32,
    /// 画素の数
    count: usize,
}

impl Canvas {
    /// `dc` に選んだ、`width` × `height` の画像を作る。`dc` は、この画像より長く生きていること。
    fn new(dc: HDC, width: i32, height: i32) -> Result<Canvas, &'static str> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // 負なら、上の行から並ぶ
                biHeight: -height,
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
            unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
                .map_err(|_| "could not create the bitmap")?;
        if bits.is_null() {
            // SAFETY: 上で作ったビットマップ(どの DC にも選んでいない)
            let _ = unsafe { DeleteObject(bitmap.into()) };
            return Err("the bitmap has no pixels");
        }
        // SAFETY: `dc` と `bitmap` は有効。`drop` で戻す
        let old = unsafe { SelectObject(dc, bitmap.into()) };
        Ok(Canvas {
            dc,
            bitmap,
            old,
            bits: bits.cast(),
            count: (width * height) as usize,
        })
    }

    fn write(&mut self, pixels: &[u32]) {
        assert_eq!(pixels.len(), self.count);
        // SAFETY: 溜まっている描画を、先に終わらせるだけ
        let _ = unsafe { GdiFlush() };
        // SAFETY: `bits` は、`count` 個の画素の場所(`new` で作った DIB)。`pixels` とは重ならない
        unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.bits, self.count) };
    }

    fn read(&self, pixels: &mut [u32]) {
        assert_eq!(pixels.len(), self.count);
        // SAFETY: 描いた文字が、画素に入るのを待つ(GDI は、描画を溜めることがある)
        let _ = unsafe { GdiFlush() };
        // SAFETY: `write` と同じ
        unsafe { std::ptr::copy_nonoverlapping(self.bits, pixels.as_mut_ptr(), self.count) };
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: 前のものに戻して、どの DC にも選んでいないビットマップを消す
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

/// 縁と影が同じになる条件。
#[derive(PartialEq)]
struct FrameKey {
    size: (usize, usize),
    body: IRect,
    radius: i32,
    border_width: i32,
    border: Rgb,
    background: Rgb,
    shadow: Shadow,
}

impl CandidateWindow {
    /// 生きている窓(持ち主の窓が閉じると、こちらも消える)。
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
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED,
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

    /// 次に出す窓の下の左に出すものを決める。`None` なら、出さない。
    pub fn set_note(&mut self, note: Option<&'static str>) {
        self.note = note;
    }

    /// 次に出すときから、一番上に「もしかして」の行を足す(`None` で外す)。候補がなくても、この行だけの窓を出せる。
    pub fn set_suggestion(&mut self, suggestion: Option<String>) {
        self.suggestion = suggestion;
    }

    /// 窓が出ているか。
    pub fn is_visible(&self) -> bool {
        // SAFETY: いまある窓の、表示の状態を聞くだけ
        self.live()
            .is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) }.as_bool())
    }

    /// 候補を出す。`anchor` は入力中の文字の位置(画面の座標)。`None` なら、位置は変えず、
    /// 出ている窓の中身だけを直す(出ていなければ、出さない)。
    /// `reading` は、変換中の文節の読み(右に薄く出す)。`look` は、設定の見た目。
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        items: &[String],
        selected: Option<usize>,
        style: Style,
        reading: &str,
        look: &WindowLook,
        anchor: Option<Rect>,
        owner: Option<HWND>,
    ) -> Result<(), &'static str> {
        // 「もしかして」は、候補と予測の窓にだけ足す(短い知らせには足さない)
        let suggestion = self
            .suggestion
            .clone()
            .filter(|_| matches!(style, Style::Conversion | Style::Input { .. }));
        if BROKEN.load(Ordering::Relaxed) || (items.is_empty() && suggestion.is_none()) {
            self.hide();
            return Ok(());
        }
        let hwnd = match anchor {
            Some(_) => self.create(owner)?,
            None => match self.live() {
                // SAFETY: いまある窓の、表示の状態を聞くだけ
                Some(hwnd) if unsafe { IsWindowVisible(hwnd) }.as_bool() => hwnd,
                _ => return Ok(()),
            },
        };
        let mut lines =
            candidate_layout::lines(items, selected, style, usize::from(look.page_size));
        if let Some(text) = &suggestion {
            lines = candidate_layout::with_suggestion(lines, text);
        }
        // SAFETY: 自分の窓の DPI を聞くだけ
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let mut metrics = Metrics::new(look.font_size, look.corner_radius, dpi);
        if style == Style::Mode {
            // 1 文字なので、候補の窓の幅の下限は使わない。行の高さに合わせて、ほぼ正方形にする
            metrics.min_width = metrics.row_height + 2 * (metrics.border + metrics.padding);
        }
        // 前に出した知らせの、消すタイマーが残っていても、この中身は消さない
        // SAFETY: 自分の窓のタイマーを止めるだけ(なければ、何もしない)
        let _ = unsafe { KillTimer(Some(hwnd), HIDE_TIMER) };
        let palette = candidate_look::palette(is_dark(look.theme), &look.accent);
        let rows = row_texts(&lines, reading, look);
        let footer = Footer {
            note: wide(self.note.unwrap_or_default()),
            count: lines.footer.as_deref().map(wide).unwrap_or_default(),
        };

        // SAFETY: 画面の DC を借りて、互換のメモリ DC を作る。どちらも、下で返す
        let screen = unsafe { GetDC(None) };
        // SAFETY: `screen` は、いま借りている有効な DC
        let memory = unsafe { CreateCompatibleDC(Some(screen)) };
        let result = (|| {
            if memory.is_invalid() {
                return Err("could not create a device context");
            }
            self.fonts.ensure(memory, &metrics);
            let body_width = measure(memory, &self.fonts, &metrics, &rows, &footer);
            let (geometry, mut surface) =
                render(&metrics, &palette, &lines, &rows, &footer, body_width);
            self.paint_and_present(
                hwnd,
                screen,
                memory,
                &mut surface,
                &geometry,
                &metrics,
                &palette,
                &lines,
                &rows,
                &footer,
                anchor,
            )
        })();
        // SAFETY: 上で作った・借りたものを返す
        unsafe {
            if !memory.is_invalid() {
                let _ = DeleteDC(memory);
            }
            if !screen.is_invalid() {
                ReleaseDC(None, screen);
            }
        }
        if style == Style::Mode && result.is_ok() {
            // SAFETY: 自分の窓にタイマーを掛ける。時間が来ると、ウィンドウプロシージャが隠す
            if unsafe { SetTimer(Some(hwnd), HIDE_TIMER, MODE_POPUP_MILLIS, None) } == 0 {
                self.hide();
                return Err("could not set the timer");
            }
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_and_present(
        &mut self,
        hwnd: HWND,
        screen: HDC,
        memory: HDC,
        surface: &mut Surface,
        geometry: &Geometry,
        m: &Metrics,
        p: &Palette,
        lines: &Lines,
        rows: &[RowText],
        footer: &Footer,
        anchor: Option<Rect>,
    ) -> Result<(), &'static str> {
        let (width, height) = (geometry.width, geometry.height);
        let mut canvas = Canvas::new(memory, width, height)?;
        canvas.write(&surface.pixels);
        draw_texts(memory, &self.fonts, m, p, lines, rows, footer, geometry);
        // 文字を描いた画素を読み戻す(GDI は、透明度の欄を壊すので、色だけを使う)
        canvas.read(&mut surface.pixels);
        for pixel in &mut surface.pixels {
            *pixel &= 0x00FF_FFFF;
        }
        let shadow = Shadow {
            color: p.shadow,
            opacity: p.shadow_opacity,
            blur: m.shadow_blur as f32,
            dy: m.shadow_dy as f32,
        };
        let key = FrameKey {
            size: (surface.width, surface.height),
            body: geometry.body,
            radius: m.radius,
            border_width: m.border,
            border: p.border,
            background: p.background,
            shadow,
        };
        if self.frame.as_ref().is_none_or(|(k, _)| *k != key) {
            let frame = candidate_paint::frame(
                surface.width,
                surface.height,
                key.body,
                key.radius,
                key.border,
                key.border_width,
                key.background,
                shadow,
            );
            self.frame = Some((key, frame));
        }
        let finished = match &self.frame {
            Some((_, frame)) => candidate_paint::compose(frame, surface),
            None => return Err("no frame"),
        };
        canvas.write(&finished);
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let destination = anchor.map(|anchor| {
            let (x, y) = candidate_layout::place(
                anchor,
                geometry.body.w,
                geometry.body.h,
                work_area(anchor),
            );
            // 影の余白の分だけ、外へ
            POINT {
                x: x - m.margin,
                y: y - m.margin,
            }
        });
        // SAFETY: 自分の窓に、画像を渡す。引数は、どれもこの呼び出しの間、有効
        let updated = unsafe {
            UpdateLayeredWindow(
                hwnd,
                Some(screen),
                destination.as_ref().map(std::ptr::from_ref),
                Some(&size),
                Some(memory),
                Some(&source),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        drop(canvas);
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
    }

    pub fn hide(&mut self) {
        if let Some(hwnd) = self.live() {
            // SAFETY: 自分の窓を隠すだけ
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    /// 窓を壊す(`Deactivate`)。
    pub fn destroy(&mut self) {
        if let Some(hwnd) = self.live() {
            // SAFETY: このスレッドが作った窓
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        self.fonts.release();
        if self.hwnd.take().is_some() {
            let name = class_name();
            // ほかのスレッドの窓が残っていれば、失敗する(そのスレッドが壊すときに、消える)
            // SAFETY: 自分が登録したクラスの名前
            let _ = unsafe { UnregisterClassW(PCWSTR(name.as_ptr()), Some(instance())) };
        }
    }
}

impl Drop for CandidateWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn handle(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // 画像は、`show` が渡す。背景は塗らない
        WM_ERASEBKGND => LRESULT(1),
        // モードの知らせは、時間が来たら隠す
        WM_TIMER if wparam.0 == HIDE_TIMER => {
            // SAFETY: 自分の窓のタイマーを止めて、隠す
            unsafe {
                let _ = KillTimer(Some(hwnd), HIDE_TIMER);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        // クリックしても、アプリからフォーカスを奪わない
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
        crate::log::write("panic in the candidate window; it will not be shown again");
        // SAFETY: 自分の窓を隠す
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        LRESULT(0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実際に窓を作る(登録も、サーバーも要らない)。画面のない環境では、作れないことがあるので、そのときは何もしない。
    #[test]
    fn the_window_can_be_shown_updated_hidden_and_destroyed() {
        let mut window = CandidateWindow::default();
        let look = WindowLook::default();
        let items: Vec<String> = (1..=12).map(|i| format!("候補{i}")).collect();
        let anchor = Rect {
            left: 100,
            top: 100,
            right: 120,
            bottom: 120,
        };
        // 出ていないときに、位置なしで呼んでも、作らない
        window
            .show(
                &items,
                Some(0),
                Style::Conversion,
                "よみ",
                &look,
                None,
                None,
            )
            .unwrap();
        assert!(window.live().is_none());
        if window
            .show(
                &items,
                Some(0),
                Style::Conversion,
                "よみ",
                &look,
                Some(anchor),
                None,
            )
            .is_err()
        {
            return;
        }
        assert!(window.live().is_some());
        window
            .show(
                &items,
                Some(10),
                Style::Conversion,
                "よみ",
                &look,
                None,
                None,
            )
            .unwrap();
        // 入力中の窓(区切りとキーの名前)も、暗い配色・大きい文字・角なしでも出せる
        let style = Style::Input {
            prediction_start: 2,
        };
        let dark = WindowLook {
            theme: Theme::Dark,
            font_size: 22,
            corner_radius: 0,
            page_size: 3,
            show_reading: false,
            ..WindowLook::default()
        };
        window
            .show(&items[..5], None, style, "", &dark, None, None)
            .unwrap();
        window
            .show(
                &items,
                Some(4),
                Style::Conversion,
                "よみ",
                &dark,
                None,
                None,
            )
            .unwrap();
        window.hide();
        // 候補が空なら、隠す
        window
            .show(&[], None, Style::Conversion, "", &look, Some(anchor), None)
            .unwrap();
        window.destroy();
        assert!(window.live().is_none());
        // 壊したあとも、また出せる
        window
            .show(
                &items,
                Some(0),
                Style::Conversion,
                "よみ",
                &look,
                Some(anchor),
                None,
            )
            .unwrap();
        assert!(window.live().is_some());
    }

    /// 目で見て確かめるための試験(`--ignored`)。窓を 2 つ(明るい・暗い)60 秒出す。その間に、画面を撮る。
    #[test]
    #[ignore = "画面に窓を出す。目で見る用"]
    fn show_for_a_screenshot() {
        let items: Vec<String> = [
            "日本語",
            "二本後",
            "ニホンゴ",
            "にほんご",
            "日本誤",
            "二本語",
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        let mut windows = Vec::new();
        for (i, theme) in [Theme::Light, Theme::Dark].into_iter().enumerate() {
            let mut window = CandidateWindow::default();
            let look = WindowLook {
                theme,
                show_reading: true,
                ..WindowLook::default()
            };
            let at = 100 + i as i32 * 320;
            let anchor = Rect {
                left: at,
                top: 100,
                right: at + 4,
                bottom: 124,
            };
            window
                .show(
                    &items,
                    Some(1),
                    Style::Conversion,
                    "にほんご",
                    &look,
                    Some(anchor),
                    None,
                )
                .unwrap();
            windows.push(window);
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
    }

    /// 窓を出す時間を測る(`--ignored --nocapture`。`--release` で測る)。
    #[test]
    #[ignore = "時間を測る用"]
    fn time_showing_the_window() {
        let items: Vec<String> = (1..=9).map(|i| format!("変換候補の例{i}")).collect();
        let look = WindowLook {
            show_reading: true,
            ..WindowLook::default()
        };
        let anchor = Rect {
            left: 300,
            top: 300,
            right: 304,
            bottom: 324,
        };
        let mut window = CandidateWindow::default();
        let t = std::time::Instant::now();
        window
            .show(
                &items,
                Some(0),
                Style::Conversion,
                "よみ",
                &look,
                Some(anchor),
                None,
            )
            .unwrap();
        println!("first show (creates the window): {:?}", t.elapsed());
        let n = 200;
        let mut times = Vec::new();
        for i in 0..n {
            let t = std::time::Instant::now();
            window
                .show(
                    &items,
                    Some(i % 9),
                    Style::Conversion,
                    "よみ",
                    &look,
                    Some(anchor),
                    None,
                )
                .unwrap();
            times.push(t.elapsed());
        }
        times.sort();
        println!(
            "show: median {:?}, p95 {:?}, max {:?}",
            times[n / 2],
            times[n * 95 / 100],
            times[n - 1]
        );
    }
}
