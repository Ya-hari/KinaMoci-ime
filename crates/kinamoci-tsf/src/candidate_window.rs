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
//! すりガラスは `candidate_glass.rs`(裏にぼかしの窓を置く)、なめらかな動きの計算は `candidate_motion.rs`。
//! どちらも、設定・Windows の設定・Windows の版のどれかで使えなければ、使わない(透けない窓を、いちどに出す)。
//!
//! 窓は、フォーカスを取らない(`WS_EX_NOACTIVATE`)。アプリの窓を持ち主にして、その手前に出す。
//! マウスでの選択は、まだない(キーで選ぶ)。

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kinamoci_ipc::ime::WindowLook;
use kinamoci_ipc::settings::Theme;
use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetQueueStatus,
    GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST, IsWindow, IsWindowVisible, KillTimer,
    MA_NOACTIVATE, PostMessageW, QS_KEY, RegisterClassExW, SPI_GETCLIENTAREAANIMATION, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, ULW_ALPHA,
    UnregisterClassW, UpdateLayeredWindow, WM_APP, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_TIMER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::candidate_glass::{self, Glass};
use crate::candidate_layout::{self, Lines, Rect, Style};
use crate::candidate_look::{self, Metrics, Palette, Rgb};
use crate::candidate_motion;
use crate::candidate_paint::{self, Frame, IRect, Shadow, Surface};
use crate::com::module;

/// ウィンドウプロシージャの中で、パニックした。以後、窓は出さない。
static BROKEN: AtomicBool = AtomicBool::new(false);

/// モードの知らせ(`Style::Mode`)を消すタイマーの番号と、出しておく時間(ミリ秒)。
const HIDE_TIMER: usize = 1;
const MODE_POPUP_MILLIS: u32 = 1000;
/// なめらかな動きの、次の 1 枚を描く合図([`Ticker`] が送る)。
const MOTION_MESSAGE: u32 = WM_APP + 1;
/// すりガラスのときの、背景の不透明度。小さいほど透けるが、文字が読みにくくなる。
const GLASS_OPACITY: f32 = 0.65;

fn glass_opacity() -> f32 {
    // 濃さを見比べる試験のため
    #[cfg(test)]
    if let Some(value) = std::env::var("KINAMOCI_GLASS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return value;
    }
    GLASS_OPACITY
}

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
#[derive(Clone, PartialEq)]
struct RowText {
    number: Option<Vec<u16>>,
    text: Vec<u16>,
    /// 右に薄く出すもの(キーの名前。なければ、読み)
    side: Vec<u16>,
}

/// どの行を、選んでいる色で描くか。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Picked {
    Row(Option<usize>),
    /// 全部(帯が動くとき、帯の中に見せる絵)
    All,
}

impl Picked {
    fn contains(self, row: usize) -> bool {
        self == Picked::All || self == Picked::Row(Some(row))
    }
}

/// 下の 1 行。
#[derive(Clone, PartialEq)]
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
#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    width: i32,
    height: i32,
    /// 窓の本体(影を除く)
    body: IRect,
}

impl Geometry {
    fn new(m: &Metrics, rows: usize, footer: &Footer, body_width: i32) -> Geometry {
        let footer_height = if footer.is_empty() {
            0
        } else {
            m.footer_height
        };
        let body_height = 2 * (m.border + m.padding) + rows as i32 * m.row_height + footer_height;
        Geometry {
            width: body_width + 2 * m.margin,
            height: body_height + 2 * m.margin,
            body: IRect {
                x: m.margin,
                y: m.margin,
                w: body_width,
                h: body_height,
            },
        }
    }

    /// 上から `i` 番目の行。
    fn row(&self, m: &Metrics, i: usize) -> IRect {
        let inset = m.border + m.padding;
        IRect {
            x: self.body.x + inset,
            y: self.body.y + inset + i as i32 * m.row_height,
            w: self.body.w - 2 * inset,
            h: m.row_height,
        }
    }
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
fn render(m: &Metrics, p: &Palette, lines: &Lines, geometry: &Geometry, picked: Picked) -> Surface {
    let background = match picked {
        Picked::All => p.accent,
        Picked::Row(_) => p.background,
    };
    let mut surface = Surface::new(
        geometry.width as usize,
        geometry.height as usize,
        background,
    );
    for i in 0..lines.rows.len() {
        let row = geometry.row(m, i);
        if picked == Picked::Row(Some(i)) {
            surface.fill_rounded(row, m.row_radius, p.accent);
        }
        if lines.separators.contains(&i) {
            surface.fill_rect(
                IRect {
                    x: row.x + m.left,
                    y: row.y,
                    w: row.w - m.left - m.right,
                    h: m.border.max(1),
                },
                p.border,
            );
        }
    }
    surface
}

/// 文字を、画像(`dc` に選んである)に描く。フォントごとにまとめて描く(選び直しを減らす)。
#[allow(clippy::too_many_arguments)]
fn draw_texts(
    dc: HDC,
    fonts: &Fonts,
    m: &Metrics,
    p: &Palette,
    picked: Picked,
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
        if picked.contains(i) {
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
    frame: Option<(FrameKey, Rc<Frame>)>,
    /// すりガラスの、裏の窓
    glass: Glass,
    /// 前に出した中身(選んでいる行だけが変わったときに、帯を滑らせる)
    last: Option<Shown>,
    /// 次に出すときに、窓の下の左に出すもの(「登録しました」やキーの説明)
    note: Option<&'static str>,
    /// 次に出すときに、一番上に足す「もしかして」の候補(送る前の誤変換の知らせ)
    suggestion: Option<String>,
}

/// 出した中身のうち、帯を滑らせてよいかを決めるもの。
struct Shown {
    rows: Vec<RowText>,
    geometry: Geometry,
    selected: Option<usize>,
}

/// 1 回の `show` で決まる、中身と見た目。
struct Content<'a> {
    metrics: Metrics,
    palette: Palette,
    lines: &'a Lines,
    rows: Vec<RowText>,
    footer: Footer,
    /// 裏の窓の角(すりガラスを使うとき)
    glass: Option<candidate_glass::Corner>,
    /// なめらかに動かすか
    smooth: bool,
}

/// 帯が滑っている間に使う絵。
struct Slide {
    frame: Rc<Frame>,
    normal: Surface,
    picked: Surface,
    from: IRect,
    to: IRect,
    row_radius: i32,
}

impl Slide {
    fn pixels(&self, at: f32) -> Vec<u32> {
        let band = candidate_motion::band(self.from, self.to, at);
        let surface = candidate_paint::with_band(&self.normal, &self.picked, band, self.row_radius);
        candidate_paint::compose(&self.frame, &surface)
    }
}

enum Kind {
    /// 窓が、うっすら現れる
    Fade,
    /// 選んでいる行の帯が、次の行へ滑る
    Slide(Slide),
}

/// 画面の書き換えのたびに、窓へ `MOTION_MESSAGE` を送る、別のスレッド。手放すと、止まる。
///
/// `SetTimer` は約 16 ミリ秒ごとにしか動かず、画面の書き換えとも揃わないので、カクカクして見える。
/// 書き換えを待つ `DwmFlush` は、待つ間スレッドを止めるので、アプリのスレッドでは呼ばない。
struct Ticker {
    running: Arc<AtomicBool>,
    /// 送った合図を、窓がまだ受け取っていない(溜めない)
    waiting: Arc<AtomicBool>,
}

impl Ticker {
    /// 長くても `limit` で、自分で終わる。始められなければ `None`。
    fn start(hwnd: HWND, limit: Duration) -> Option<Ticker> {
        // スレッドの動いている間に DLL が外されると、アプリが落ちる
        if !crate::mode_query::pin_module() {
            return None;
        }
        let ticker = Ticker {
            running: Arc::new(AtomicBool::new(true)),
            waiting: Arc::new(AtomicBool::new(false)),
        };
        let (running, waiting) = (Arc::clone(&ticker.running), Arc::clone(&ticker.waiting));
        let window = hwnd.0 as isize;
        let end = Instant::now() + limit;
        std::thread::Builder::new()
            .name("kinamoci-motion".to_string())
            .spawn(move || {
                while running.load(Ordering::Relaxed) && Instant::now() < end {
                    // SAFETY: 次の書き換えまで、このスレッドが待つだけ
                    if unsafe { DwmFlush() }.is_err() {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    if waiting.swap(true, Ordering::Relaxed) {
                        continue;
                    }
                    // SAFETY: 合図を送るだけ。窓がもうなければ、失敗して終わる
                    let sent = unsafe {
                        PostMessageW(
                            Some(HWND(window as *mut c_void)),
                            MOTION_MESSAGE,
                            WPARAM(0),
                            LPARAM(0),
                        )
                    };
                    if sent.is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(ticker)
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// 動いている途中の窓。続きは、`MOTION_MESSAGE` のたびに描く([`step_motion`])。
struct Motion {
    hwnd: HWND,
    started: Instant,
    kind: Kind,
    ticker: Ticker,
}

impl Motion {
    fn total(&self) -> Duration {
        self.kind.total()
    }
}

impl Kind {
    fn total(&self) -> Duration {
        match self {
            Kind::Fade => candidate_motion::FADE,
            Kind::Slide(_) => candidate_motion::SLIDE,
        }
    }
}

thread_local! {
    /// このスレッドの、動いている途中の窓
    static MOTIONS: RefCell<Vec<Motion>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// 動きの 1 枚を描いた時刻(滑らかさを測る試験のため)
    static FRAMES: RefCell<Vec<Instant>> = const { RefCell::new(Vec::new()) };
}

fn take_motion(hwnd: HWND) -> Option<Motion> {
    MOTIONS
        .try_with(|slot| {
            let mut slot = slot.try_borrow_mut().ok()?;
            let at = slot.iter().position(|m| m.hwnd == hwnd)?;
            Some(slot.swap_remove(at))
        })
        .ok()
        .flatten()
}

fn keep_motion(motion: Motion) -> bool {
    MOTIONS
        .try_with(|slot| slot.try_borrow_mut().map(|mut s| s.push(motion)).is_ok())
        .unwrap_or(false)
}

/// 動きを途中でやめる(次の絵を出すとき、隠すとき、壊すとき)。帯が滑っていたら、いま見えている場所を返す。
fn stop_motion(hwnd: HWND) -> Option<IRect> {
    let motion = take_motion(hwnd)?;
    let at = candidate_motion::progress(motion.started.elapsed(), motion.total());
    match motion.kind {
        Kind::Slide(slide) => Some(candidate_motion::band(slide.from, slide.to, at)),
        Kind::Fade => None,
    }
}

/// 続きを、画面の書き換えに合わせて描き始める。始められなければ、すぐに終わりの形にする。
fn start_motion(hwnd: HWND, kind: Kind) {
    // 描く側が遅れても、終わりの 1 枚までは、合図を送る
    let started = Ticker::start(hwnd, kind.total() + Duration::from_millis(500));
    match started {
        Some(ticker) => {
            keep_motion(Motion {
                hwnd,
                started: Instant::now(),
                kind,
                ticker,
            });
        }
        None => {
            let _ = draw_motion(hwnd, &kind, 1.0);
        }
    }
}

fn draw_motion(hwnd: HWND, kind: &Kind, at: f32) -> Result<(), &'static str> {
    match kind {
        Kind::Fade => {
            let opacity = candidate_motion::opacity(at);
            let blend = blend(opacity);
            if let Some(glass) = linked_glass(hwnd) {
                candidate_glass::set_opacity(glass, opacity);
            }
            // SAFETY: 自分の窓の、全体の不透明度だけを変える(絵と場所は、そのまま)
            unsafe {
                UpdateLayeredWindow(
                    hwnd,
                    None,
                    None,
                    None,
                    None,
                    None,
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
            }
            .map_err(|_| "could not fade the window")
        }
        Kind::Slide(slide) => {
            let pixels = slide.pixels(at);
            let (width, height) = (slide.normal.width as i32, slide.normal.height as i32);
            with_memory_dc(|screen, memory| {
                let mut canvas = Canvas::new(memory, width, height)?;
                canvas.write(&pixels);
                present(hwnd, screen, &canvas, (width, height), None, 255)
            })
        }
    }
}

/// 動きの、次の 1 枚を描く。終わったら、合図を止める。
fn step_motion(hwnd: HWND) {
    let Some(motion) = take_motion(hwnd) else {
        return;
    };
    motion.ticker.waiting.store(false, Ordering::Relaxed);
    // 打ったキーが待っていれば、そちらが先(この 1 枚は飛ばす)。上の 16 ビットが、いま待っているもの
    // SAFETY: このスレッドの、待っている入力の種類を聞くだけ
    if unsafe { GetQueueStatus(QS_KEY) } >> 16 != 0 && motion.started.elapsed() < motion.total() {
        keep_motion(motion);
        return;
    }
    #[cfg(test)]
    FRAMES.with(|f| f.borrow_mut().push(Instant::now()));
    let at = candidate_motion::progress(motion.started.elapsed(), motion.total());
    if draw_motion(hwnd, &motion.kind, at).is_ok() && at < 1.0 {
        keep_motion(motion);
    }
}

/// Windows の「アニメーション効果」が入っているか(アクセシビリティ → 視覚効果)。
fn animations_enabled() -> bool {
    let mut on = BOOL(0);
    // SAFETY: `on` は、有効な書き込み先
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && on.as_bool()
}

fn blend(opacity: u8) -> BLENDFUNCTION {
    BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: opacity,
        AlphaFormat: AC_SRC_ALPHA as u8,
    }
}

/// 画面の DC と、互換のメモリ DC を借りて、`work` をする。どちらも、終わったら返す。
fn with_memory_dc<T>(
    work: impl FnOnce(HDC, HDC) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    // SAFETY: 画面の DC を借りて、互換のメモリ DC を作る。どちらも、下で返す
    let screen = unsafe { GetDC(None) };
    // SAFETY: `screen` は、いま借りている有効な DC
    let memory = unsafe { CreateCompatibleDC(Some(screen)) };
    let result = if memory.is_invalid() {
        Err("could not create a device context")
    } else {
        work(screen, memory)
    };
    // SAFETY: 上で作った・借りたものを返す
    unsafe {
        if !memory.is_invalid() {
            let _ = DeleteDC(memory);
        }
        if !screen.is_invalid() {
            ReleaseDC(None, screen);
        }
    }
    result
}

/// 画像を、窓に渡す。`destination` が `None` なら、場所は変えない。
fn present(
    hwnd: HWND,
    screen: HDC,
    canvas: &Canvas,
    (width, height): (i32, i32),
    destination: Option<POINT>,
    opacity: u8,
) -> Result<(), &'static str> {
    let size = SIZE {
        cx: width,
        cy: height,
    };
    let source = POINT { x: 0, y: 0 };
    let blend = blend(opacity);
    // SAFETY: 自分の窓に、画像を渡す。引数は、どれもこの呼び出しの間、有効
    unsafe {
        UpdateLayeredWindow(
            hwnd,
            Some(screen),
            destination.as_ref().map(std::ptr::from_ref),
            Some(&size),
            Some(canvas.dc),
            Some(&source),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }
    .map_err(|_| "could not update the window")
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
    glass: Option<candidate_paint::Glass>,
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
        let dark = is_dark(look.theme);
        // すりガラスは、候補と予測の窓だけ(短い知らせは、すぐ消えるので付けない)
        let glass = (look.frosted_glass && style != Style::Mode && candidate_glass::available())
            .then(|| candidate_glass::corner(metrics.radius, metrics.border, dpi))
            .filter(|corner| self.glass.prepare(owner, dark, *corner));
        let mut content = Content {
            palette: candidate_look::palette(dark, &look.accent),
            rows: row_texts(&lines, reading, look),
            footer: Footer {
                note: wide(self.note.unwrap_or_default()),
                count: lines.footer.as_deref().map(wide).unwrap_or_default(),
            },
            lines: &lines,
            metrics,
            glass,
            smooth: look.smooth_motion && style != Style::Mode && animations_enabled(),
        };
        let midway = stop_motion(hwnd);
        let mut result = self.paint_and_present(hwnd, &content, anchor, midway);
        if result == Ok(false) {
            // 裏の窓を出せなかった。透けない窓で、描き直す
            content.glass = None;
            result = self.paint_and_present(hwnd, &content, anchor, None);
        }
        let result = result.map(|_| ());
        if content.glass.is_none() || result.is_err() {
            self.glass.hide();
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

    /// 文字まで描いた下地を作る。
    fn draw(
        &self,
        canvas: &mut Canvas,
        content: &Content,
        geometry: &Geometry,
        picked: Picked,
    ) -> Surface {
        let (m, p) = (&content.metrics, &content.palette);
        let mut surface = render(m, p, content.lines, geometry, picked);
        canvas.write(&surface.pixels);
        draw_texts(
            canvas.dc,
            &self.fonts,
            m,
            p,
            picked,
            &content.rows,
            &content.footer,
            geometry,
        );
        // 文字を描いた画素を読み戻す(GDI は、透明度の欄を壊すので、色だけを使う)
        canvas.read(&mut surface.pixels);
        for pixel in &mut surface.pixels {
            *pixel &= 0x00FF_FFFF;
        }
        surface
    }

    /// 縁と影。大きさと色が同じなら、前に作ったものを使う。
    fn frame(&mut self, content: &Content, geometry: &Geometry) -> Rc<Frame> {
        let (m, p) = (&content.metrics, &content.palette);
        let body = geometry.body;
        let key = FrameKey {
            size: (geometry.width as usize, geometry.height as usize),
            body,
            radius: m.radius,
            border_width: m.border,
            border: p.border,
            background: p.background,
            shadow: Shadow {
                color: p.shadow,
                opacity: p.shadow_opacity,
                blur: m.shadow_blur as f32,
                dy: m.shadow_dy as f32,
            },
            glass: content.glass.map(|corner| candidate_paint::Glass {
                area: IRect {
                    x: body.x + corner.inset,
                    y: body.y + corner.inset,
                    w: body.w - 2 * corner.inset,
                    h: body.h - 2 * corner.inset,
                },
                radius: corner.radius,
                opacity: glass_opacity(),
                feather: if corner.rounder { 2 * m.padding } else { 0 },
            }),
        };
        if let Some((_, frame)) = self.frame.as_ref().filter(|(k, _)| *k == key) {
            return Rc::clone(frame);
        }
        let frame = Rc::new(candidate_paint::frame(
            key.size.0,
            key.size.1,
            key.body,
            key.radius,
            key.border,
            key.border_width,
            key.background,
            key.shadow,
            key.glass,
        ));
        self.frame = Some((key, Rc::clone(&frame)));
        frame
    }

    /// 描いて、窓に渡して、出す。`midway` は、滑っている途中だった帯の場所(そこから続ける)。裏の窓を出せなかったら `Ok(false)`(呼ぶ側が、透けない窓で描き直す)。
    fn paint_and_present(
        &mut self,
        hwnd: HWND,
        content: &Content,
        anchor: Option<Rect>,
        midway: Option<IRect>,
    ) -> Result<bool, &'static str> {
        let m = &content.metrics;
        // SAFETY: 自分の窓の、表示の状態を聞くだけ
        let was_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        let last = self.last.take().filter(|_| was_visible);
        let (motion, opacity) = with_memory_dc(|screen, memory| {
            self.fonts.ensure(memory, m);
            let body_width = measure(memory, &self.fonts, m, &content.rows, &content.footer);
            let geometry = Geometry::new(m, content.rows.len(), &content.footer, body_width);
            let frame = self.frame(content, &geometry);
            let mut canvas = Canvas::new(memory, geometry.width, geometry.height)?;
            let selected = content.lines.selected;
            // 同じ並びのまま、選んでいる行だけが変わったら、帯を滑らせる
            let slide = last
                .filter(|l| content.smooth && l.geometry == geometry && l.rows == content.rows)
                .and_then(|l| {
                    let to = geometry.row(m, selected?);
                    Some((midway.unwrap_or(geometry.row(m, l.selected?)), to))
                })
                .filter(|(from, to)| from != to);
            let (pixels, opacity, motion) = if let Some((from, to)) = slide {
                let slide = Slide {
                    frame,
                    normal: self.draw(&mut canvas, content, &geometry, Picked::Row(None)),
                    picked: self.draw(&mut canvas, content, &geometry, Picked::All),
                    from,
                    to,
                    row_radius: m.row_radius,
                };
                let at = candidate_motion::progress(Default::default(), candidate_motion::SLIDE);
                (slide.pixels(at), 255, Some(Kind::Slide(slide)))
            } else {
                let surface = self.draw(&mut canvas, content, &geometry, Picked::Row(selected));
                let pixels = candidate_paint::compose(&frame, &surface);
                if content.smooth && !was_visible {
                    let at = candidate_motion::progress(Default::default(), candidate_motion::FADE);
                    (pixels, candidate_motion::opacity(at), Some(Kind::Fade))
                } else {
                    (pixels, 255, None)
                }
            };
            canvas.write(&pixels);
            let destination = anchor.map(|anchor| {
                let body = geometry.body;
                let (x, y) = candidate_layout::place(anchor, body.w, body.h, work_area(anchor));
                // 影の余白の分だけ、外へ
                POINT {
                    x: x - m.margin,
                    y: y - m.margin,
                }
            });
            let size = (geometry.width, geometry.height);
            present(hwnd, screen, &canvas, size, destination, opacity)?;
            self.last = Some(Shown {
                rows: content.rows.clone(),
                geometry,
                selected,
            });
            Ok((motion, opacity))
        })?;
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
        .map_err(|_| "could not show the window")?;
        if let Some(corner) = content.glass {
            let mut rect = RECT::default();
            // SAFETY: 自分の窓の場所を聞くだけ
            let read = unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok();
            let inset = m.margin + corner.inset;
            let area = RECT {
                left: rect.left + inset,
                top: rect.top + inset,
                right: rect.right - inset,
                bottom: rect.bottom - inset,
            };
            if !read || !self.glass.place(hwnd, area, opacity) {
                return Ok(false);
            }
        }
        link_glass(hwnd, self.glass.window());
        if let Some(kind) = motion {
            start_motion(hwnd, kind);
        }
        Ok(true)
    }

    pub fn hide(&mut self) {
        if let Some(hwnd) = self.live() {
            stop_motion(hwnd);
            // SAFETY: 自分の窓を隠すだけ
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
        self.glass.hide();
        self.last = None;
    }

    /// 窓を壊す(`Deactivate`)。
    pub fn destroy(&mut self) {
        self.glass.destroy();
        self.last = None;
        if let Some(hwnd) = self.hwnd {
            // 窓が先に消えていても(持ち主の窓が閉じた)、動きの途中の絵は捨てる
            take_motion(hwnd);
        }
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

/// 裏の窓を、候補の窓に覚えさせる(ウィンドウプロシージャだけで、両方を隠せるように)。
fn link_glass(hwnd: HWND, glass: Option<HWND>) {
    // SAFETY: 自分の窓の、自由に使ってよい欄に、数を書くだけ
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, glass.map_or(0, |g| g.0 as isize)) };
}

/// 覚えさせた裏の窓。
fn linked_glass(hwnd: HWND) -> Option<HWND> {
    // SAFETY: 自分の窓の欄を読むだけ
    let glass = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    (glass != 0).then_some(HWND(glass as *mut c_void))
}

/// 候補の窓と、覚えさせた裏の窓を隠す。
fn hide_both(hwnd: HWND) {
    // SAFETY: 自分の窓の欄を読んで、隠すだけ。裏の窓が、もうなければ、何も起きない
    unsafe {
        if let Some(glass) = linked_glass(hwnd) {
            let _ = ShowWindow(glass, SW_HIDE);
        }
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn handle(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // 画像は、`show` が渡す。背景は塗らない
        WM_ERASEBKGND => LRESULT(1),
        // モードの知らせは、時間が来たら隠す
        WM_TIMER if wparam.0 == HIDE_TIMER => {
            // SAFETY: 自分の窓のタイマーを止める
            let _ = unsafe { KillTimer(Some(hwnd), HIDE_TIMER) };
            hide_both(hwnd);
            LRESULT(0)
        }
        MOTION_MESSAGE => {
            step_motion(hwnd);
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
        hide_both(hwnd);
        LRESULT(0)
    })
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};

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

    /// 溜まっているメッセージ(タイマーなど)を処理しながら、`time` だけ待つ。
    fn pump(time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            let mut message = MSG::default();
            // SAFETY: このスレッドのメッセージを取り出して、窓に渡すだけ
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn moving(hwnd: HWND) -> bool {
        MOTIONS.with(|slot| slot.borrow().iter().any(|m| m.hwnd == hwnd))
    }

    #[test]
    fn a_motion_ends_by_itself_and_stops_when_the_window_hides() {
        let mut window = CandidateWindow::default();
        let look = WindowLook {
            frosted_glass: true,
            smooth_motion: true,
            ..WindowLook::default()
        };
        let items: Vec<String> = (1..=5).map(|i| format!("候補{i}")).collect();
        let anchor = Rect {
            left: 100,
            top: 100,
            right: 120,
            bottom: 120,
        };
        let show = |window: &mut CandidateWindow, selected| {
            window.show(
                &items,
                Some(selected),
                Style::Conversion,
                "",
                &look,
                Some(anchor),
                None,
            )
        };
        // 画面のない環境や、Windows のアニメーション効果がオフのときは、試せない
        if show(&mut window, 0).is_err() || !animations_enabled() {
            return;
        }
        let hwnd = window.live().unwrap();
        assert!(moving(hwnd), "現れる動きが始まる");
        // 動きの途中でも、次のキーで、選択はすぐ移る。やがて、自分で終わる
        show(&mut window, 1).unwrap();
        assert!(moving(hwnd));
        // 途中で、次の行が選ばれたら、帯は、いま見えている所から続ける
        pump(Duration::from_millis(30));
        let midway = stop_motion(hwnd).unwrap();
        let motion_from = |hwnd| {
            MOTIONS.with(|slot| {
                let slot = slot.borrow();
                match &slot.iter().find(|m| m.hwnd == hwnd).unwrap().kind {
                    Kind::Slide(slide) => slide.from,
                    Kind::Fade => panic!("滑る動きのはず"),
                }
            })
        };
        show(&mut window, 0).unwrap();
        pump(Duration::from_millis(400));
        show(&mut window, 2).unwrap();
        let start = motion_from(hwnd);
        assert!(midway.y > start.y);
        pump(Duration::from_millis(40));
        show(&mut window, 1).unwrap();
        assert!(motion_from(hwnd).y > start.y);
        pump(Duration::from_millis(400));
        assert!(!moving(hwnd), "動きは、終わったら止まる");
        // 同じ中身を出し直しただけでは、動かない
        show(&mut window, 1).unwrap();
        assert!(!moving(hwnd));
        show(&mut window, 3).unwrap();
        assert!(moving(hwnd));
        window.hide();
        assert!(!moving(hwnd) && !window.is_visible());
        let glass = window.glass.window();
        // SAFETY: 窓の、表示の状態を聞くだけ
        assert!(glass.is_none_or(|g| !unsafe { IsWindowVisible(g) }.as_bool()));
        show(&mut window, 0).unwrap();
        window.destroy();
        assert!(!moving(hwnd) && window.glass.window().is_none());
    }

    #[test]
    fn nothing_moves_and_nothing_is_behind_when_both_are_off() {
        let mut window = CandidateWindow::default();
        let look = WindowLook::default();
        assert!(!look.frosted_glass && !look.smooth_motion);
        let items = vec!["今日".to_string(), "京".to_string()];
        let anchor = Rect {
            left: 100,
            top: 100,
            right: 120,
            bottom: 120,
        };
        for selected in [0, 1] {
            let shown = window.show(
                &items,
                Some(selected),
                Style::Conversion,
                "",
                &look,
                Some(anchor),
                None,
            );
            if shown.is_err() {
                return;
            }
            assert!(!moving(window.live().unwrap()));
            assert!(window.glass.window().is_none());
        }
    }

    /// 試験で使う見た目。`glass`・`motion` を決めて、ほかは既定。
    fn look_with(glass: bool, motion: bool) -> WindowLook {
        WindowLook {
            show_reading: true,
            frosted_glass: glass,
            smooth_motion: motion,
            ..WindowLook::default()
        }
    }

    /// 目で見て確かめるための試験(`--ignored`)。いろいろな見た目の窓を、12 秒出す。その間に、画面を撮る。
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
        let looks = [
            (Theme::Light, 8, true),
            (Theme::Dark, 8, true),
            (Theme::Light, 16, true),
            (Theme::Light, 0, true),
            (Theme::Light, 8, false),
        ];
        for (i, (theme, corner_radius, glass)) in looks.into_iter().enumerate() {
            let mut window = CandidateWindow::default();
            let look = WindowLook {
                theme,
                corner_radius,
                ..look_with(glass, true)
            };
            let at = 100 + i as i32 * 260;
            let anchor = Rect {
                left: at,
                top: 100,
                right: at + 4,
                bottom: 124,
            };
            // 途中で大きさが変わっても、ぼかしが残ることも見る
            for (rows, selected) in [(3, 0), (items.len(), 0), (items.len(), 1)] {
                window
                    .show(
                        &items[..rows],
                        Some(selected),
                        Style::Conversion,
                        "にほんご",
                        &look,
                        Some(anchor),
                        None,
                    )
                    .unwrap();
            }
            windows.push(window);
        }
        pump(Duration::from_secs(12));
    }

    /// 窓を出す時間を測る(`--ignored --nocapture`。`--release` で測る)。すりガラスと動きの、あり・なしを、交互に。
    #[test]
    #[ignore = "時間を測る用"]
    fn time_showing_the_window() {
        let items: Vec<String> = (1..=9).map(|i| format!("変換候補の例{i}")).collect();
        let anchor = Rect {
            left: 300,
            top: 300,
            right: 304,
            bottom: 324,
        };
        let mut rows: Vec<_> = [(false, false), (true, false), (false, true), (true, true)]
            .into_iter()
            .map(|(glass, motion)| {
                let window = CandidateWindow::default();
                (window, look_with(glass, motion), Vec::new(), Vec::new())
            })
            .collect();
        for i in 0..240 {
            for (window, look, first, times) in &mut rows {
                if i % 40 == 0 {
                    window.hide();
                }
                let t = Instant::now();
                window
                    .show(
                        &items,
                        Some(i % 9),
                        Style::Conversion,
                        "よみ",
                        look,
                        Some(anchor),
                        None,
                    )
                    .unwrap();
                let took = t.elapsed();
                if i % 40 == 0 {
                    first.push(took);
                } else {
                    times.push(took);
                }
                pump(Duration::from_millis(3));
            }
        }
        for (_, look, mut first, mut times) in rows {
            first.sort();
            times.sort();
            let n = times.len();
            println!(
                "glass {:5} motion {:5}: move median {:?}, p95 {:?}, max {:?}; open median {:?}, max {:?}",
                look.frosted_glass,
                look.smooth_motion,
                times[n / 2],
                times[n * 95 / 100],
                times[n - 1],
                first[first.len() / 2],
                first[first.len() - 1],
            );
        }
    }

    /// 動きの、1 枚ごとの間隔を測る(`--ignored --nocapture`。`--release` で測る)。
    #[test]
    #[ignore = "時間を測る用"]
    fn time_between_frames() {
        let items: Vec<String> = (1..=9).map(|i| format!("変換候補の例{i}")).collect();
        let anchor = Rect {
            left: 300,
            top: 300,
            right: 304,
            bottom: 324,
        };
        let mut window = CandidateWindow::default();
        for (name, open) in [("open", true), ("move", false)] {
            let (mut gaps, mut counts) = (Vec::new(), Vec::new());
            for i in 0..20 {
                if open {
                    window.hide();
                }
                FRAMES.with(|f| f.borrow_mut().clear());
                let look = look_with(true, true);
                let (style, reading) = (Style::Conversion, "よみ");
                window
                    .show(
                        &items,
                        Some(i % 9),
                        style,
                        reading,
                        &look,
                        Some(anchor),
                        None,
                    )
                    .unwrap();
                pump(Duration::from_millis(250));
                let frames = FRAMES.with(|f| f.borrow().clone());
                counts.push(frames.len());
                gaps.extend(frames.windows(2).map(|w| w[1] - w[0]));
            }
            gaps.sort();
            counts.sort();
            let n = gaps.len();
            println!(
                "{name}: frames median {}, gap median {:?}, p90 {:?}, max {:?}",
                counts[10],
                gaps[n / 2],
                gaps[n * 9 / 10],
                gaps[n - 1]
            );
        }
    }

    /// CPU と GPU の使い方を、外から測るための試験(`--ignored`)。矢印キーの押しっぱなし(1 秒に 30 回)を、10 秒続ける。
    /// 環境変数 `KINAMOCI_LOOK` に、`glass`・`motion` を書いた分だけ付ける。
    #[test]
    #[ignore = "負荷を測る用"]
    fn hold_the_arrow_key() {
        let wanted = std::env::var("KINAMOCI_LOOK").unwrap_or_default();
        let look = look_with(wanted.contains("glass"), wanted.contains("motion"));
        let items: Vec<String> = (1..=9).map(|i| format!("変換候補の例{i}")).collect();
        let anchor = Rect {
            left: 300,
            top: 300,
            right: 304,
            bottom: 324,
        };
        let mut window = CandidateWindow::default();
        let start = Instant::now();
        for i in 0u32..300 {
            window
                .show(
                    &items,
                    Some(i as usize % 9),
                    Style::Conversion,
                    "よみ",
                    &look,
                    Some(anchor),
                    None,
                )
                .unwrap();
            let next = Duration::from_secs(10) * (i + 1) / 300;
            pump(next.saturating_sub(start.elapsed()));
        }
    }
}
