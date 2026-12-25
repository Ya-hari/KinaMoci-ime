//! 手で試す: モデルをダウンロードして、確かめて、置く(voice は約 690 MB、zenz は約 21 MB)。
//!
//! cargo run -p kinamoci-update --example model -- voice|zenz <置き場所>
use std::sync::atomic::AtomicBool;

use kinamoci_update::Model;

fn main() {
    let model = match std::env::args().nth(1).as_deref() {
        Some("voice") => Model::voice(),
        Some("zenz") => Model::zenz(),
        _ => panic!("voice か zenz"),
    };
    let dir = std::env::args().nth(2).expect("置き場所");
    let dir = std::path::Path::new(&dir);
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
