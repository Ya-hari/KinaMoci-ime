//! 簡単なファイルのログ。
//!
//! DLL はアプリの中で動くので、失敗してもアプリには何も見えない。そこで、`%LOCALAPPDATA%\KinaMoci\log\tsf.log` に書く。
//! 書くのは、起動(`Activate`)・終了(`Deactivate`)・登録・エラー(パニックや編集の失敗)のとき。キーを打つたびには書かない。
//! ログを書く処理が失敗しても、アプリには影響させない(エラーは捨てる)。
//! ファイルが 1MB を超えたら、`tsf.log.old` に回して、新しく書き始める。

use std::ffi::OsString;
use std::io::Write;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath};

const MAX_BYTES: u64 = 1 << 20;

/// `%LOCALAPPDATA%\KinaMoci` の場所。
///
/// 環境変数がないアプリ(環境を作り直して起動されたもの)でも分かるように、そのときは Windows に聞く。
/// ここが分からないと、緊急停止のファイルを調べられず、IME が止まるため(`stop.rs`)。
pub fn app_dir() -> Option<PathBuf> {
    local_app_data(std::env::var_os("LOCALAPPDATA"), known_local_app_data)
        .map(|dir| dir.join("KinaMoci"))
}

/// 環境変数の値が、絶対パスなら、それを使う。ない・空・相対パスなら、`ask` に聞く。
fn local_app_data(env: Option<OsString>, ask: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    env.map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(ask)
}

/// Windows に、このユーザーの `AppData\Local` の場所を聞く。
fn known_local_app_data() -> Option<PathBuf> {
    // SAFETY: GUID は有効な参照。返る文字列は、下で解放する
    let raw =
        unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, None) }.ok()?;
    // SAFETY: `raw` は、成功した呼び出しが返した、0 で終わる文字列
    let path = PathBuf::from(OsString::from_wide(unsafe { raw.as_wide() }));
    // SAFETY: `SHGetKnownFolderPath` が確保した領域は、`CoTaskMemFree` で解放する
    unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
    Some(path)
}

#[cfg(not(test))]
fn log_path() -> Option<PathBuf> {
    app_dir().map(|dir| dir.join("log").join("tsf.log"))
}

/// テストでは、実機のログを汚さないように、一時フォルダに書く。
#[cfg(test)]
fn log_path() -> Option<PathBuf> {
    Some(
        std::env::temp_dir()
            .join("kinamoci-tsf-test-log")
            .join("tsf.log"),
    )
}

/// `path` に1行足す。ディレクトリがなければ作る。`max_bytes` を超えていたら、`.old` に回してから書く。
/// 時刻は UNIX 時間の秒(Windows の API を増やさないため)。プロセスの ID も付ける(どのアプリのログか分かるように)。
fn write_at(path: &Path, message: &str, max_bytes: u64) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > max_bytes) {
        let _ = std::fs::rename(path, path.with_extension("log.old"));
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let _ = writeln!(file, "{secs} pid={} {message}", std::process::id());
}

/// 1行書く。
pub fn write(message: &str) {
    if let Some(path) = log_path() {
        write_at(&path, message, MAX_BYTES);
    }
}

/// 書式付きでログを書く。
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::log::write(&format!($($arg)*))
    };
}
pub(crate) use log;

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用の、空の一時フォルダ(プロセスごと・テストごとに別の名前)。
    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kinamoci-log-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn writes_lines_and_creates_missing_directories() {
        let dir = temp_dir("write");
        // log\ のフォルダがまだなくても、作って書く
        let path = dir.join("log").join("tsf.log");
        write_at(&path, "first", MAX_BYTES);
        write_at(&path, "second", MAX_BYTES);
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        // 「時刻 pid=番号 メッセージ」の形
        let pid = format!("pid={} ", std::process::id());
        assert!(lines[0].contains(&pid) && lines[0].ends_with(" first"));
        assert!(lines[1].ends_with(" second"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotates_when_the_file_is_too_large() {
        let dir = temp_dir("rotate");
        let path = dir.join("tsf.log");
        // 上限を 100 バイトにして、超えるまで書く
        for i in 0..20 {
            write_at(&path, &format!("line {i}"), 100);
        }
        let old = dir.join("tsf.log.old");
        assert!(old.exists(), "上限を超えたら、.old に回す");
        assert!(std::fs::metadata(&path).unwrap().len() <= 200);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_local_app_data_folder_is_found_without_the_environment_variable() {
        let asked = || Some(PathBuf::from(r"C:\known"));
        assert_eq!(
            local_app_data(Some(r"C:\env".into()), asked),
            Some(PathBuf::from(r"C:\env"))
        );
        for env in [None, Some("".into()), Some("relative".into())] {
            assert_eq!(local_app_data(env, asked), Some(PathBuf::from(r"C:\known")));
        }
        // 実際に Windows に聞いて、絶対パスが返る
        assert!(known_local_app_data().is_some_and(|path| path.is_absolute()));
    }

    #[test]
    fn tests_do_not_write_to_the_real_log() {
        assert!(log_path().unwrap().starts_with(std::env::temp_dir()));
    }

    #[test]
    fn writing_to_an_unwritable_place_does_not_panic() {
        // ファイルがある場所を、フォルダとして使おうとする(書けない)。エラーは捨てて、パニックしない
        let dir = temp_dir("unwritable");
        std::fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        write_at(&blocker.join("log").join("tsf.log"), "ignored", MAX_BYTES);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
