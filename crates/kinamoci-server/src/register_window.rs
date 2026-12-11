//! ユーザー辞書の登録の窓を開く(入力中の Ctrl+F7)。
//!
//! 窓は、設定画面のプログラム(`kinamoci-settings.exe`)を、登録の窓だけの形(`--register-word <読み>`)で開く。
//! DLL がアプリの中に文字を打てる窓を作ると、その窓への入力でまた IME が動いてややこしいため、別のプログラムにする。
//! 開くのは、DLL ではなくサーバー(ストアアプリの中からでも開けるように)。
//!
//! 読みは、起動の引数で渡す。同じユーザーのほかのプログラムからは、見える。外には出ない。

use std::path::PathBuf;
use std::process::Command;

/// 設定画面のプログラムの場所(サーバーの隣)。なければ `None`。
fn settings_exe() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let exe = dir.join("kinamoci-settings.exe");
    exe.is_file().then_some(exe)
}

/// 登録の窓を開く。開けたら `true`。
pub fn open(reading: &str) -> bool {
    let Some(exe) = settings_exe() else {
        return false;
    };
    Command::new(exe)
        .arg("--register-word")
        .arg(reading)
        .spawn()
        .is_ok()
}
