//! この入力欄で、IME がキーを受け取ってよいか。
//!
//! アプリは、文字を入れられない所では、その印を付ける。Chromium(ブラウザー、VS Code、Claude など)は、
//! 入力欄でない所と、パスワード欄に、「キーボード無効」と「空の入力欄」の印を付ける。
//! 見ないと、キーを横取りして、書き込めずに捨てる(打った文字が消え、アプリのショートカットも効かなくなる)。

use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::TextServices::{
    GUID_COMPARTMENT_EMPTYCONTEXT, GUID_COMPARTMENT_KEYBOARD_DISABLED, ITfCompartmentMgr,
    ITfContext, TS_SD_READONLY,
};
use windows::core::{GUID, Interface};

use crate::com::call;

/// `context` の印(コンパートメント)が、0 でない値か。印がなければ `false`。
fn is_set(context: &ITfContext, guid: &GUID) -> bool {
    let Ok(manager) = context.cast::<ITfCompartmentMgr>() else {
        return false;
    };
    let Ok(compartment) = call!(manager.GetCompartment(guid)) else {
        return false;
    };
    let value: Result<VARIANT, _> = call!(compartment.GetValue());
    value
        .ok()
        .and_then(|v| i32::try_from(&v).ok())
        .is_some_and(|v| v != 0)
}

/// この入力欄では、キーを受け取らない(アプリに渡す)か。分からなければ `false`(受け取る)。
pub fn keyboard_disabled(context: &ITfContext) -> bool {
    let read_only =
        call!(context.GetStatus()).is_ok_and(|status| status.dwDynamicFlags & TS_SD_READONLY != 0);
    read_only
        || is_set(context, &GUID_COMPARTMENT_KEYBOARD_DISABLED)
        || is_set(context, &GUID_COMPARTMENT_EMPTYCONTEXT)
}
