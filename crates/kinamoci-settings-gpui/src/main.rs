//! KinaMoci の設定画面の GPUI 版(試作)。画面は `window`(解除は `uninstall_window`)、パイプは `worker` のスレッド。
#![windows_subsystem = "windows"]

mod open;
mod theme;
mod trace;
mod uninstall;
mod uninstall_window;
mod window;
// 保存(`Command::Save`)は、見た目などのページを移すまで使わないが、Slint 版と同じ形で持っておく
#[allow(dead_code)]
mod worker;

fn main() {
    // 「アプリと機能」の「アンインストール」。設定画面は作らない
    if let Some(request) = uninstall::from_args(std::env::args_os().skip(1)) {
        std::process::exit(uninstall::run(&request));
    }
    let page = open::page_from_args(std::env::args().skip(1)).unwrap_or(open::Page::Home);
    window::run(page);
}
