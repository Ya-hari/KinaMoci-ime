//! 緊急停止のファイル(`disable`)。困ったときに、このファイルを作れば、IME はキーを何も受け取らなくなる(アンインストールしなくてよい)。
//!
//! 置き場所は 2 つ:
//! - **全員用:** `%ProgramFiles%\KinaMoci\disable`(DLL の置き場所の 1 つ上)。管理者だけが作れる。AppContainer のアプリ
//!   (スタートメニューの検索窓など)も、読める
//! - **本人用:** `%LOCALAPPDATA%\KinaMoci\disable`。AppContainer のアプリには、別の場所に見えるか読めないので、**見ない**
//!
//! **読めないときは、止める側に倒す。** 「ない」と分かったときだけ、止めない。「ある」と、「アクセス拒否などで分からない」は、止める。
//! (`Path::exists()` は、エラーも「ない」にしてしまうので、使わない。)

use std::io::ErrorKind;
use std::path::Path;

/// ファイルを調べた結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// ない(はっきり分かった)
    Absent,
    /// ある
    Present,
    /// 分からない(アクセス拒否など、「ない」以外のエラー)
    Unknown,
}

/// `path` のファイルを調べる。
pub fn probe(path: &Path) -> Probe {
    match std::fs::metadata(path) {
        Ok(_) => Probe::Present,
        // 途中がファイルのとき(Linux では `NotADirectory`、Windows では `NotFound`)も、そのファイルは、ないと分かる
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Probe::Absent
        }
        Err(_) => Probe::Unknown,
    }
}

/// 止める理由(ログ用)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    MachineFile,
    MachineUnreadable,
    UserFile,
    UserUnreadable,
}

impl Reason {
    pub fn describe(self) -> &'static str {
        match self {
            Reason::MachineFile => "the disable file exists next to the install folder",
            Reason::MachineUnreadable => {
                "could not check the disable file next to the install folder"
            }
            Reason::UserFile => "the disable file exists for this user",
            Reason::UserUnreadable => "could not check the disable file for this user",
        }
    }
}

/// 止めるか。止めるなら、その理由。
/// `user` は、AppContainer のときは見ない(`None`)。
pub fn decide(machine: Probe, user: Option<Probe>) -> Option<Reason> {
    match machine {
        Probe::Present => return Some(Reason::MachineFile),
        Probe::Unknown => return Some(Reason::MachineUnreadable),
        Probe::Absent => {}
    }
    match user? {
        Probe::Present => Some(Reason::UserFile),
        Probe::Unknown => Some(Reason::UserUnreadable),
        Probe::Absent => None,
    }
}

#[cfg(windows)]
pub use windows_impl::check;
#[cfg(windows)]
pub(crate) use windows_impl::is_app_container;

#[cfg(windows)]
mod windows_impl {
    use std::path::{Path, PathBuf};

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenIsAppContainer};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    use super::{Probe, Reason, decide, probe};
    use crate::{log, registration};

    /// このプロセスが、AppContainer で動いているか。調べられなければ、そうだと見なす(本人用のファイルを見ない。全員用は、必ず見る。サーバーは、起動しない)。
    pub(crate) fn is_app_container() -> bool {
        let mut token = HANDLE::default();
        // SAFETY: 自分のプロセスのハンドル(疑似ハンドル)で、トークンを開く。`token` は有効な書き込み先
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
            return true;
        }
        let mut value = 0u32;
        let mut returned = 0u32;
        // SAFETY: `value` は、`u32`(DWORD)の大きさの有効な書き込み先。`token` は、上で開いたトークン
        let result = unsafe {
            GetTokenInformation(
                token,
                TokenIsAppContainer,
                Some((&mut value as *mut u32).cast()),
                std::mem::size_of::<u32>() as u32,
                &mut returned,
            )
        };
        // SAFETY: `token` は、上で開いたハンドル
        let _ = unsafe { CloseHandle(token) };
        result.is_err() || value != 0
    }

    /// 全員用の置き場所(DLL の置き場所の 1 つ上のフォルダ)。DLL の場所が分からなければ `None`。
    fn machine_dir() -> Option<PathBuf> {
        let dll = registration::dll_path().ok()?;
        Path::new(&dll)
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
    }

    /// 止めるべきなら、その理由。
    pub fn check() -> Option<Reason> {
        // DLL の場所が分からないときは、全員用を調べられないので、止める側に倒す
        let machine = machine_dir().map_or(Probe::Unknown, |dir| probe(&dir.join("disable")));
        let user = if is_app_container() {
            None
        } else {
            Some(log::app_dir().map_or(Probe::Unknown, |dir| probe(&dir.join("disable"))))
        };
        decide(machine, user)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_absence_does_not_stop() {
        assert_eq!(decide(Probe::Absent, Some(Probe::Absent)), None);
        assert_eq!(decide(Probe::Absent, None), None);
    }

    #[test]
    fn a_machine_file_stops_everything() {
        assert_eq!(
            decide(Probe::Present, Some(Probe::Absent)),
            Some(Reason::MachineFile)
        );
        // AppContainer(本人用は見ない)でも、止まる
        assert_eq!(decide(Probe::Present, None), Some(Reason::MachineFile));
    }

    #[test]
    fn unreadable_means_stop() {
        assert_eq!(
            decide(Probe::Unknown, None),
            Some(Reason::MachineUnreadable)
        );
        assert_eq!(
            decide(Probe::Absent, Some(Probe::Unknown)),
            Some(Reason::UserUnreadable)
        );
    }

    #[test]
    fn a_user_file_stops_only_when_it_is_looked_at() {
        assert_eq!(
            decide(Probe::Absent, Some(Probe::Present)),
            Some(Reason::UserFile)
        );
        // AppContainer では、本人用は見ないので、止まらない
        assert_eq!(decide(Probe::Absent, None), None);
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kinamoci-stop-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn probe_tells_absent_from_present() {
        let dir = temp_dir("probe");
        let file = dir.join("disable");
        assert_eq!(probe(&file), Probe::Absent);
        std::fs::write(&file, "").unwrap();
        assert_eq!(probe(&file), Probe::Present);
        // フォルダがない
        assert_eq!(probe(&dir.join("no-such").join("disable")), Probe::Absent);
        // ファイルを、フォルダのつもりでたどる(OS によって、エラーの種類が違う)
        assert_eq!(probe(&file.join("disable")), Probe::Absent);
        assert_eq!(probe(&file.join("x").join("disable")), Probe::Absent);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn probe_is_unknown_for_a_path_that_cannot_be_checked() {
        // 名前に使えない文字(`*`)を含む: 「ない」ではなく、エラーになる
        let path = std::path::Path::new("C:\\kinamoci*?\\disable");
        assert_eq!(probe(path), Probe::Unknown);
    }
}
