//! サーバー(`kinamoci-server.exe`)の自動起動。DLL の隣のサーバーを、条件を満たすときだけ、待たずに起動する。
//!
//! 起動してよい条件(すべて満たすとき):
//! - **緊急停止のファイル(`disable`)がない。** `%LOCALAPPDATA%\KinaMoci\disable`(本人用)と、
//!   DLL の置き場所の 1 つ上のフォルダ(`%ProgramFiles%\KinaMoci\disable`。この PC の全員用)の、どちらにも
//! - **HKLM に登録されている DLL が、自分自身である。** 解除のあと、読み込んだままの古い DLL が、サーバーを起動し直さないため
//! - **昇格したアプリではない。** サーバーが、管理者の権限で動かないため
//! - **自分の隣に、`kinamoci-server.exe` がある**
//!
//! 起動の回数と間隔(1 回の `Activate` で 3 回まで、30 秒以上の間隔)は、`backend.rs` が決める。
//! 起動の競争(複数のアプリが、同時に起動する)は、サーバーが、起動したらすぐ 1 つに絞るので(`kinamoci-server` の `single.rs`)、
//! 余分に起動したものは、何もせずに終わる。
//!
//! AppContainer のアプリは、プロセスを起動できないので、起動は失敗する(そのアプリは、ログオンのときに起動したサーバーに、つなぐだけ)。

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CreateProcessW,
    GetCurrentProcess, OpenProcessToken, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::log::{self, log};
use crate::registration;

/// 起動してよいかを決めるための、まわりの状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conditions {
    /// `%LOCALAPPDATA%\KinaMoci\disable` がある
    pub disabled_for_user: bool,
    /// DLL の置き場所の 1 つ上のフォルダに `disable` がある
    pub disabled_for_machine: bool,
    /// HKLM に登録されている DLL のパス
    pub registered_dll: Option<String>,
    /// この DLL のパス
    pub own_dll: String,
    /// このアプリが、昇格している(または、調べられなかった)
    pub elevated: bool,
    /// DLL の隣に、サーバーがある
    pub server_exists: bool,
}

/// 起動してはいけない理由(ログ用)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    DisabledForUser,
    DisabledForMachine,
    NotRegistered,
    RegisteredElsewhere,
    Elevated,
    NoServerFile,
}

impl Refusal {
    pub fn describe(self) -> &'static str {
        match self {
            Refusal::DisabledForUser => "the disable file exists for this user",
            Refusal::DisabledForMachine => "the disable file exists next to the install folder",
            Refusal::NotRegistered => "this input method is not registered",
            Refusal::RegisteredElsewhere => "the registered DLL is not this one",
            Refusal::Elevated => "this app is elevated",
            Refusal::NoServerFile => "kinamoci-server.exe is not next to the DLL",
        }
    }
}

/// パスを、比べられる形にする(大文字・小文字と、末尾の区切りの違いを、無視する)。
fn normalize(path: &str) -> String {
    path.trim().trim_end_matches(['\\', '/']).to_lowercase()
}

/// 起動してよいか。だめなら、その理由。
pub fn decide(c: &Conditions) -> Result<(), Refusal> {
    if c.disabled_for_user {
        return Err(Refusal::DisabledForUser);
    }
    if c.disabled_for_machine {
        return Err(Refusal::DisabledForMachine);
    }
    match &c.registered_dll {
        None => return Err(Refusal::NotRegistered),
        Some(registered) if normalize(registered) != normalize(&c.own_dll) => {
            return Err(Refusal::RegisteredElsewhere);
        }
        Some(_) => {}
    }
    if c.elevated {
        return Err(Refusal::Elevated);
    }
    if !c.server_exists {
        return Err(Refusal::NoServerFile);
    }
    Ok(())
}

/// このプロセスが、昇格している(管理者として動いている)か。調べられなければ、昇格していると見なす(起動しない側に倒す)。
fn is_elevated() -> bool {
    let mut token = HANDLE::default();
    // SAFETY: 自分のプロセスのハンドル(疑似ハンドル)で、トークンを開く。`token` は有効な書き込み先
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return true;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: `elevation` は、`TOKEN_ELEVATION` の大きさの有効な書き込み先。`token` は、上で開いたトークン
    let result = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    // SAFETY: `token` は、上で開いたハンドル
    let _ = unsafe { CloseHandle(token) };
    result.is_err() || elevation.TokenIsElevated != 0
}

fn server_path_next_to(dll: &Path) -> Option<PathBuf> {
    dll.parent().map(|dir| dir.join("kinamoci-server.exe"))
}

/// いまの状態を調べる。
fn conditions() -> Option<(Conditions, PathBuf)> {
    let own_dll = registration::dll_path().ok()?;
    let own = PathBuf::from(&own_dll);
    let server = server_path_next_to(&own)?;
    // DLL は `<インストール先>\<ハッシュ>\kinamoci_tsf.dll` にあるので、1 つ上が、全員用の置き場所
    let machine_dir = own.parent().and_then(Path::parent).map(Path::to_path_buf);
    let c = Conditions {
        disabled_for_user: log::is_disabled(),
        disabled_for_machine: machine_dir.is_some_and(|dir| dir.join("disable").exists()),
        registered_dll: registration::registered_dll_path(),
        own_dll,
        elevated: is_elevated(),
        server_exists: server.is_file(),
    };
    Some((c, server))
}

fn wide_z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// サーバーを起動する(待たない)。条件を満たさないとき・起動に失敗したときは `false`。
pub fn launch() -> bool {
    let Some((c, server)) = conditions() else {
        return false;
    };
    if let Err(reason) = decide(&c) {
        log!("not starting the server: {}", reason.describe());
        return false;
    }
    spawn(&server)
}

/// `server` を、窓なしで起動する(待たない)。起動できたら `true`。
fn spawn(server: &Path) -> bool {
    let server_w = wide_z(&server.to_string_lossy());
    // `CreateProcessW` は、コマンドラインを書き換えることがあるので、書き込める領域を渡す。実行ファイルは、引用符で囲む
    let mut command = wide_z(&format!("\"{}\"", server.to_string_lossy()));
    let dir_w = server
        .parent()
        .map(|d| wide_z(&d.to_string_lossy()))
        .unwrap_or_default();
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..STARTUPINFOW::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // アプリが、「閉じたら、子のプロセスも終わらせる」ジョブに入っていても、サーバーは、アプリより長く生きる。
    // ジョブが、抜けることを許さないとき(アクセス拒否)は、抜けずに起動する
    let mut flags: PROCESS_CREATION_FLAGS =
        CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB;
    for attempt in 0..2 {
        // SAFETY: `server_w`・`command`・`dir_w` は、0 で終わる、有効な文字列。`startup`・`info` は有効な領域。ハンドルは継承しない
        let result = unsafe {
            CreateProcessW(
                PCWSTR(server_w.as_ptr()),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                flags,
                None,
                if dir_w.is_empty() {
                    PCWSTR::null()
                } else {
                    PCWSTR(dir_w.as_ptr())
                },
                &startup,
                &mut info,
            )
        };
        match result {
            Ok(()) => {
                // SAFETY: `CreateProcessW` が返した、この値だけが持つハンドル
                unsafe {
                    let _ = CloseHandle(info.hThread);
                    let _ = CloseHandle(info.hProcess);
                }
                log!("started the server: pid={}", info.dwProcessId);
                return true;
            }
            Err(e) if attempt == 0 && e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
                flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
                // コマンドラインが書き換えられているかもしれないので、作り直す
                command = wide_z(&format!("\"{}\"", server.to_string_lossy()));
            }
            Err(e) => {
                log!("cannot start the server: {e}");
                return false;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> Conditions {
        Conditions {
            disabled_for_user: false,
            disabled_for_machine: false,
            registered_dll: Some(r"C:\Program Files\KinaMoci\abc\kinamoci_tsf.dll".into()),
            own_dll: r"C:\Program Files\KinaMoci\abc\kinamoci_tsf.dll".into(),
            elevated: false,
            server_exists: true,
        }
    }

    #[test]
    fn starts_only_when_everything_is_met() {
        assert_eq!(decide(&ok()), Ok(()));
    }

    #[test]
    fn each_condition_can_stop_it() {
        type Change = Box<dyn Fn(&mut Conditions)>;
        let cases: [(Change, Refusal); 6] = [
            (
                Box::new(|c| c.disabled_for_user = true),
                Refusal::DisabledForUser,
            ),
            (
                Box::new(|c| c.disabled_for_machine = true),
                Refusal::DisabledForMachine,
            ),
            (
                Box::new(|c| c.registered_dll = None),
                Refusal::NotRegistered,
            ),
            (
                Box::new(|c| {
                    c.registered_dll =
                        Some(r"C:\Program Files\KinaMoci\def\kinamoci_tsf.dll".into())
                }),
                Refusal::RegisteredElsewhere,
            ),
            (Box::new(|c| c.elevated = true), Refusal::Elevated),
            (Box::new(|c| c.server_exists = false), Refusal::NoServerFile),
        ];
        for (change, expected) in cases {
            let mut c = ok();
            change(&mut c);
            assert_eq!(decide(&c), Err(expected));
        }
    }

    #[test]
    fn the_registered_path_is_compared_ignoring_case_and_trailing_separators() {
        let mut c = ok();
        c.registered_dll = Some(r"c:\program files\kinamoci\ABC\KINAMOCI_TSF.DLL".into());
        assert_eq!(decide(&c), Ok(()));
        assert_eq!(normalize(r"C:\x\"), normalize(r"c:\X"));
    }

    #[test]
    fn a_stale_dll_after_an_update_does_not_start_the_server() {
        // 更新のあと、古い DLL を読み込んだままのアプリ(登録は、新しい DLL を指している)
        let mut c = ok();
        c.own_dll = r"C:\Program Files\KinaMoci\old\kinamoci_tsf.dll".into();
        assert_eq!(decide(&c), Err(Refusal::RegisteredElsewhere));
    }

    #[test]
    fn the_server_is_looked_for_next_to_the_dll() {
        let server = server_path_next_to(Path::new(r"C:\a\b\kinamoci_tsf.dll")).unwrap();
        assert_eq!(server, PathBuf::from(r"C:\a\b\kinamoci-server.exe"));
    }

    #[test]
    fn spawn_starts_a_process_without_waiting_and_reports_failure() {
        // 無害で、すぐ終わる実行ファイルで、起動の部分だけを確かめる(サーバーも登録も使わない)
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap();
        assert!(spawn(&system.join("System32").join("hostname.exe")));
        assert!(!spawn(
            &system.join("System32").join("kinamoci-no-such.exe")
        ));
    }

    #[test]
    fn this_test_process_is_not_treated_as_elevated_unless_it_is() {
        // 値は、動かす人の権限による。呼べて、落ちないことだけを確かめる
        let _ = is_elevated();
    }
}
