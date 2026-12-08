//! タスクバーに出す、入力モードのアイコン(「あ」「A」)。GDI で、そのつど描く。
//!
//! 黒の文字と透明の背景にする。言語バーの項目に `TF_LBI_STYLE_TEXTCOLORICON` を付けると、
//! Windows が、タスクバーの明るい・暗いに合わせて、色を塗り替える。

use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC,
    CreateDIBSection, CreateFontIndirectW, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_NOCLIP,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, GdiFlush, HBITMAP,
    LOGFONTW, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON,
};

/// 白で描いた文字の明るさを、黒の文字の不透明度にする(BGRA の順)。
fn to_black_with_alpha(pixels: &mut [[u8; 4]]) {
    for pixel in pixels {
        let alpha = pixel[0].max(pixel[1]).max(pixel[2]);
        *pixel = [0, 0, 0, alpha];
    }
}

/// `text`(1 文字)のアイコンを作る。作れなければ `None`。受け取った側が、`DestroyIcon` する。
pub fn create(text: &str) -> Option<HICON> {
    // SAFETY: 値を読むだけ
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    draw(text, size)
}

fn draw(text: &str, size: i32) -> Option<HICON> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: `info` は有効。`bits` は有効な書き込み先
    let color: HBITMAP =
        unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
    let icon = paint(text, size, color, bits).and_then(|()| combine(size, color));
    // SAFETY: このモジュールが作って、どの DC にも選んでいないビットマップ(アイコンは、写しを持つ)
    let _ = unsafe { DeleteObject(color.into()) };
    icon
}

/// `color` に、文字を描く。
fn paint(text: &str, size: i32, color: HBITMAP, bits: *mut c_void) -> Option<()> {
    if bits.is_null() {
        return None;
    }
    let mut logfont = LOGFONTW {
        lfHeight: -size,
        lfWeight: 600,
        lfCharSet: DEFAULT_CHARSET,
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
    // SAFETY: 画面に合わせた、メモリの DC を作る(下で消す)
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }
    // SAFETY: `logfont` は有効
    let font = unsafe { CreateFontIndirectW(&logfont) };
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: size,
        bottom: size,
    };
    // SAFETY: `dc`・`color`・`font`・`wide`・`rect` は有効。選んだものは、戻してから消す
    unsafe {
        let old_bitmap = SelectObject(dc, color.into());
        let old_font = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        DrawTextW(
            dc,
            &mut wide,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP,
        );
        let _ = GdiFlush();
        SelectObject(dc, old_font);
        SelectObject(dc, old_bitmap);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
    }
    // SAFETY: `bits` は、`size` × `size` の 32 ビットの画素(`CreateDIBSection` が確保した)。ビットマップは、まだ生きている
    let pixels =
        unsafe { std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), (size * size) as usize) };
    to_black_with_alpha(pixels);
    Some(())
}

fn combine(size: i32, color: HBITMAP) -> Option<HICON> {
    // 1 ビットのマスク(全部 0。透明さは、色の側の不透明度で決まる)。1 行は、2 バイトの倍数
    let zeros = vec![0u8; ((size + 15) / 16 * 2 * size) as usize];
    // SAFETY: `zeros` は、この大きさのビットマップに足りる
    let mask = unsafe { CreateBitmap(size, size, 1, 1, Some(zeros.as_ptr().cast())) };
    if mask.is_invalid() {
        return None;
    }
    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    // SAFETY: `info` の 2 つのビットマップは有効
    let icon = unsafe { CreateIconIndirect(&info) }.ok();
    // SAFETY: このモジュールが作ったビットマップ
    let _ = unsafe { DeleteObject(mask.into()) };
    icon
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    #[test]
    fn white_text_becomes_black_with_the_same_opacity() {
        let mut pixels = [[0, 0, 0, 0], [255, 255, 255, 0], [128, 128, 128, 0]];
        to_black_with_alpha(&mut pixels);
        assert_eq!(pixels, [[0, 0, 0, 0], [0, 0, 0, 255], [0, 0, 0, 128]]);
    }

    #[test]
    fn icons_can_be_created_for_both_modes() {
        for text in ["あ", "A"] {
            for size in [16, 20, 32] {
                let icon = draw(text, size).expect("アイコンを作れる");
                // SAFETY: 上で作ったアイコン
                unsafe { DestroyIcon(icon) }.unwrap();
            }
        }
    }
}
