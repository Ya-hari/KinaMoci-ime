//! 素朴な候補ウィンドウ。打っているアプリの中(DLL)で、GDI で描く。ページと位置の計算は `candidate_layout.rs`。
//!
//! **窓の失敗で、アプリを落とさず、入力も止めない。**
//! - 作れないとき・動かせないときは、窓を出さないだけ(呼ぶ側には、ログ用の理由を返す)
//! - ウィンドウプロシージャの中のパニックは、受け止める(外に出すと、アプリが落ちる)。以後、このプロセスでは窓を出さない
//! - 呼ぶ側(`text_service.rs`)も、`catch_unwind` で包む
//!
//! 窓は、フォーカスを取らない(`WS_EX_NOACTIVATE`)。アプリの窓を持ち主にして、その手前に出す。
//! マウスでの選択は、まだない(キーで選ぶ)。

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT,
    SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
    COLOR_WINDOWTEXT, CreateFontIndirectW, DEFAULT_CHARSET, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetMonitorInfoW,
    GetSysColor, GetSysColorBrush, GetTextExtentPoint32W, HDC, HFONT, InvalidateRect, LOGFONTW,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, PAINTSTRUCT, ReleaseDC,
    SYS_COLOR_INDEX, SelectObject, SetBkMode, SetTextColor, TRANSPARENT, ValidateRect,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DROPSHADOW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, HWND_TOPMOST, IsWindow, IsWindowVisible, MA_NOACTIVATE, RegisterClassExW,
    SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, UnregisterClassW, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_PAINT,
    WNDCLASSEXW, WS_BORDER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::candidate_layout::{self, Rect, Style};
use crate::com::module;

/// ウィンドウプロシージャの中で、パニックした。以後、窓は出さない。
static BROKEN: AtomicBool = AtomicBool::new(false);

/// 96 DPI のときの大きさ(px)。
const FONT_PX: i32 = 17;
const PADDING_PX: i32 = 8;
const ROW_PX: i32 = 28;
const MIN_WIDTH_PX: i32 = 140;
const MAX_WIDTH_PX: i32 = 600;

/// 描くための内容。窓が持つ(`GWLP_USERDATA`)。
#[derive(Default)]
struct Content {
    /// 出している行(UTF-16)
    rows: Vec<Vec<u16>>,
    /// 行ごとの、右に薄く出すキーの名前
    hints: Vec<Option<Vec<u16>>>,
    /// 強調する行
    selected: Option<usize>,
    /// この行の上に、区切りの線を引く
    separator: Option<usize>,
    /// 「何番目/全部」。1 ページに収まるときと、入力中の窓では `None`
    footer: Option<Vec<u16>>,
    font: HFONT,
    padding: i32,
    row_height: i32,
}

impl Drop for Content {
    fn drop(&mut self) {
        delete_font(self.font);
    }
}

fn delete_font(font: HFONT) {
    if !font.is_invalid() {
        // SAFETY: このモジュールが作って、どの DC にも選んでいないフォント
        let _ = unsafe { DeleteObject(font.into()) };
    }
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
        style: CS_DROPSHADOW,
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

fn font(dpi: u32) -> HFONT {
    let mut logfont = LOGFONTW {
        lfHeight: -scale(FONT_PX, dpi),
        lfCharSet: DEFAULT_CHARSET,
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

fn scale(px: i32, dpi: u32) -> i32 {
    px * dpi.max(96) as i32 / 96
}

/// いちばん長い行に合わせた、中身の幅。
fn text_width(hwnd: HWND, font: HFONT, rows: &[Vec<u16>]) -> i32 {
    // SAFETY: 自分の窓の DC を借りて、下で返す
    let dc = unsafe { GetDC(Some(hwnd)) };
    if dc.is_invalid() {
        return 0;
    }
    // SAFETY: `dc` は有効。選んだフォントは、下で戻す
    let old = unsafe { SelectObject(dc, font.into()) };
    let width = rows
        .iter()
        .map(|row| {
            let mut size = SIZE::default();
            // SAFETY: `row` と `size` は有効
            let _ = unsafe { GetTextExtentPoint32W(dc, row, &mut size) };
            size.cx
        })
        .max()
        .unwrap_or(0);
    // SAFETY: 借りた DC を、元に戻して返す
    unsafe {
        SelectObject(dc, old);
        ReleaseDC(Some(hwnd), dc);
    }
    width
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

/// 候補ウィンドウ。アプリのスレッドごとに 1 つ。窓は、最初に出すときに作る。
#[derive(Default)]
pub struct CandidateWindow {
    hwnd: Option<HWND>,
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
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                    PCWSTR(name.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP | WS_BORDER,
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
        let content = Box::into_raw(Box::new(RefCell::new(Content::default())));
        // SAFETY: 自分の窓に、ポインタを預ける。`WM_NCDESTROY` で取り戻して、解放する
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, content as isize) };
        self.hwnd = Some(hwnd);
        Ok(hwnd)
    }

    /// 候補を出す。`anchor` は入力中の文字の位置(画面の座標)。`None` なら、位置は変えず、
    /// 出ている窓の中身だけを直す(出ていなければ、出さない)。
    pub fn show(
        &mut self,
        items: &[String],
        selected: Option<usize>,
        style: Style,
        anchor: Option<Rect>,
        owner: Option<HWND>,
    ) -> Result<(), &'static str> {
        if BROKEN.load(Ordering::Relaxed) || items.is_empty() {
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
        let content = content_of(hwnd).ok_or("the window has no content")?;
        let shown = candidate_layout::lines(items, selected, style);
        // SAFETY: 自分の窓の DPI を聞くだけ
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let (width, height) = {
            let mut c = content.try_borrow_mut().map_err(|_| "the window is busy")?;
            c.rows = shown.rows.iter().map(|row| wide(&row.text)).collect();
            c.hints = shown.rows.iter().map(|row| row.hint.map(wide)).collect();
            c.selected = shown.selected;
            c.separator = shown.separator;
            c.footer = shown.footer.as_deref().map(wide);
            delete_font(c.font);
            c.font = font(dpi);
            c.padding = scale(PADDING_PX, dpi);
            c.row_height = scale(ROW_PX, dpi);
            let lines = c.rows.len() + usize::from(c.footer.is_some());
            // キーの名前があるときは、その分と、間の余白を足す
            let hints: Vec<Vec<u16>> = c.hints.iter().flatten().cloned().collect();
            let hint_width = match text_width(hwnd, c.font, &hints) {
                0 => 0,
                width => width + c.padding * 2,
            };
            let width = (text_width(hwnd, c.font, &c.rows) + hint_width + c.padding * 2)
                .clamp(scale(MIN_WIDTH_PX, dpi), scale(MAX_WIDTH_PX, dpi));
            // 枠の分を足す
            (width + 2, c.row_height * lines as i32 + 2)
        };
        let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        let (x, y) = match anchor {
            Some(anchor) => candidate_layout::place(anchor, width, height, work_area(anchor)),
            None => {
                flags |= SWP_NOMOVE;
                (0, 0)
            }
        };
        // SAFETY: 自分の窓を、フォーカスを取らずに、動かして出す
        unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, width, height, flags) }
            .map_err(|_| "could not show the window")?;
        // SAFETY: 自分の窓を、描き直させる
        let _ = unsafe { InvalidateRect(Some(hwnd), None, true) };
        Ok(())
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

/// 窓が持っている内容。
fn content_of<'a>(hwnd: HWND) -> Option<&'a RefCell<Content>> {
    // SAFETY: このモジュールの窓の `GWLP_USERDATA` は、0 か、`create` が入れた `Box` のポインタ。
    // 解放は `WM_NCDESTROY` だけで、そのあと 0 にする。窓は、作ったスレッドだけが触る
    unsafe {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Content>;
        pointer.as_ref()
    }
}

fn fill(dc: HDC, rect: &RECT, color: SYS_COLOR_INDEX) {
    // SAFETY: `dc` と `rect` は有効。システムのブラシは、解放しない
    unsafe { FillRect(dc, rect, GetSysColorBrush(color)) };
}

fn draw(dc: HDC, text: &[u16], rect: &mut RECT, color: SYS_COLOR_INDEX, right: bool) {
    let mut text = text.to_vec();
    let align = if right { DT_RIGHT } else { DT_LEFT };
    // SAFETY: `dc`・`text`・`rect` は有効
    unsafe {
        SetTextColor(dc, COLORREF(GetSysColor(color)));
        DrawTextW(
            dc,
            &mut text,
            rect,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }
}

fn paint(hwnd: HWND) {
    let mut paint = PAINTSTRUCT::default();
    // SAFETY: `WM_PAINT` の中で、自分の窓を描き始める
    let dc = unsafe { BeginPaint(hwnd, &mut paint) };
    if let Some(content) = content_of(hwnd)
        && let Ok(c) = content.try_borrow()
        && !dc.is_invalid()
    {
        let mut client = RECT::default();
        // SAFETY: `client` は有効な書き込み先
        let _ = unsafe { GetClientRect(hwnd, &mut client) };
        fill(dc, &client, COLOR_WINDOW);
        // SAFETY: `dc` は有効。フォントは、下で戻す
        let old = unsafe {
            SetBkMode(dc, TRANSPARENT);
            SelectObject(dc, c.font.into())
        };
        let lines = c.rows.iter().map(Some).chain([None]);
        for (i, row) in lines.enumerate() {
            let mut line = RECT {
                left: client.left,
                top: client.top + c.row_height * i as i32,
                right: client.right,
                bottom: client.top + c.row_height * (i as i32 + 1),
            };
            match row {
                Some(row) => {
                    let selected = c.selected == Some(i);
                    if selected {
                        fill(dc, &line, COLOR_HIGHLIGHT);
                    }
                    line.left += c.padding;
                    let color = if selected {
                        COLOR_HIGHLIGHTTEXT
                    } else {
                        COLOR_WINDOWTEXT
                    };
                    draw(dc, row, &mut line, color, false);
                    if let Some(Some(hint)) = c.hints.get(i) {
                        line.right -= c.padding;
                        let color = if selected {
                            COLOR_HIGHLIGHTTEXT
                        } else {
                            COLOR_GRAYTEXT
                        };
                        draw(dc, hint, &mut line, color, true);
                    }
                    if c.separator == Some(i) {
                        let rule = RECT {
                            left: client.left,
                            top: line.top,
                            right: client.right,
                            bottom: line.top + 1,
                        };
                        fill(dc, &rule, COLOR_GRAYTEXT);
                    }
                }
                None => {
                    if let Some(footer) = &c.footer {
                        line.right -= c.padding;
                        draw(dc, footer, &mut line, COLOR_GRAYTEXT, true);
                    }
                }
            }
        }
        // SAFETY: 選んだフォントを戻す
        unsafe { SelectObject(dc, old) };
    }
    // SAFETY: `BeginPaint` と対
    let _ = unsafe { EndPaint(hwnd, &paint) };
}

fn handle(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        // 背景は、`paint` で塗る
        WM_ERASEBKGND => LRESULT(1),
        // クリックしても、アプリからフォーカスを奪わない
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCDESTROY => {
            // SAFETY: `create` が入れたポインタを、1 度だけ取り戻して解放する(先に 0 にする)
            unsafe {
                let pointer = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut RefCell<Content>;
                if !pointer.is_null() {
                    drop(Box::from_raw(pointer));
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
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
        // SAFETY: 自分の窓を隠して、描き直しの要求を消す(消さないと、`WM_PAINT` が来続ける)
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = ValidateRect(Some(hwnd), None);
        }
        LRESULT(0)
    })
}

// 窓の内容の受け渡しに使う型(`GWLP_USERDATA` はポインタの大きさ)
const _: () = assert!(std::mem::size_of::<isize>() == std::mem::size_of::<*mut c_void>());

#[cfg(test)]
mod tests {
    use super::*;

    /// 実際に窓を作る(登録も、サーバーも要らない)。画面のない環境では、作れないことがあるので、そのときは何もしない。
    #[test]
    fn the_window_can_be_shown_updated_hidden_and_destroyed() {
        let mut window = CandidateWindow::default();
        let items: Vec<String> = (1..=12).map(|i| format!("候補{i}")).collect();
        let anchor = Rect {
            left: 100,
            top: 100,
            right: 120,
            bottom: 120,
        };
        // 出ていないときに、位置なしで呼んでも、作らない
        window
            .show(&items, Some(0), Style::Conversion, None, None)
            .unwrap();
        assert!(window.live().is_none());
        if window
            .show(&items, Some(0), Style::Conversion, Some(anchor), None)
            .is_err()
        {
            return;
        }
        let hwnd = window.live().expect("作った");
        paint(hwnd);
        window
            .show(&items, Some(10), Style::Conversion, None, None)
            .unwrap();
        {
            let content = content_of(hwnd).unwrap().borrow();
            assert_eq!(content.rows.len(), 3);
            assert_eq!(content.selected, Some(1));
            let footer = content.footer.as_deref().map(String::from_utf16_lossy);
            assert_eq!(footer.as_deref(), Some("候補 11/12"));
        }
        paint(hwnd);
        // 入力中の窓(区切りとキーの名前)も描ける
        let style = Style::Input {
            prediction_start: 2,
        };
        window.show(&items[..5], None, style, None, None).unwrap();
        paint(hwnd);
        {
            let content = content_of(hwnd).unwrap().borrow();
            assert_eq!(content.rows.len(), 5);
            assert_eq!(content.selected, None);
            assert_eq!(content.separator, Some(2));
            assert_eq!(content.footer, None);
        }
        window.hide();
        // 候補が空なら、隠す
        window
            .show(&[], None, Style::Conversion, Some(anchor), None)
            .unwrap();
        window.destroy();
        assert!(window.live().is_none());
        // 壊したあとも、また出せる
        window
            .show(&items, Some(0), Style::Conversion, Some(anchor), None)
            .unwrap();
        assert!(window.live().is_some());
    }
}
