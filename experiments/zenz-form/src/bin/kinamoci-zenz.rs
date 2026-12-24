//! 別の実行ファイルにする形の試作。標準入力の 1 行(読み)に、標準出力の 1 行で答える。
//! 標準入力が閉じたら終わる(サーバーが落ちても、残らない)。
//!
//! 答え: `=<表記>`、生成できなければ `-`。`:memory` には、メモリの 3 つの数。準備ができたら、最初に `ready`。

use std::error::Error;
use std::io::{BufRead, Write};
use std::path::PathBuf;

use clap::Parser;
use zenz_form::{memory, zenz};

#[derive(Parser)]
struct Cli {
    #[arg(long)]
    zenz: PathBuf,
    #[arg(long, default_value_t = 2)]
    threads: i32,
    #[arg(long, default_value_t = 512)]
    cells: usize,
    /// 優先度を下げない(比べるため)
    #[arg(long)]
    normal_priority: bool,
}

fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    if !cli.normal_priority {
        memory::lower_priority();
    }
    let backend = zenz::backend()?;
    let model = zenz::load_model(&backend, &cli.zenz)?;
    let mut zenz = zenz::Zenz::new(&backend, &model, cli.threads, cli.cells)?;
    let mut out = std::io::stdout().lock();
    writeln!(out, "ready")?;
    out.flush()?;
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line == ":memory" {
            let [a, b, c] = memory::now();
            writeln!(out, "{a} {b} {c}")?;
        } else {
            match zenz.greedy(&line)? {
                Some(text) => writeln!(out, "={}", text.replace(['\r', '\n'], ""))?,
                None => writeln!(out, "-")?,
            }
        }
        out.flush()?;
    }
    Ok(())
}
