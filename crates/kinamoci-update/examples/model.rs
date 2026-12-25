//! 手で試す: 音声入力のモデルをダウンロードして、確かめて、置く(約 690 MB)。
//!
//! cargo run -p kinamoci-update --example model -- <置き場所>
use std::sync::atomic::AtomicBool;

use kinamoci_update::Model;

fn main() {
    let dir = std::env::args().nth(1).expect("置き場所");
    let dir = std::path::Path::new(&dir);
    let model = Model::voice();
    let mut shown = u64::MAX;
    let result = model.download(dir, &AtomicBool::new(false), &mut |n| {
        let percent = n * 100 / model.size();
        if percent != shown {
            shown = percent;
            eprint!("\r{percent}%");
        }
    });
    eprintln!();
    match result {
        Ok(()) => println!("置いた: {}({})", dir.display(), model.installed(dir)),
        Err(e) => {
            eprintln!("NG: {e}");
            std::process::exit(1);
        }
    }
}
