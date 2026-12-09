//! 登録と解除(`regsvr32 kinamoci_tsf.dll` / `regsvr32 /u kinamoci_tsf.dll`)。
//!
//! 登録するもの:
//! 1. COM のクラス: `HKLM\SOFTWARE\Classes\CLSID\{クラス ID}\InprocServer32`(DLL のパスと、`ThreadingModel = Apartment`)
//! 2. TSF のプロファイル: 日本語(0x0411)の「KinaMoci」。アイコンは、この DLL の中のもの(`build.rs` が入れる)
//! 3. TSF のカテゴリ: キーボードの入力メソッドであること、入力中の文字列の見た目(下線)を提供すること、ストアアプリ(AppContainer)でも使えること、
//!    タスクバーに入力モードを出すこと、入力モードを Windows に伝えること(`input_mode.rs`)
//!
//! HKLM に書くので、管理者権限が必要(`scripts/windows/install.ps1` が、昇格して実行する)。
//! 「イマーシブ対応」(`GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT`)がないと、TSF は、AppContainer のアプリ(スタートメニューの検索窓など)に、DLL を読み込まない。
//! DLL とサーバーを置く `%ProgramFiles%` は `ALL APPLICATION PACKAGES` が読めて、パイプも AppContainer がつなげるので、足りないのは、この登録だけ。

use windows::Win32::Foundation::{E_FAIL, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIP_KEYBOARD, GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT, GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT, ITfCategoryMgr,
    ITfInputProcessorProfileMgr, ITfInputProcessorProfiles,
};
use windows::core::{GUID, Interface, PCWSTR, Result};

use crate::com::{call, module};
use crate::fallback;
use crate::guids::{
    CLSID_DESCRIPTION, CLSID_KINAMOCI, GUID_PROFILE, LANGID_JAPANESE, PROFILE_DESCRIPTION,
};
use crate::log::log;

/// GUID を `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}` の形の文字列にする。
fn guid_string(g: &GUID) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7]
    )
}

/// 末尾に 0 を付けた UTF-16 の文字列。
fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn clsid_key() -> String {
    format!("SOFTWARE\\Classes\\CLSID\\{}", guid_string(&CLSID_KINAMOCI))
}

/// TSF の入力メソッドのキー(`ITfInputProcessorProfiles::Register` が作る)。
fn tip_key() -> String {
    format!(
        "SOFTWARE\\Microsoft\\CTF\\TIP\\{}",
        guid_string(&CLSID_KINAMOCI)
    )
}

fn win32(error: WIN32_ERROR) -> Result<()> {
    error.ok()
}

/// この DLL のファイルのパス。
pub(crate) fn dll_path() -> Result<String> {
    let mut buffer = vec![0u16; 1024];
    // SAFETY: `buffer` は有効な書き込み先。`GetModuleFileNameW` は、バッファの長さまでしか書かない
    let len = unsafe { GetModuleFileNameW(Some(module()), &mut buffer) } as usize;
    if len == 0 || len >= buffer.len() {
        return Err(windows::core::Error::from_thread());
    }
    Ok(String::from_utf16_lossy(&buffer[..len]))
}

/// レジストリのキーに、文字列の値を書く(`name` が空なら、既定の値)。
fn set_string(key: HKEY, name: &str, value: &str) -> Result<()> {
    let name = wide_z(name);
    let data: Vec<u8> = wide_z(value)
        .iter()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let name_ptr = if name.len() == 1 {
        PCWSTR::null()
    } else {
        PCWSTR(name.as_ptr())
    };
    // SAFETY: `key` は開いているキー。`name` は 0 で終わる文字列(null なら既定の値)。`data` は有効なバイト列
    win32(unsafe { RegSetValueExW(key, name_ptr, None, REG_SZ, Some(&data)) })
}

/// キーを作って(あれば開いて)、`f` を呼ぶ。終わったら閉じる。
fn with_key(subkey: &str, f: impl FnOnce(HKEY) -> Result<()>) -> Result<()> {
    let subkey = wide_z(subkey);
    let mut key = HKEY::default();
    // SAFETY: `subkey` は 0 で終わる文字列。`key` は有効な書き込み先
    win32(unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
    })?;
    let result = f(key);
    // SAFETY: `key` は、上で開いたキー
    let _ = unsafe { RegCloseKey(key) };
    result
}

/// 登録するカテゴリ。解除でも、同じものを消す。
pub(crate) const CATEGORIES: [GUID; 5] = [
    GUID_TFCAT_TIP_KEYBOARD,
    GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
];

/// COM のクラスと、TSF のプロファイル・カテゴリを登録する。
pub fn register_server() -> Result<()> {
    let path = dll_path()?;

    // 1. COM のクラス
    let key = clsid_key();
    with_key(&key, |k| set_string(k, "", CLSID_DESCRIPTION))?;
    with_key(&format!("{key}\\InprocServer32"), |k| {
        set_string(k, "", &path)?;
        set_string(k, "ThreadingModel", "Apartment")
    })?;

    // 2. TSF のプロファイル
    let profiles: ITfInputProcessorProfiles = call!(CoCreateInstance(
        &CLSID_TF_InputProcessorProfiles,
        None,
        CLSCTX_INPROC_SERVER
    ))?;
    call!(profiles.Register(&CLSID_KINAMOCI))?;
    let manager: ITfInputProcessorProfileMgr = profiles.cast()?;
    let description: Vec<u16> = PROFILE_DESCRIPTION.encode_utf16().collect();
    let icon_file: Vec<u16> = path.encode_utf16().collect();
    call!(manager.RegisterProfile(
        &CLSID_KINAMOCI,
        LANGID_JAPANESE,
        &GUID_PROFILE,
        &description,
        &icon_file,
        // DLL の中の、最初のアイコン
        0,
        HKL::default(),
        0,
        true,
        0,
    ))?;

    // 3. TSF のカテゴリ
    let categories: ITfCategoryMgr = call!(CoCreateInstance(
        &CLSID_TF_CategoryMgr,
        None,
        CLSCTX_INPROC_SERVER
    ))?;
    for category in CATEGORIES {
        call!(categories.RegisterCategory(&CLSID_KINAMOCI, &category, &CLSID_KINAMOCI))?;
    }
    log!("registered: dll={path}");
    Ok(())
}

/// 登録を消す。途中まで登録された状態でも、消せるものは全部消す(各手順の失敗では止まらず、最後まで進む)。
/// 最後に、COM のクラスか TSF の入力メソッドのキーが残っていたら、失敗を返す。
pub fn unregister_server() -> Result<()> {
    // 選択中が KinaMoci なら、先に別の入力メソッドへ切り替える(消えたあとに、無効な入力メソッドに落ちないように)
    let switched_to = fallback::switch_away_from_ours();
    if let Ok(categories) = call!(CoCreateInstance::<_, ITfCategoryMgr>(
        &CLSID_TF_CategoryMgr,
        None,
        CLSCTX_INPROC_SERVER
    )) {
        for category in CATEGORIES {
            let _ =
                call!(categories.UnregisterCategory(&CLSID_KINAMOCI, &category, &CLSID_KINAMOCI));
        }
    }
    if let Ok(profiles) = call!(CoCreateInstance::<_, ITfInputProcessorProfiles>(
        &CLSID_TF_InputProcessorProfiles,
        None,
        CLSCTX_INPROC_SERVER
    )) {
        if let Ok(manager) = profiles.cast::<ITfInputProcessorProfileMgr>() {
            let _ = call!(manager.UnregisterProfile(
                &CLSID_KINAMOCI,
                LANGID_JAPANESE,
                &GUID_PROFILE,
                0
            ));
        }
        let _ = call!(profiles.Unregister(&CLSID_KINAMOCI));
    }
    let key = wide_z(&clsid_key());
    // キーがなくても(すでに消えていても)、失敗にはしない。それ以外の失敗は、覚えておく
    // SAFETY: `key` は 0 で終わる文字列
    let deleted = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr())) };
    // TSF が、選択を別のものに書き換えていたら、もう一度切り替える
    if let Some(target) = switched_to {
        fallback::restore_after_unregister(target);
    }
    // 最後まで進んだあとで、残ったものがあれば、失敗にする(`regsvr32 /u` の終了コードが 0 でなくなり、スクリプトが気づける)
    if deleted != ERROR_SUCCESS && deleted != ERROR_FILE_NOT_FOUND {
        log!("unregister: deleting the COM class key failed: {deleted:?}");
        return Err(deleted.to_hresult().into());
    }
    let remaining = remaining_keys();
    if !remaining.is_empty() {
        log!(
            "unregister: these keys are still there: {}",
            remaining.join(", ")
        );
        return Err(E_FAIL.into());
    }
    log!("unregistered");
    Ok(())
}

/// 登録を消したあとも、残っているキー(COM のクラスと、TSF の入力メソッド)。
fn remaining_keys() -> Vec<String> {
    [clsid_key(), tip_key()]
        .into_iter()
        .filter(|key| key_exists(key))
        .collect()
}

/// HKLM に登録されている、この入力メソッドの DLL のパス(`InprocServer32` の既定の値。読むだけ)。なければ `None`。
pub(crate) fn registered_dll_path() -> Option<String> {
    let subkey = wide_z(&format!("{}\\InprocServer32", clsid_key()));
    let mut buffer = vec![0u16; 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: `subkey` は 0 で終わる文字列。`buffer` は `bytes` バイトの有効な書き込み先で、`RegGetValueW` は、その長さまでしか書かない
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    // `bytes` は、終わりの 0 を含む長さ
    let len = (bytes as usize / 2).saturating_sub(1).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

/// HKLM の下に、そのキーがあるか(読み取りだけで開く)。
fn key_exists(subkey: &str) -> bool {
    let subkey = wide_z(subkey);
    let mut key = HKEY::default();
    // SAFETY: `subkey` は 0 で終わる文字列。`key` は有効な書き込み先
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ,
            &mut key,
        )
    };
    if opened != ERROR_SUCCESS {
        return false;
    }
    // SAFETY: `key` は、上で開いたキー
    let _ = unsafe { RegCloseKey(key) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::ExtractIconExW;

    #[test]
    fn guid_is_formatted_like_a_registry_key() {
        assert_eq!(
            guid_string(&CLSID_KINAMOCI),
            "{2CAD496E-FA02-4ADF-997C-75CF3CB88486}"
        );
    }

    #[test]
    fn immersive_support_is_registered() {
        // AppContainer のアプリ(検索窓など)で使うのに要る
        assert!(CATEGORIES.contains(&GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT));
        assert_eq!(
            guid_string(&GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT),
            "{13A016DF-560B-46CD-947A-4C3AF1E0E35D}"
        );
    }

    #[test]
    fn tip_key_is_under_the_ctf_tip_key() {
        assert_eq!(
            tip_key(),
            "SOFTWARE\\Microsoft\\CTF\\TIP\\{2CAD496E-FA02-4ADF-997C-75CF3CB88486}"
        );
    }

    #[test]
    fn key_exists_reads_hklm_without_writing() {
        // どの Windows にもあるキーと、ないキー(読むだけ)
        assert!(key_exists("SOFTWARE\\Microsoft"));
        assert!(!key_exists("SOFTWARE\\KinaMociTest\\NoSuchKey"));
    }

    #[test]
    fn the_icon_is_embedded_in_the_module() {
        // テストの実行ファイルにも、DLL と同じリソースが入る。番号 0 のアイコンが取り出せることを確かめる
        let exe = std::env::current_exe().unwrap();
        let exe = wide_z(&exe.to_string_lossy());
        // SAFETY: `exe` は 0 で終わる文字列。番号に -1 を渡すと、数を返すだけ(何も書かない)
        let count = unsafe { ExtractIconExW(PCWSTR(exe.as_ptr()), -1, None, None, 0) };
        assert_eq!(count, 1);
    }

    #[test]
    fn the_ime_icon_has_every_required_size_in_32_bits() {
        // Microsoft の IME の要件の大きさ。アルファ付きの 32 ビットで入れる
        let ico = include_bytes!("../../../assets/brand/kinamoci.ico");
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let entries: Vec<(u8, u16)> = (0..count)
            .map(|i| {
                let at = 6 + 16 * i;
                (ico[at], u16::from_le_bytes([ico[at + 6], ico[at + 7]]))
            })
            .collect();
        for size in [16, 20, 24, 32, 40, 48] {
            assert!(entries.contains(&(size, 32)), "{size} px がない");
        }
    }

    #[test]
    fn wide_strings_end_with_zero() {
        assert_eq!(wide_z("ab"), vec![0x61, 0x62, 0]);
        assert_eq!(wide_z(""), vec![0]);
    }
}
