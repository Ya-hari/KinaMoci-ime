//! zenz を「サーバーに入れる」形と「別の実行ファイル」の形で比べる。**出すのは数だけ**(テストセットの文字は出さない)。
//! サーバーの代わりに、このプロセスが、辞書と言語モデルを製品と同じ手順で読む。

#[allow(dead_code)]
#[path = "../../../../crates/kinamoci-eval/src/coverage.rs"]
mod coverage;
#[allow(dead_code)]
#[path = "../../../../crates/kinamoci-eval/src/testset.rs"]
mod testset;

use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clap::{Parser, ValueEnum};
use kinamoci_core::Converter;
use kinamoci_core::penalty::Penalties;
use kinamoci_core::rerank::DEFAULT_WEIGHT;
use kinamoci_dict::ngram::NgramModel;
use kinamoci_dict::{Connection, Dictionary};
use zenz_form::{memory, zenz};

type Res<T> = Result<T, Box<dyn Error>>;

#[derive(Clone, Copy, PartialEq, ValueEnum, Debug)]
enum Form {
    None,
    /// サーバーに入れる
    Inproc,
    /// 別の実行ファイル
    Child,
}

#[derive(Parser)]
struct Cli {
    input: PathBuf,
    #[arg(long = "dict", required = true)]
    dictionaries: Vec<PathBuf>,
    #[arg(long)]
    connection: PathBuf,
    #[arg(long)]
    lm: PathBuf,
    #[arg(long)]
    form: Form,
    #[arg(long)]
    zenz: Option<PathBuf>,
    #[arg(long, default_value_t = 2)]
    threads: i32,
    #[arg(long, default_value_t = 512)]
    cells: usize,
    #[arg(long, default_value_t = 1)]
    every: usize,
    #[arg(long, default_value_t = 1)]
    runs: usize,
    #[arg(long)]
    normal_priority: bool,
    /// 補正の正しさも測る(辞書の索引を作るので、メモリの値は使わない)
    #[arg(long)]
    quality: bool,
    /// zenz を動かし続けている間の、今の変換の時間を測る(秒)
    #[arg(long, default_value_t = 0)]
    busy: u64,
    /// 生成の途中で、別の実行ファイルを止めて、影響と立て直しを測る
    #[arg(long)]
    kill: bool,
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn show(label: &str, mut v: Vec<f64>) {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v.get(((v.len().max(1) - 1) as f64 * q).round() as usize);
    let at = |q| at(q).copied().unwrap_or(0.0);
    println!(
        "{label}: n {} p50 {:.1} p90 {:.1} p99 {:.1} 最大 {:.1} ms",
        v.len(),
        at(0.5),
        at(0.9),
        at(0.99),
        at(1.0)
    );
}

fn show_memory(label: &str, [now, peak, own]: [f64; 3]) {
    println!("メモリ {label}: 常駐 {now:.0} 最大 {peak:.0} 自分だけの分 {own:.0} MiB");
}

struct Host {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Host {
    fn start(cli: &Cli) -> Res<Host> {
        let mut path = std::env::current_exe()?;
        path.set_file_name(format!("kinamoci-zenz{}", std::env::consts::EXE_SUFFIX));
        let mut command = Command::new(path);
        command
            .arg("--zenz")
            .arg(cli.zenz.as_ref().ok_or("--zenz が要ります")?)
            .args(["--threads", &cli.threads.to_string()])
            .args(["--cells", &cli.cells.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if cli.normal_priority {
            command.arg("--normal-priority");
        }
        let mut child = command.spawn()?;
        let input = child.stdin.take().ok_or("stdin")?;
        let output = BufReader::new(child.stdout.take().ok_or("stdout")?);
        let mut host = Host {
            child,
            input,
            output,
        };
        if host.read()? != "ready" {
            return Err("準備の合図が違います".into());
        }
        Ok(host)
    }

    fn read(&mut self) -> Res<String> {
        let mut line = String::new();
        if self.output.read_line(&mut line)? == 0 {
            return Err("相手が閉じました".into());
        }
        Ok(line.trim_end_matches(['\r', '\n']).to_string())
    }

    fn ask(&mut self, line: &str) -> Res<String> {
        writeln!(self.input, "{line}")?;
        self.read()
    }

    fn memory(&mut self) -> Res<[f64; 3]> {
        let line = self.ask(":memory")?;
        let v: Vec<f64> = line.split(' ').filter_map(|v| v.parse().ok()).collect();
        v.try_into().map_err(|_| "メモリの答えが読めません".into())
    }
}

enum Zenz<'m> {
    None,
    In(zenz::Zenz<'m>),
    Out(Host),
}

impl Zenz<'_> {
    fn ask(&mut self, reading: &str) -> Res<Option<String>> {
        match self {
            Zenz::None => Ok(None),
            Zenz::In(z) => z.greedy(reading),
            Zenz::Out(h) => Ok(h.ask(reading)?.strip_prefix('=').map(str::to_string)),
        }
    }
}

fn dictionaries(cli: &Cli) -> Res<Vec<Dictionary>> {
    let open = |p: &PathBuf| Ok(Dictionary::open_without_surface_check(p)?);
    cli.dictionaries.iter().map(open).collect()
}

fn main() -> Res<()> {
    let cli = Cli::parse();
    println!(
        "== {:?} スレッド {} 文脈 {} 優先度を下げる {}",
        cli.form, cli.threads, cli.cells, !cli.normal_priority
    );
    let start = Instant::now();
    let mut converter = Converter::new(dictionaries(&cli)?, Connection::open(&cli.connection)?)?;
    converter.set_penalties(Penalties::default());
    converter.use_candidate_data();
    converter.attach_language_model(NgramModel::open(&cli.lm)?, DEFAULT_WEIGHT);
    println!("エンジンの読み込み: {:.0} ms", ms(start));
    let all = testset::load(&cli.input)?;
    let cases: Vec<_> = all.iter().step_by(cli.every.max(1)).collect();
    for case in &cases {
        std::hint::black_box(converter.best(&case.reading));
    }
    show_memory("zenz の前", memory::now());

    // サーバーに入れる形でだけ、このプロセスに読む
    let start = Instant::now();
    let loaded = match (cli.form, &cli.zenz) {
        (Form::Inproc, Some(path)) => {
            let backend = zenz::backend()?;
            let model = zenz::load_model(&backend, path)?;
            Some((backend, model))
        }
        (Form::Inproc, None) => return Err("--zenz が要ります".into()),
        _ => None,
    };
    let mut z = match (&loaded, cli.form) {
        (Some((backend, model)), _) => {
            Zenz::In(zenz::Zenz::new(backend, model, cli.threads, cli.cells)?)
        }
        (None, Form::Child) => Zenz::Out(Host::start(&cli)?),
        _ => Zenz::None,
    };
    let ready = ms(start);
    z.ask("きょうはいいてんきですね")?;
    println!(
        "使えるまで: {ready:.0} ms、最初の答えまで {:.0} ms",
        ms(start)
    );

    let own = if cli.quality {
        dictionaries(&cli)?
    } else {
        Vec::new()
    };
    let index = coverage::Index::new(&own);
    let (mut base_ms, mut zenz_ms) = (Vec::new(), Vec::new());
    let (mut before, mut after, mut fixed, mut broken, mut changed) = (0, 0, 0, 0, 0);
    for run in 0..cli.runs {
        for case in &cases {
            let start = Instant::now();
            let base = converter.best(&case.reading).text();
            base_ms.push(ms(start));
            let start = Instant::now();
            let text = z.ask(&case.reading)?;
            zenz_ms.push(ms(start));
            if run > 0 || !cli.quality {
                continue;
            }
            // 辞書の語と、読みそのままのひらがなで組み立てられるものだけを、補正にする
            let text = text.filter(|t| {
                !t.is_empty()
                    && coverage::analyze(&index, &case.reading, t).kind != coverage::Kind::Hole
            });
            let good = |t: &str| case.expected.iter().any(|e| e == t);
            let (b, a) = (good(&base), good(text.as_deref().unwrap_or(&base)));
            before += usize::from(b);
            after += usize::from(a);
            changed += usize::from(text.is_some_and(|t| t != base));
            fixed += usize::from(!b && a);
            broken += usize::from(b && !a);
        }
    }
    show("今の変換", base_ms);
    if cli.form != Form::None {
        show("zenz の答えまで", zenz_ms);
    }
    if cli.quality {
        let pct = |v: usize| v as f64 * 100.0 / cases.len().max(1) as f64;
        println!(
            "1位: 前 {:.1}% ({before}) 後 {:.1}% ({after}) / {} 問。変えた {changed} 直した {fixed} 壊した {broken}",
            pct(before),
            pct(after),
            cases.len()
        );
    }
    show_memory("このプロセス", memory::now());
    if let Zenz::Out(host) = &mut z {
        show_memory("別の実行ファイル", host.memory()?);
    }

    if cli.busy > 0 {
        let stop = AtomicBool::new(false);
        let mut times = Vec::new();
        let answers = std::thread::scope(|s| -> usize {
            let (z, stop, cases) = (&mut z, &stop, &cases);
            // llama.cpp の文脈は Send でないので、測るほうを別のスレッドにする
            let times = &mut times;
            let converter = &converter;
            s.spawn(move || {
                let end = Instant::now() + Duration::from_secs(cli.busy);
                for case in cases.iter().cycle() {
                    if Instant::now() > end {
                        break;
                    }
                    let start = Instant::now();
                    std::hint::black_box(converter.best(&case.reading));
                    times.push(ms(start));
                    std::thread::sleep(Duration::from_millis(5));
                }
                stop.store(true, Ordering::Relaxed);
            });
            let mut answers = 0;
            for case in cases.iter().cycle() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                if z.ask(&case.reading).is_ok_and(|a| a.is_some()) {
                    answers += 1;
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            answers
        });
        show(
            &format!("zenz が動き続ける間の今の変換(答え {answers} 回)"),
            times,
        );
    }

    if cli.kill {
        let Zenz::Out(host) = &mut z else {
            return Err("--kill は child だけ".into());
        };
        // 長い読みを頼んで、答えの前に止める
        writeln!(host.input, "{}", "きょうはいいてんきですね".repeat(10))?;
        std::thread::sleep(Duration::from_millis(30));
        let start = Instant::now();
        host.child.kill()?;
        let noticed = host.read().is_err();
        println!("止めたことに気づく: {noticed}、{:.1} ms", ms(start));
        let start = Instant::now();
        std::hint::black_box(converter.best(&cases[0].reading));
        println!("止まったあとの今の変換: {:.1} ms", ms(start));
        host.child.wait()?;
        let start = Instant::now();
        let mut again = Host::start(&cli)?;
        again.ask("きょうはいいてんきですね")?;
        println!("立て直して最初の答えまで: {:.0} ms", ms(start));
        z = Zenz::Out(again);
    }
    // 設定をオフにしたとき
    drop(z);
    drop(loaded);
    show_memory("zenz を外したあと(このプロセス)", memory::now());
    Ok(())
}
