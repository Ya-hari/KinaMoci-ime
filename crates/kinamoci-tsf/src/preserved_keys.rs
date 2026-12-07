//! 予約するキー(TSF の「preserved key」)。半角/全角キーは、これで受け取る。
//!
//! 日本語キーボード(106)の半角/全角キーは、`VK_KANJI` ではなく、`VK_OEM_AUTO`(0xF3)と
//! `VK_OEM_ENLW`(0xF4)を交互に送る。ふつうのキーの受け口(`OnKeyDown`)では扱わず(`keys.rs` は無視する)、
//! ここで予約して、`OnPreservedKey` で受け取る。

use windows::Win32::UI::TextServices::{ITfKeystrokeMgr, TF_MOD_ALT, TF_PRESERVEDKEY};
use windows::core::GUID;

use crate::com::call;
use crate::guids::{GUID_KEY_ALT_KANJI, GUID_KEY_HANKAKU_AUTO, GUID_KEY_HANKAKU_ENLW};
use crate::log::log;

/// 入力モードを切り替えるキー(ID、仮想キー、修飾キー)。
const TOGGLE_KEYS: [(GUID, u32, u32); 3] = [
    (GUID_KEY_HANKAKU_AUTO, 0xF3, 0),
    (GUID_KEY_HANKAKU_ENLW, 0xF4, 0),
    (GUID_KEY_ALT_KANJI, 0x19, TF_MOD_ALT),
];

/// `guid` が、入力モードを切り替えるキーか。
pub fn is_toggle(guid: &GUID) -> bool {
    TOGGLE_KEYS.iter().any(|(known, _, _)| known == guid)
}

/// キーを予約する(`Activate`)。失敗しても、入力は続けられるので、ログに書くだけ。
pub fn preserve(keystroke: &ITfKeystrokeMgr, client_id: u32) {
    let description: Vec<u16> = "KinaMoci: toggle input mode".encode_utf16().collect();
    for (guid, vk, modifiers) in TOGGLE_KEYS {
        let key = TF_PRESERVEDKEY {
            uVKey: vk,
            uModifiers: modifiers,
        };
        if let Err(e) = call!(keystroke.PreserveKey(client_id, &guid, &key, &description)) {
            log!("could not preserve the key {vk:#x}: {e}");
        }
    }
}

/// 予約を取り消す(`Deactivate`)。
pub fn unpreserve(keystroke: &ITfKeystrokeMgr) {
    for (guid, vk, modifiers) in TOGGLE_KEYS {
        let key = TF_PRESERVEDKEY {
            uVKey: vk,
            uModifiers: modifiers,
        };
        let _ = call!(keystroke.UnpreserveKey(&guid, &key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_japanese_keyboards_toggle_key_is_reserved() {
        let keys: Vec<(u32, u32)> = TOGGLE_KEYS.iter().map(|(_, vk, m)| (*vk, *m)).collect();
        assert_eq!(keys, [(0xF3, 0), (0xF4, 0), (0x19, TF_MOD_ALT)]);
        assert!(is_toggle(&GUID_KEY_HANKAKU_ENLW));
        assert!(!is_toggle(&GUID::zeroed()));
        // 同じキーを、ふつうのキーとしては扱わない(2 回切り替わらないように)
        for vk in [0xF3, 0xF4] {
            assert_eq!(crate::keys::to_key(vk, 0), None);
        }
    }
}
