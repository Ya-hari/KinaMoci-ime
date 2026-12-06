//! kinamoci-ctl: サーバーの状態を見る・止める、コンソール用のコマンド。使い方と終了コードは、`kinamoci_server::ctl`。

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(kinamoci_server::ctl::run(&args));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("kinamoci-ctl は、Windows でだけ動きます");
    std::process::exit(1);
}
