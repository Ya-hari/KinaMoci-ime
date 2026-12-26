//! いま Windows に登録されている版の、設定画面を開く。
//!
//! 更新のあとも、開いたままのアプリは、前の版の DLL を読み込んでいる。そのメニューの「設定」は、DLL と同じフォルダの
//! `kinamoci-settings.exe` を開くので、前の版の設定画面が出てしまう(既定の値も、項目も古い)。そこで、
//! - インストーラーは、残した前の版のフォルダの設定画面を、新しいものに置き換える(`appentry.ps1` の `Update-OldSettings`)
//! - 設定画面は、登録されている版のフォルダになければ、登録されている版の設定画面を、同じ引数で開いて、自分は終わる
//!
//! 登録を読めない、登録されている版に設定画面がない、開けない、のどれかなら、今までどおり、自分の画面を出す。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXE_NAME: &str = "kinamoci-settings.exe";

/// 自分が、登録されている版でなければ、登録されている版の設定画面を `args` で開く。開いたら `true`(自分は終わってよい)。
pub fn hand_over(args: impl IntoIterator<Item = OsString>) -> bool {
    let Some(target) = std::env::current_exe()
        .ok()
        .zip(registered_dll())
        .and_then(|(exe, dll)| other_version(&exe, &dll))
        .filter(|target| target.is_file())
    else {
        return false;
    };
    let mut command = Command::new(&target);
    command.args(args);
    // 前の版のフォルダがカレントフォルダのままだと、次の更新で消せない
    if let Some(dir) = target.parent() {
        command.current_dir(dir);
    }
    match command.spawn() {
        Ok(child) => {
            allow_foreground(child.id());
            true
        }
        Err(_) => false,
    }
}

/// `exe` が、登録されている DLL `dll` と違う版のものなら、登録されている版の設定画面のパス。
///
/// 同じインストール先(`<インストール先>\<ハッシュ>\`)の中だけで比べる。開発中のビルドや、解除のためのコピーは、転送しない。
fn other_version(exe: &Path, dll: &Path) -> Option<PathBuf> {
    let (own, registered) = (exe.parent()?, dll.parent()?);
    let same = |a: &Path, b: &Path| {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    };
    (same(own.parent()?, registered.parent()?) && !same(own, registered))
        .then(|| registered.join(EXE_NAME))
}

/// 登録されている DLL のパス。書けるのは管理者だけ(`HKLM`)。
#[cfg(windows)]
fn registered_dll() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;

    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::{PCWSTR, w};

    // クラス ID は、`kinamoci-tsf` の `guids.rs` と同じ
    let key =
        w!("SOFTWARE\\Classes\\CLSID\\{2CAD496E-FA02-4ADF-997C-75CF3CB88486}\\InprocServer32");
    let mut buffer = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: キーの名前は 0 で終わる。`buffer` は、`bytes` バイトの有効な書き込み先(長すぎれば、失敗する)
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    }
    .ok()
    .ok()?;
    let end = buffer.iter().position(|&c| c == 0)?;
    (end > 0).then(|| OsString::from_wide(&buffer[..end]).into())
}

#[cfg(not(windows))]
fn registered_dll() -> Option<PathBuf> {
    None
}

/// 開いた設定画面が、前に出られるようにする(前に出る権利は、メニューから開かれた自分が持っている)。
#[cfg(windows)]
fn allow_foreground(pid: u32) {
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    // SAFETY: プロセスの番号を渡すだけ。失敗しても、窓が後ろに出るだけ
    let _ = unsafe { AllowSetForegroundWindow(pid) };
}

#[cfg(not(windows))]
fn allow_foreground(_pid: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(root: &str, version: &str) -> PathBuf {
        Path::new(root).join(version).join(EXE_NAME)
    }

    fn dll(root: &str, version: &str) -> PathBuf {
        Path::new(root).join(version).join("kinamoci_tsf.dll")
    }

    #[test]
    fn an_older_folder_opens_the_registered_version() {
        assert_eq!(
            other_version(&exe("KinaMoci", "old"), &dll("KinaMoci", "new")),
            Some(exe("KinaMoci", "new"))
        );
        assert_eq!(
            other_version(&exe("KINAMOCI", "old"), &dll("KinaMoci", "new")),
            Some(exe("KinaMoci", "new"))
        );
    }

    #[test]
    fn the_registered_version_opens_itself() {
        for own in ["new", "NEW"] {
            assert_eq!(
                other_version(&exe("KinaMoci", own), &dll("KinaMoci", "new")),
                None
            );
        }
    }

    #[test]
    fn a_program_outside_the_install_folder_opens_itself() {
        // 開発中のビルド、解除のためのコピー
        assert_eq!(
            other_version(&exe("target", "release"), &dll("KinaMoci", "new")),
            None
        );
        // 開発中の DLL を登録しているとき
        assert_eq!(
            other_version(&exe("KinaMoci", "old"), &dll("target", "release")),
            None
        );
        assert_eq!(
            other_version(Path::new(EXE_NAME), Path::new("kinamoci_tsf.dll")),
            None
        );
    }

    #[test]
    fn the_class_id_is_the_one_the_dll_registers() {
        assert!(include_str!("../../kinamoci-tsf/src/guids.rs").contains(
            "CLSID_KINAMOCI: GUID = GUID::from_u128(0x2CAD496E_FA02_4ADF_997C_75CF3CB88486)"
        ));
    }
}
