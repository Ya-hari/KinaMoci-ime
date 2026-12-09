//! KinaMoci の設定画面。画面は Slint(`ui/`)、設定とサーバーの結線は `ui_bridge`、パイプは `worker` のスレッド。
#![windows_subsystem = "windows"]

mod model;
mod open;
mod ui_bridge;
mod uninstall;
mod worker;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    // 「アプリと機能」の「アンインストール」。設定画面は作らない
    if let Some(request) = uninstall::from_args(std::env::args_os().skip(1)) {
        std::process::exit(uninstall::run(&request));
    }
    let app = App::new()?;
    if let Some(page) = open::page_from_args(std::env::args().skip(1)) {
        app.global::<Ui>().set_page(page);
    }
    let bridge = ui_bridge::install(&app);
    let result = app.run();
    // 画面を閉じる直前の変更も、書いてから終わる
    drop(app);
    bridge.finish();
    result
}
