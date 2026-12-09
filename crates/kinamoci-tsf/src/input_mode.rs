//! 入力モードを、Windows に伝える(TSF のコンパートメント)。
//!
//! 書くのは 2 つ。IME のオン・オフ(`OPENCLOSE`)と、変換モード(`INPUTMODE_CONVERSION`)。
//! Windows や、入力モードを聞くアプリ(`ImmGetOpenStatus` など)が、これを読む。
//! 登録では、`GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT` で、書くことを宣言する(`registration.rs`)。
//!
//! 伝えるだけで、ほかから書き換えられても、KinaMoci のモードは変えない。

use kinamoci_core::session::Mode;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::TextServices::{
    GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, GUID_COMPARTMENT_KEYBOARD_OPENCLOSE,
    ITfCompartmentMgr, ITfThreadMgr, TF_CONVERSIONMODE_ALPHANUMERIC, TF_CONVERSIONMODE_FULLSHAPE,
    TF_CONVERSIONMODE_NATIVE, TF_CONVERSIONMODE_ROMAN,
};
use windows::core::{Interface, Result};

use crate::com::call;

/// `mode` のときの、(オン・オフ, 変換モード)。ローマ字入力。
fn values(mode: Mode) -> (i32, i32) {
    let (open, conversion) = match mode {
        Mode::Hiragana => (
            1,
            TF_CONVERSIONMODE_NATIVE | TF_CONVERSIONMODE_FULLSHAPE | TF_CONVERSIONMODE_ROMAN,
        ),
        Mode::Direct => (0, TF_CONVERSIONMODE_ALPHANUMERIC | TF_CONVERSIONMODE_ROMAN),
    };
    (open, conversion as i32)
}

/// このスレッドの入力モードとして、`mode` を書く。
pub(crate) fn publish(thread_mgr: &ITfThreadMgr, client_id: u32, mode: Mode) -> Result<()> {
    let manager: ITfCompartmentMgr = thread_mgr.cast()?;
    let (open, conversion) = values(mode);
    // 変換モードを先に書く(オン・オフを見て読みにくる相手が、前のモードを読まないように)
    for (guid, value) in [
        (GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, conversion),
        (GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, open),
    ] {
        let compartment = call!(manager.GetCompartment(&guid))?;
        call!(compartment.SetValue(client_id, &VARIANT::from(value)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::TextServices::CLSID_TF_ThreadMgr;
    use windows::core::GUID;

    fn read(thread_mgr: &ITfThreadMgr, guid: GUID) -> i32 {
        let manager: ITfCompartmentMgr = thread_mgr.cast().unwrap();
        let compartment = call!(manager.GetCompartment(&guid)).unwrap();
        let value = call!(compartment.GetValue()).unwrap();
        i32::try_from(&value).unwrap()
    }

    /// このテストのスレッドだけの TSF に書いて、読み返す(登録は要らない。ほかのアプリには影響しない)。
    #[test]
    fn the_mode_can_be_read_back_from_the_compartments() {
        // SAFETY: このテストのスレッドを STA にして、最後に戻す
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .unwrap();
        {
            let thread_mgr: ITfThreadMgr = call!(CoCreateInstance(
                &CLSID_TF_ThreadMgr,
                None,
                CLSCTX_INPROC_SERVER
            ))
            .unwrap();
            let client_id = call!(thread_mgr.Activate()).unwrap();
            for (mode, open, conversion) in [(Mode::Hiragana, 1, 0x19), (Mode::Direct, 0, 0x10)] {
                publish(&thread_mgr, client_id, mode).unwrap();
                assert_eq!(read(&thread_mgr, GUID_COMPARTMENT_KEYBOARD_OPENCLOSE), open);
                assert_eq!(
                    read(&thread_mgr, GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION),
                    conversion
                );
            }
            call!(thread_mgr.Deactivate()).unwrap();
        }
        // SAFETY: 上の `CoInitializeEx` と対
        unsafe { CoUninitialize() };
    }
}
