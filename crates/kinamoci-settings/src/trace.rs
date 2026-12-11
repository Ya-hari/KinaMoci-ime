//! 解除の流れの記録(調べるときだけ)。環境変数 `KINAMOCI_UNINSTALL_TRACE` に、書き出すファイルの場所を入れたときだけ動く。
//!
//! 書くのは、時刻・プロセス番号・出来事・件数・終了コードだけ(パスや、スクリプトの出力の中身は書かない)。
//! 最初の exe とコピーが、同じファイルに続けて書く(1 行ずつ追記する)。

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static TRACE: OnceLock<Option<Mutex<File>>> = OnceLock::new();

fn file() -> Option<&'static Mutex<File>> {
    TRACE
        .get_or_init(|| {
            let path = std::env::var_os("KINAMOCI_UNINSTALL_TRACE")?;
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()?;
            Some(Mutex::new(file))
        })
        .as_ref()
}

/// 記録を取る設定になっているか(定期的な記録を、取らないときに動かさないため)。
pub fn enabled() -> bool {
    file().is_some()
}

/// 1 行を足す。「Unix 時刻(ミリ秒) pid スレッド 出来事」。
pub fn log(message: impl AsRef<str>) {
    let Some(file) = file() else { return };
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    if let Ok(mut file) = file.lock() {
        let _ = writeln!(
            file,
            "{millis} pid={} {:?} {}",
            std::process::id(),
            std::thread::current().id(),
            message.as_ref()
        );
    }
}

/// panic も記録に残す(画面のスレッドが panic すると、窓が消えるだけで、気づけないため)。
pub fn install_panic_hook() {
    if !enabled() {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info
            .location()
            .map_or_else(String::new, |l| format!("{}:{}", l.file(), l.line()));
        log(format!("PANIC at {place}"));
        previous(info);
    }));
}
