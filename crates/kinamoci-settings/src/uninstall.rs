//! 「アプリと機能」の「アンインストール」から呼ばれる、解除のモード(`--uninstall`)。設定画面は出さず、結果だけをメッセージで知らせる。
//!
//! 流れ:
//! 1. インストール先の exe(`--uninstall --lang ja|en`)は、自分を一時フォルダにコピーして起動し、すぐ終わる。
//!    解除がインストール先を消すとき、この exe が使用中にならないようにするため。
//! 2. コピー(`--uninstall --root <インストール先> --lang …`)は、インストール先の `scripts\uninstall.ps1` を窓を出さずに動かし、
//!    出力の「##種類 値」の行と終了コードから、結果の文を作る。
//!
//! コピーは昇格しない。一時フォルダは本人の権限で書き換えられるので、昇格は、管理者だけが書ける場所の uninstall.ps1 が行う。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 一時フォルダに作る、コピー先のフォルダの名前の頭。
const COPY_PREFIX: &str = "KinaMoci-uninstall-";
const EXE_NAME: &str = "kinamoci-settings.exe";

#[derive(Debug, PartialEq)]
pub struct Request {
    /// インストール先。あれば、一時フォルダのコピーとして解除を行う
    root: Option<PathBuf>,
    english: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Done,
    Warning,
    Failed,
}

/// 引数(プログラム名を除く)が `--uninstall` で始まれば、解除の指示を返す。
pub fn from_args(args: impl IntoIterator<Item = OsString>) -> Option<Request> {
    let mut args = args.into_iter();
    if args.next()? != "--uninstall" {
        return None;
    }
    let mut request = Request {
        root: None,
        english: false,
    };
    while let Some(arg) = args.next() {
        if arg == "--root" {
            request.root = args.next().map(PathBuf::from);
        } else if arg == "--lang" {
            request.english = args.next().is_some_and(|v| v == "en");
        }
    }
    Some(request)
}

/// 終了コードを返す(0 = 解除した、または、コピーに引き継いだ)。
pub fn run(request: &Request) -> i32 {
    let english = request.english;
    let (text, kind) = match &request.root {
        None => match relaunch(english) {
            Ok(()) => return 0,
            Err(error) => (start_failure(&error, english), Kind::Failed),
        },
        Some(root) => match run_script(root) {
            Ok((output, code)) => result_message(&output, code, english),
            Err(error) => (start_failure(&error, english), Kind::Failed),
        },
    };
    show(&text, kind);
    i32::from(kind == Kind::Failed)
}

fn relaunch(english: bool) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    // <インストール先>\<ハッシュ>\kinamoci-settings.exe
    let root = exe
        .parent()
        .and_then(Path::parent)
        .filter(|root| script_path(root).is_file())
        .ok_or_else(|| std::io::Error::other("scripts\\uninstall.ps1 が見つかりません"))?;
    let temp = std::env::temp_dir();
    remove_old_copies(&temp);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = temp.join(format!("{COPY_PREFIX}{}-{nanos}", std::process::id()));
    // 同じ名前があれば失敗する(ほかのファイルが混じったフォルダからは、起動しない)
    std::fs::create_dir(&dir)?;
    let copy = dir.join(EXE_NAME);
    std::fs::copy(&exe, &copy)?;
    Command::new(&copy)
        .arg("--uninstall")
        .arg("--root")
        .arg(root)
        .args(["--lang", if english { "en" } else { "ja" }])
        // カレントフォルダがインストール先だと、消せなくなる
        .current_dir(&dir)
        .spawn()?;
    Ok(())
}

/// 前の解除で残ったコピーを消す。使用中などで消せなければ、そのままにする。
fn remove_old_copies(temp: &Path) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        let is_copy = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(COPY_PREFIX));
        if is_copy && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let dir = entry.path();
            // 中身が exe 1 つだけの前提で、それだけを消す
            let _ = std::fs::remove_file(dir.join(EXE_NAME));
            let _ = std::fs::remove_dir(dir);
        }
    }
}

fn script_path(root: &Path) -> PathBuf {
    root.join("scripts").join("uninstall.ps1")
}

fn run_script(root: &Path) -> std::io::Result<(String, Option<i32>)> {
    let system = std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
    let mut command = Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    command
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script_path(root))
        .args(["-Clean", "-Report"])
        .current_dir(&system)
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output()?;
    Ok((
        String::from_utf8_lossy(&output.stdout).into_owned(),
        output.status.code(),
    ))
}

fn start_failure(error: &std::io::Error, english: bool) -> String {
    if english {
        format!(
            "Uninstalling could not be started. Nothing was changed.\n\n{error}\n\nYou can also run scripts\\uninstall.ps1 in the KinaMoci folder under Program Files."
        )
    } else {
        format!(
            "解除を始められませんでした。何も変更していません。\n\n{error}\n\nProgram Files の KinaMoci フォルダにある scripts\\uninstall.ps1 でも解除できます。"
        )
    }
}

/// uninstall.ps1 の出力と終了コードから、見せる文を作る。
fn result_message(output: &str, code: Option<i32>, english: bool) -> (String, Kind) {
    let reports = |prefix: &'static str| {
        output
            .lines()
            .filter_map(move |line| line.trim().strip_prefix(prefix))
    };
    let error = reports("##ERROR ").next_back();
    // 0 = 消えた、2 = 消えたが注意がある
    if error.is_some() || !matches!(code, Some(0 | 2)) {
        let text = error_text(error.unwrap_or("unknown"), english);
        let log = if english {
            "Details (in Japanese):"
        } else {
            "詳しい記録:"
        };
        return (
            format!("{text}\n\n{log} %TEMP%\\KinaMoci-uninstall.log"),
            Kind::Failed,
        );
    }
    let mut warnings: Vec<&str> = reports("##WARN ")
        .filter_map(|code| warning_text(code, english))
        .collect();
    if code == Some(2) && warnings.is_empty() {
        warnings.extend(warning_text("selected", english));
    }
    let mut text = String::from(if english {
        "KinaMoci was uninstalled.\n\nYour settings (%APPDATA%\\KinaMoci) were kept."
    } else {
        "KinaMoci を解除しました。\n\n設定(%APPDATA%\\KinaMoci)は残しています。"
    });
    let kind = if warnings.is_empty() {
        Kind::Done
    } else {
        Kind::Warning
    };
    for warning in warnings {
        text.push_str("\n\n・");
        text.push_str(warning);
    }
    (text, kind)
}

fn error_text(code: &str, english: bool) -> &'static str {
    match (code, english) {
        ("noime", false) => {
            "KinaMoci 以外に使える日本語の入力メソッドがないので、解除していません(何も変更していません)。\n\n先に、「設定 > 時刻と言語 > 言語と地域 > 日本語 > 言語のオプション > キーボードの追加」で、Microsoft IME を追加してください。"
        }
        ("noime", true) => {
            "There is no other Japanese input method, so nothing was changed.\n\nFirst add Microsoft IME under Settings > Time & language > Language & region > Japanese > Language options > Add a keyboard."
        }
        ("uac", false) => "管理者の確認が取れなかったので、解除していません。",
        ("uac", true) => {
            "Administrator permission was not granted, so KinaMoci was not uninstalled."
        }
        ("register", false) => {
            "入力メソッドの登録を消しきれませんでした。サインアウトしてから、もう一度アンインストールしてください。\n\n打てないときは、Win+Space で別の入力メソッドを選ぶか、スタートメニューの「KinaMoci の復旧」を使ってください。"
        }
        ("register", true) => {
            "The input method could not be fully removed. Sign out, then uninstall again.\n\nIf you cannot type, press Win+Space and choose another input method, or use the KinaMoci recovery shortcut in the Start menu."
        }
        (_, false) => "解除できませんでした。",
        (_, true) => "KinaMoci could not be uninstalled.",
    }
}

/// 知らない注意は、出さない。
fn warning_text(code: &str, english: bool) -> Option<&'static str> {
    Some(match (code, english) {
        ("selected", false) => {
            "選択中の入力メソッドの記録が、使えないものを指しています。打てないときは、Win+Space で選び直すか、Win+R で ctfmon を実行してください。"
        }
        ("selected", true) => {
            "The selected input method may be unusable. If you cannot type, press Win+Space to choose one, or press Win+R and run ctfmon."
        }
        ("leftover", false) => {
            "使用中のファイルが、Program Files の KinaMoci フォルダに残りました。サインアウトか再起動のあとで、消せます。"
        }
        ("leftover", true) => {
            "Some files in use were left in the KinaMoci folder under Program Files. You can delete them after signing out or restarting."
        }
        ("serverstop", false) => {
            "KinaMoci のサーバーを止められませんでした。タスクマネージャーで kinamoci-server を終了してください。"
        }
        ("serverstop", true) => {
            "The KinaMoci server could not be stopped. End kinamoci-server in Task Manager."
        }
        ("task", false) => {
            "ログオンのときの起動のタスクを消せませんでした。タスクスケジューラの KinaMoci フォルダから消してください。"
        }
        ("task", true) => {
            "The sign-in task could not be deleted. Delete it from the KinaMoci folder in Task Scheduler."
        }
        ("startmenu", false) => "スタートメニューのショートカットを消せませんでした。",
        ("startmenu", true) => "The Start menu shortcuts could not be removed.",
        ("entry", false) => "「インストールされているアプリ」の項目を消せませんでした。",
        ("entry", true) => "KinaMoci could not be removed from Installed apps.",
        _ => return None,
    })
}

#[cfg(windows)]
fn show(text: &str, kind: Kind) {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    use windows::core::{HSTRING, w};

    let icon = match kind {
        Kind::Done => MB_ICONINFORMATION,
        Kind::Warning => MB_ICONWARNING,
        Kind::Failed => MB_ICONERROR,
    };
    // SAFETY: このプロセスの設定を変えるだけで、ポインタは渡さない。ウィンドウを作る前に呼ぶ
    // 失敗しても、文字がぼやけるだけ
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: 渡す文字列は、呼び出しの間生きている、NUL で終わる UTF-16。親のウィンドウはない
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("KinaMoci"),
            MB_OK | MB_SETFOREGROUND | icon,
        );
    }
}

#[cfg(not(windows))]
fn show(text: &str, _kind: Kind) {
    eprintln!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Option<Request> {
        from_args(args.iter().map(OsString::from))
    }

    #[test]
    fn only_uninstall_as_the_first_argument() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&["--page", "--uninstall"]), None);
        assert_eq!(
            parse(&["--uninstall"]),
            Some(Request {
                root: None,
                english: false
            })
        );
        assert_eq!(
            parse(&[
                "--uninstall",
                "--root",
                r"C:\Program Files\KinaMoci",
                "--lang",
                "en"
            ]),
            Some(Request {
                root: Some(PathBuf::from(r"C:\Program Files\KinaMoci")),
                english: true
            })
        );
    }

    #[test]
    fn success_with_and_without_warnings() {
        let (text, kind) = result_message("登録を消しました\r\n", Some(0), false);
        assert_eq!(kind, Kind::Done);
        assert!(text.starts_with("KinaMoci を解除しました。"));

        let output = "##WARN leftover\r\n##WARN unknown-code\r\n##WARN task\r\n";
        let (text, kind) = result_message(output, Some(0), true);
        assert_eq!(kind, Kind::Warning);
        assert_eq!(text.matches('・').count(), 2);

        // 終了コード 2 は、行がなくても注意を出す
        assert_eq!(result_message("", Some(2), false).1, Kind::Warning);
    }

    #[test]
    fn failures() {
        let (text, kind) = result_message("##ERROR uac\r\n", Some(1), false);
        assert_eq!(kind, Kind::Failed);
        assert!(text.starts_with("管理者の確認が取れなかった"));
        assert!(text.contains(r"%TEMP%\KinaMoci-uninstall.log"));
        // 行を出さずに失敗した(スクリプトが動かなかった、など)
        for code in [Some(1), None] {
            let (text, kind) = result_message("", code, true);
            assert_eq!(kind, Kind::Failed);
            assert!(text.starts_with("KinaMoci could not be uninstalled."));
        }
    }

    #[test]
    fn old_copies_are_removed_and_nothing_else() {
        let temp = std::env::temp_dir().join(format!("kinamoci-copies-{}", std::process::id()));
        let old = temp.join(format!("{COPY_PREFIX}1-2"));
        let other = temp.join("other");
        for dir in [&old, &other] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(EXE_NAME), b"x").unwrap();
        }
        std::fs::write(temp.join(format!("{COPY_PREFIX}log")), b"x").unwrap();
        remove_old_copies(&temp);
        assert!(!old.exists());
        assert!(other.join(EXE_NAME).exists());
        assert!(temp.join(format!("{COPY_PREFIX}log")).exists());
        std::fs::remove_dir_all(temp).unwrap();
    }
}
