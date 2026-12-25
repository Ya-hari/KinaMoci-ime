//! 少し遅れて出る補正(zenz)を作るプロセス。`kinamoci-server` が起動して、標準入出力でやり取りする。
//!
//! やり取り(1 行ずつ。UTF-8):
//! - 準備ができたら、最初に `ready`
//! - 頼み: `<番号>\t<読み>`
//! - 答え: `<番号>\t=<表記>`、作れなければ `<番号>\t-`
//!
//! 新しい行が来たら、生成中の古い頼みはやめて `-` を返す(番号のない行 `cancel` は、やめるだけ)。標準入力が閉じたら終わる(サーバーが落ちても、残らない)。
//! 通信はしない。読みと表記は、どこにも書かない。

mod check;
mod zenz;

use std::error::Error;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

/// 計算に使うスレッドの数。
const THREADS: i32 = 2;

/// 文脈の大きさ(トークン)。サーバーが頼む読みは 100 文字までなので、足りる。
const CELLS: usize = 512;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [flag, model] = &args[..] else {
        return Err("使い方: kinamoci-zenz --model <モデル.gguf>".into());
    };
    if flag != "--model" {
        return Err("使い方: kinamoci-zenz --model <モデル.gguf>".into());
    }
    let path = PathBuf::from(model);
    check::verify(&path)?;
    let backend = zenz::backend()?;
    let model = zenz::load_model(&backend, &path)?;
    let mut zenz = zenz::Zenz::new(&backend, &model, THREADS, CELLS)?;

    // 読むのは別のスレッド。生成の途中でも、新しい頼みと、サーバーの終わりに気づけるように
    let received = Arc::new(AtomicU64::new(0));
    let (send, jobs) = mpsc::channel::<(u64, String)>();
    let count = Arc::clone(&received);
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if send.send((count.load(Ordering::SeqCst) + 1, line)).is_err() {
                break;
            }
            count.fetch_add(1, Ordering::SeqCst);
        }
        // 標準入力が閉じた。生成の途中でも、終わる
        std::process::exit(0);
    });

    let mut out = std::io::stdout().lock();
    writeln!(out, "ready")?;
    out.flush()?;
    for (number, line) in jobs {
        let Some((id, reading)) = line.split_once('\t') else {
            continue;
        };
        let text = zenz.greedy(reading, || received.load(Ordering::SeqCst) > number)?;
        match text.filter(|t| !t.contains(char::is_control)) {
            Some(text) => writeln!(out, "{id}\t={text}")?,
            None => writeln!(out, "{id}\t-")?,
        }
        out.flush()?;
    }
    Ok(())
}
