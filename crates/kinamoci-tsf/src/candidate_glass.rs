//! 候補ウィンドウの、すりガラス。
//!
//! 候補の窓は、画素ごとの透明度を持つ(`UpdateLayeredWindow`)ので、それ自身には、Windows の背景のぼかしを付けられない。
//! そこで、候補の窓のすぐ後ろに、ぼかしだけの窓(裏の窓)を 1 枚置き、候補の窓の背景を、少し透かす。
//! ぼかしは、公開されている API(`DwmSetWindowAttribute` の `DWMWA_SYSTEMBACKDROP_TYPE`)で付ける。
//!
//! 裏の窓は、題の棒を持つ形(`WS_CAPTION`)で作り、棒の場所を 0 にして見せない。**棒のない形(`WS_POPUP` だけ)では、
//! API は成功を返すのに、ぼかしの代わりに、ただの灰色が塗られる**(ビルド 26300 で確かめた)。
//! 角を丸く切り抜く(`SetWindowRgn`)のも、同じく灰色になるので、使わない。
//!
//! **使えないときは、今までどおりの、透けない窓にする**([`available`] が `false`、または [`Glass::prepare`] が `false`)。
//! 裏の窓だけの失敗で、候補の窓を出せなくすることはない。

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_TRANSIENTWINDOW,
    DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL, DWMWINDOWATTRIBUTE,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, IsWindow, LWA_ALPHA,
    MA_NOACTIVATE, MINMAXINFO, RegisterClassExW, SM_REMOTESESSION, SPI_GETHIGHCONTRAST, SW_HIDE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_SHOWWINDOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SendMessageW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, SystemParametersInfoW,
    UnregisterClassW, WM_GETMINMAXINFO, WM_MOUSEACTIVATE, WM_NCACTIVATE, WM_NCCALCSIZE,
    WNDCLASSEXW, WS_CAPTION, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::com::module;

/// `DWMWA_SYSTEMBACKDROP_TYPE` が使える、いちばん古い Windows のビルド(Windows 11 22H2)。
const FIRST_BUILD: u32 = 22621;

/// いまの Windows のビルドの番号。分からなければ 0。
fn windows_build() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
            ..OSVERSIONINFOW::default()
        };
        // SAFETY: `info` は、大きさを入れた有効な書き込み先
        if unsafe { RtlGetVersion(&mut info) }.is_ok() {
            info.dwBuildNumber
        } else {
            0
        }
    })
}

/// Windows の「透明効果」が入っているか(個人用設定 → 色)。読めなければ、入っていないとする。
fn transparency_enabled() -> bool {
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `value` は、`size` バイトの有効な書き込み先
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast::<c_void>()),
            Some(&mut size),
        )
    };
    result.is_ok() && value != 0
}

/// ハイコントラストか。
fn high_contrast() -> bool {
    let mut info = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..HIGHCONTRASTW::default()
    };
    // SAFETY: `info` は、大きさを入れた有効な書き込み先
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&raw mut info).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && info.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// いま、すりガラスを使えるか。窓を出すたびに聞く(Windows の設定を変えたら、次の窓から効く)。
pub fn available() -> bool {
    windows_build() >= FIRST_BUILD
        && transparency_enabled()
        && !high_contrast()
        // 遠隔操作の画面では、ぼかしが付かないことがある
        // SAFETY: 値を聞くだけ
        && unsafe { GetSystemMetrics(SM_REMOTESESSION) } == 0
}

/// Windows が裏の窓に付ける角の丸さ。選べるのは、なし・4px・8px だけ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Corner {
    /// 丸さ(画面の px)
    pub radius: i32,
    /// 候補の窓の縁から、内側へ寄せる幅(画面の px)。裏の窓の角が、候補の窓の丸い角から、はみ出さないようにする
    pub inset: i32,
    /// 候補の窓の角が、裏の窓より丸い(裏の窓を寄せた分の、ぼけない縁ができる)
    pub rounder: bool,
    preference: DWM_WINDOW_CORNER_PREFERENCE,
}

/// 角の丸さが `radius`(画面の px)で、縁の太さが `border` の候補の窓に合う、裏の窓の角。
pub fn corner(radius: i32, border: i32, dpi: u32) -> Corner {
    let scale = |px: i32| (px * dpi.max(96) as i32 + 48) / 96;
    let (own, preference) = if radius >= scale(8) {
        (scale(8), DWMWCP_ROUND)
    } else if radius >= scale(4) {
        (scale(4), DWMWCP_ROUNDSMALL)
    } else {
        (0, DWMWCP_DONOTROUND)
    };
    // 丸さの差 d の角は、対角の向きに d(√2 - 1) はみ出す。縦と横に d(1 - 1/√2) ずつ寄せると、収まる
    let extra = ((radius - own) as f32 * (1.0 - std::f32::consts::FRAC_1_SQRT_2)).ceil() as i32;
    Corner {
        radius: own,
        inset: border + extra,
        rounder: extra > 0,
        preference,
    }
}

fn wide_z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// クラスの名前。DLL の読み込まれた場所を入れる(別の版の DLL が残したクラスを、使わないため)。
fn class_name() -> Vec<u16> {
    wide_z(&format!("KinaMociGlass-{:x}", module().0 as usize))
}

/// 裏の窓。候補の窓と同じスレッドで使う。
#[derive(Default)]
pub struct Glass {
    hwnd: Option<HWND>,
    /// いま付けてある、配色(暗いか)と角
    attributes: Option<(bool, DWM_WINDOW_CORNER_PREFERENCE)>,
    /// いま出している場所(濃さは 255)。同じ場所に出し直すときは、何もしない(打つたびの時間を増やさない)
    shown: Option<RECT>,
    /// 枠の計算をやり直した(題の棒の場所が 0 になっている)。出すたびに、初めの 1 回だけ要る。
    /// 大きさのない、出していない窓でやり直しても、効かない(ぼかしが灰色になる)
    framed: bool,
    /// 一度でも失敗した。以後、この窓では使わない
    failed: bool,
}

fn set_attribute<T>(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: T) -> bool {
    // SAFETY: `value` は、`size_of::<T>()` バイトの有効な値。`hwnd` は、自分の窓
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            (&raw const value).cast::<c_void>(),
            std::mem::size_of::<T>() as u32,
        )
    }
    .is_ok()
}

impl Glass {
    fn live(&self) -> Option<HWND> {
        // SAFETY: ハンドルが、まだ窓を指しているかを聞くだけ
        self.hwnd
            .filter(|&hwnd| unsafe { IsWindow(Some(hwnd)) }.as_bool())
    }

    /// いまある裏の窓。
    pub fn window(&self) -> Option<HWND> {
        self.live()
    }

    /// 裏の窓を用意する(まだ出さない)。使えないときは `false`(候補の窓を、透けない窓にする)。
    pub fn prepare(&mut self, owner: Option<HWND>, dark: bool, corner: Corner) -> bool {
        if self.failed {
            return false;
        }
        let wanted = (dark, corner.preference);
        if self.live().is_some() && self.attributes == Some(wanted) {
            return true;
        }
        let ready = self.live().or_else(|| create(owner)).is_some_and(|hwnd| {
            self.hwnd = Some(hwnd);
            set_attribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                windows::core::BOOL::from(dark),
            ) && set_attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, corner.preference)
        });
        if ready {
            self.framed = false;
            self.shown = None;
            self.attributes = Some(wanted);
        } else {
            self.give_up();
        }
        ready
    }

    /// 裏の窓を、候補の窓 `front` のすぐ後ろの、`rect`(画面の座標)に、不透明度 `opacity` で出す。
    pub fn place(&mut self, front: HWND, rect: RECT, opacity: u8) -> bool {
        if opacity == 255 && self.shown == Some(rect) && self.live().is_some() {
            return true;
        }
        let placed = self.live().is_some_and(|hwnd| {
            if !set_opacity(hwnd, opacity) {
                return false;
            }
            let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            if !self.framed {
                flags |= SWP_FRAMECHANGED;
            }
            // SAFETY: どちらも自分の窓。フォーカスは取らない
            let moved = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(front),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    flags,
                )
            }
            .is_ok();
            // Windows は、選ばれていない窓のぼかしを、ただの灰色にする。候補の窓はフォーカスを取らないので、
            // 見た目だけ、選ばれていることにする(フォーカスは、動かない)
            // SAFETY: 自分の窓に、見た目の状態を伝えるだけ
            unsafe { SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(1)), Some(LPARAM(0))) };
            moved
        });
        // 現れる途中の濃さで出したときは、次に出し直す
        self.framed = placed;
        self.shown = (placed && opacity == 255).then_some(rect);
        if !placed {
            self.give_up();
        }
        placed
    }

    fn give_up(&mut self) {
        crate::log::write("could not use the glass backdrop; showing an opaque window");
        self.destroy();
        self.failed = true;
    }

    pub fn hide(&mut self) {
        self.shown = None;
        self.framed = false;
        if let Some(hwnd) = self.live() {
            // SAFETY: 自分の窓を隠すだけ
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    pub fn destroy(&mut self) {
        if let Some(hwnd) = self.live() {
            // SAFETY: このスレッドが作った窓
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        self.attributes = None;
        self.framed = false;
        self.shown = None;
        if self.hwnd.take().is_some() {
            let name = class_name();
            // ほかのスレッドの窓が残っていれば、失敗する(そのスレッドが壊すときに、消える)
            // SAFETY: 自分が登録したクラスの名前
            let _ = unsafe { UnregisterClassW(PCWSTR(name.as_ptr()), Some(module().into())) };
        }
    }
}

impl Drop for Glass {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn create(owner: Option<HWND>) -> Option<HWND> {
    let name = class_name();
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: module().into(),
        // ぼかしは、黒(透明)に塗った所に出る
        // SAFETY: OS が持っているブラシを借りるだけ(返さなくてよい)
        hbrBackground: HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0),
        lpszClassName: PCWSTR(name.as_ptr()),
        ..WNDCLASSEXW::default()
    };
    // SAFETY: `class` と、その指す名前は、呼び出しの間、有効。失敗の理由は、直後に読む
    let registered =
        unsafe { RegisterClassExW(&class) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS };
    if !registered {
        return None;
    }
    let window = |owner: Option<HWND>| {
        // SAFETY: クラスは登録済み。名前は 0 で終わる。持ち主は、`None` か、いまある窓
        unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED,
                PCWSTR(name.as_ptr()),
                PCWSTR::null(),
                WS_POPUP | WS_CAPTION,
                0,
                0,
                0,
                0,
                owner,
                None,
                Some(module().into()),
                None,
            )
        }
    };
    let hwnd = window(owner).or_else(|_| window(None)).ok()?;
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    // SAFETY: `hwnd` は、いま作った窓。`margins` は有効
    let extended = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }.is_ok();
    let backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
    let ready = extended
        // 出すとき・消すときの、Windows の動きは付けない(候補の窓とずれる)
        && set_attribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, windows::core::BOOL(1))
        && set_attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, backdrop)
        // 縁は、候補の窓が描く
        && set_attribute(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    if ready {
        Some(hwnd)
    } else {
        // SAFETY: いま作った窓
        let _ = unsafe { DestroyWindow(hwnd) };
        None
    }
}

/// 裏の窓の、全体の不透明度。候補の窓が現れるときに、同じ濃さにそろえる(裏の窓だけが、先に見えないように)。
pub fn set_opacity(hwnd: HWND, opacity: u8) -> bool {
    // SAFETY: 自分の窓の、見た目を変えるだけ
    unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), opacity, LWA_ALPHA) }.is_ok()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // クリックしても、アプリからフォーカスを奪わない
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // 題の棒と縁の場所を 0 にする(窓の全部を、中身にする)
        WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
        // 題の棒を持つ窓の、大きさの下限を外す
        WM_GETMINMAXINFO if lparam.0 != 0 => {
            // SAFETY: このメッセージの `lparam` は、書き換えてよい `MINMAXINFO` を指す
            unsafe { (*(lparam.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 1, y: 1 } };
            LRESULT(0)
        }
        // 見た目は、いつも「選ばれている窓」(`place` を参照)
        // SAFETY: 既定の処理に渡す
        WM_NCACTIVATE => unsafe { DefWindowProcW(hwnd, message, WPARAM(1), lparam) },
        // SAFETY: 同じ
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backdrop_never_sticks_out_of_the_round_corner() {
        for dpi in [96, 120, 144, 192] {
            for px in 0..=16 {
                let radius = (px * dpi as i32 + 48) / 96;
                let border = (dpi as i32 + 48) / 96;
                let c = corner(radius, border, dpi);
                assert!(c.radius <= radius && c.inset >= border);
                // 裏の窓の角の、いちばん外の点が、候補の窓の角の円の中にある
                let own = c.radius as f32 * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
                let point = c.inset as f32 + own;
                let distance = (radius as f32 - point).max(0.0) * std::f32::consts::SQRT_2;
                assert!(distance <= radius as f32, "dpi {dpi}, radius {px}: {c:?}");
            }
        }
    }

    #[test]
    fn the_usual_corner_needs_no_extra_inset() {
        assert_eq!(corner(8, 1, 96).inset, 1);
        assert_eq!(corner(4, 1, 96).inset, 1);
        assert_eq!(corner(0, 1, 96).inset, 1);
        assert_eq!(corner(16, 1, 96).inset, 4);
    }
}
