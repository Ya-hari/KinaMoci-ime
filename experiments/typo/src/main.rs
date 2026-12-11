//! 打ち間違いの吸収の 3 つのやり方を測る。**出すのは数だけ**(自分のテストセットの文字は出さない)。
//!
//! ```text
//! typo-lab work/eval-private/my.tsv --dict ... --connection ... --lm ... --method a --penalty 6000
//! ```

#[allow(dead_code)]
mod fuzzy;
mod gate;
mod graph;
#[allow(dead_code)]
#[path = "../../../crates/kinamoci-eval/src/keystroke.rs"]
mod keystroke;
mod noise;
#[allow(dead_code)]
#[path = "../../../crates/kinamoci-eval/src/testset.rs"]
mod testset;
mod timing {
    pub fn percentile(sorted: &[f64], q: f64) -> f64 {
        sorted
            .get(((sorted.len().max(1) - 1) as f64 * q).round() as usize)
            .copied()
            .unwrap_or(0.0)
    }
}
#[allow(dead_code)]
mod zenz;

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use clap::{Parser, ValueEnum};
use kinamoci_core::Converter;
use kinamoci_core::converter::Conversion;
use kinamoci_core::romaji::{Composer, RomajiTable};
use kinamoci_dict::ngram::NgramModel;
use kinamoci_dict::{Connection, Dictionary};
use llama_cpp_2::llama_backend::LlamaBackend;

use crate::gate::Gate;
use crate::graph::{Graph, Path};

/// Zenzai の推論の回数の上限(この値で区切って、結果を出す)。
const ROUNDS: [usize; 5] = [1, 2, 3, 5, 10];

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum, Debug)]
enum Method {
    /// いまの変換
    Base,
    /// A: ルール
    A,
    /// A2: A を、打った字に英字が残ったときだけ使う
    A2,
    /// B: Zenzai のやり方(下書きはいまの変換)
    B,
    /// A の探索の上で B
    Ab,
    /// C: 先に出して、zenz が後から補正(下書きはいまの変換)
    C,
    /// C(下書きは A)
    Ac,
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
    zenz: Option<PathBuf>,
    #[arg(long, default_value_t = 2)]
    threads: i32,
    #[arg(long)]
    method: Method,
    /// 直した語に足すコスト
    #[arg(long, default_value_t = 6000)]
    penalty: i16,
    /// n 問ごとに 1 問を使う
    #[arg(long, default_value_t = 1)]
    every: usize,
    /// 自分で集めた打ち間違い(docs/typo-eval.md の形)
    #[arg(long)]
    typos: Option<PathBuf>,
    /// 打鍵ごとの時間を測る問題の数
    #[arg(long, default_value_t = 0)]
    keystroke: usize,
}

struct Item {
    typed: String,
    expected: Vec<String>,
    /// 打ち間違いの種類(なければ、正しく打った)
    kind: Option<usize>,
}

/// 打ち間違いのテストセット。列は typed・reading・expected・tags・note の順。列名の行は飛ばす。
fn read_typos(path: &std::path::Path) -> Result<Vec<Item>, Box<dyn Error>> {
    let text = std::fs::read_to_string(path)?;
    Ok(text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.starts_with("typed\t"))
        .filter_map(|l| {
            let mut columns = l.split('\t');
            let (typed, _, expected) = (columns.next()?, columns.next()?, columns.next()?);
            Some(Item {
                typed: typed.trim().to_string(),
                expected: expected.split('|').map(str::to_string).collect(),
                kind: None,
            })
        })
        .collect())
}

/// 読みを、打つキーの並びにする。ひらがな以外(記号・数字)は、そのキーにする。
fn romanize(reading: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if !run.is_empty() {
            out.push_str(&keystroke::romanize(run).unwrap_or_else(|| run.clone()));
            run.clear();
        }
    };
    for c in reading.chars() {
        if ('ぁ'..='ゔ').contains(&c) || c == 'ー' {
            run.push(c);
            continue;
        }
        flush(&mut run, &mut out);
        out.push(match c {
            '、' => ',',
            '。' => '.',
            '「' => '[',
            '」' => ']',
            '〜' => '~',
            '\u{3000}' => ' ',
            '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        });
    }
    flush(&mut run, &mut out);
    out
}

struct Lab<'a> {
    converter: Converter,
    table: Arc<RomajiTable>,
    fuzzy: fuzzy::Fuzzy,
    zenz: Option<zenz::Zenz<'a>>,
    penalty: i16,
}

fn path_of(model: &NgramModel, c: &Conversion) -> Path {
    let words: Vec<(String, String)> = c
        .segments
        .iter()
        .map(|s| (s.surface.clone(), s.reading.clone()))
        .collect();
    Path {
        score: graph::score(model, &words, c.cost),
        words,
        edited: false,
    }
}

impl Lab<'_> {
    fn kana(&self, typed: &str) -> String {
        let mut composer = Composer::new(Arc::clone(&self.table));
        composer.push_str(typed);
        composer.flush();
        composer.kana()
    }

    fn base(&self, typed: &str) -> Path {
        let best = self.converter.best(&self.kana(typed));
        path_of(self.converter.model().expect("lm"), &best)
    }

    /// Base・A・A2 の 1 回の変換。
    fn run_a(&self, method: Method, typed: &str) -> Path {
        let latin = || {
            self.kana(typed)
                .chars()
                .any(|c| c.is_ascii_alphabetic() || ('ａ'..='ｚ').contains(&c))
        };
        match method {
            Method::Base => self.base(typed),
            Method::A2 if !latin() => self.base(typed),
            _ => self.a(typed).1,
        }
    }

    /// いまの変換のラティス(Zenzai の探し直しに使う)。
    fn engine_graph(&self, typed: &str) -> Graph {
        let lattice = self.converter.lattice(&self.kana(typed));
        Graph {
            len: lattice.len(),
            nodes: lattice.nodes().to_vec(),
            readings: lattice
                .nodes()
                .iter()
                .map(|n| lattice.reading(n.start, n.end))
                .collect(),
        }
    }

    /// A: 直した並びが、いまの変換より点がよければ、それにする。
    fn a(&self, typed: &str) -> (Graph, Path) {
        let base = self.base(typed);
        let t = Instant::now();
        let graph = self.fuzzy.graph(&self.converter, typed, self.penalty);
        let built = t.elapsed();
        let model = self.converter.model().expect("lm");
        let found = graph.search(&self.converter, model, b"", false);
        if std::env::var_os("TYPO_PROFILE").is_some() {
            eprintln!(
                "len {} nodes {} build {:?} search {:?}",
                typed.len(),
                graph.nodes.len(),
                built,
                t.elapsed() - built
            );
        }
        // 直していない並びは、いまの変換(本体)に任せる
        let best = match found.into_iter().find(|p| p.edited) {
            Some(p) if p.score < base.score => p,
            _ => base,
        };
        (graph, best)
    }

    /// B: 下書きを確かめて、外れたら出力の先頭を決めて探し直す。上限ごとの (結果, そこまでの時間 ms)。
    fn zenzai(
        &mut self,
        graph: &Graph,
        draft: Path,
        start: Instant,
    ) -> Result<Vec<(Path, f64)>, Box<dyn Error>> {
        let mut current = draft;
        let mut prefix: Vec<u8> = Vec::new();
        let mut out = Vec::new();
        let mut done = false;
        let mut elapsed = start.elapsed().as_secs_f64() * 1000.0;
        for round in 1..=ROUNDS[ROUNDS.len() - 1] {
            if !done {
                let zenz = self.zenz.as_mut().expect("--zenz");
                match zenz.check(&current.reading(), &current.text())? {
                    None => done = true,
                    Some((next, exact)) => {
                        if next == prefix && !exact {
                            done = true;
                        } else {
                            prefix = next;
                            let model = self.converter.model().expect("lm");
                            match graph
                                .search(&self.converter, model, &prefix, exact)
                                .into_iter()
                                .next()
                            {
                                Some(p) => current = p,
                                None => done = true,
                            }
                        }
                    }
                }
                elapsed = start.elapsed().as_secs_f64() * 1000.0;
            }
            if ROUNDS.contains(&round) {
                out.push((current.clone(), elapsed));
            }
        }
        Ok(out)
    }

    /// C: zenz の生成が、ラティスの語で組み立てられるなら、補正にする。
    fn correction(
        &mut self,
        graph: &Graph,
        draft: &Path,
    ) -> Result<Option<String>, Box<dyn Error>> {
        let zenz = self.zenz.as_mut().expect("--zenz");
        let Some(text) = zenz.greedy(&draft.reading())? else {
            return Ok(None);
        };
        if text == draft.text() {
            return Ok(None);
        }
        let model = self.converter.model().expect("lm");
        let ok = !graph
            .search(&self.converter, model, text.as_bytes(), true)
            .is_empty();
        Ok(ok.then_some(text))
    }
}

#[derive(Default)]
struct Tally {
    n: usize,
    correct: usize,
    by_kind: [(usize, usize); 4],
    ms: Vec<f64>,
}

impl Tally {
    fn add(&mut self, item: &Item, text: &str, ms: f64) {
        let ok = item.expected.iter().any(|e| e == text);
        self.n += 1;
        self.correct += usize::from(ok);
        if let Some(k) = item.kind {
            self.by_kind[k].0 += 1;
            self.by_kind[k].1 += usize::from(ok);
        }
        self.ms.push(ms);
    }

    fn print(&mut self, label: &str) {
        let pct = |a: usize, b: usize| a as f64 * 100.0 / b.max(1) as f64;
        self.ms.sort_by(f64::total_cmp);
        let mut line = format!(
            "{label}: 1位 {:.1}% ({}/{}) | 時間 p50 {:.1} p90 {:.1} p99 {:.1} ms",
            pct(self.correct, self.n),
            self.correct,
            self.n,
            timing::percentile(&self.ms, 0.5),
            timing::percentile(&self.ms, 0.9),
            timing::percentile(&self.ms, 0.99),
        );
        if self.by_kind.iter().any(|k| k.0 > 0) {
            for (name, (n, ok)) in noise::KINDS.iter().zip(self.by_kind) {
                line += &format!(" | {name} {:.0}%", pct(ok, n));
            }
        }
        println!("{line}");
    }
}

fn memory() -> (f64, f64) {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: 構造体の大きさを渡して、このプロセスの数を受け取るだけ
    let c = unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut c,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        );
        c
    };
    let mib = |v: usize| v as f64 / 1048576.0;
    (mib(c.PeakWorkingSetSize), mib(c.PeakPagefileUsage))
}

fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    let dictionaries = cli
        .dictionaries
        .iter()
        .map(|p| Dictionary::open(p))
        .collect::<Result<Vec<_>, _>>()?;
    let converter = Converter::new(dictionaries, Connection::open(&cli.connection)?)?;
    assert!(converter.attach_language_model(NgramModel::open(&cli.lm)?, 0.5));

    let mut backend = LlamaBackend::init()?;
    backend.void_logs();
    let loaded = match &cli.zenz {
        Some(path) => Some(zenz::load_model(&backend, path)?),
        None => None,
    };
    let table = Arc::new(RomajiTable::builtin());
    let mut lab = Lab {
        fuzzy: fuzzy::Fuzzy::new(&table),
        converter,
        table,
        zenz: match &loaded {
            Some(m) => Some(zenz::Zenz::new(&backend, m, cli.threads)?),
            None => None,
        },
        penalty: cli.penalty,
    };

    let text = std::fs::read_to_string(&cli.input)?;
    let cases = testset::parse(&text, "set")?;
    let mut rng = noise::Rng(0x9E37_79B9_7F4A_7C15);
    let mut clean = Vec::new();
    let mut dirty = Vec::new();
    // ローマ字にして打つと、元の読みに戻る問題だけを使う
    let usable = cases
        .iter()
        .filter(|c| lab.kana(&romanize(&c.reading)) == c.reading);
    for (i, case) in usable.step_by(cli.every).enumerate() {
        let romaji = romanize(&case.reading);
        let kind = i % noise::KINDS.len();
        dirty.push(Item {
            typed: noise::typo(&mut rng, &romaji, kind),
            expected: case.expected.clone(),
            kind: Some(kind),
        });
        clean.push(Item {
            typed: romaji,
            expected: case.expected.clone(),
            kind: None,
        });
    }
    println!("全 {} 問のうち", cases.len());
    println!(
        "{:?}、{} 問、コスト {}、スレッド {}",
        cli.method,
        clean.len(),
        cli.penalty,
        cli.threads
    );

    let own = match &cli.typos {
        Some(path) => read_typos(path)?,
        None => Vec::new(),
    };
    for (name, items) in [
        ("正しく打った", &clean),
        ("打ち間違い", &dirty),
        ("自分の打ち間違い", &own),
    ] {
        if items.is_empty() {
            continue;
        }
        match cli.method {
            Method::Base | Method::A | Method::A2 => {
                let mut tally = Tally::default();
                for item in items {
                    let start = Instant::now();
                    let path = lab.run_a(cli.method, &item.typed);
                    tally.add(item, &path.text(), start.elapsed().as_secs_f64() * 1000.0);
                }
                tally.print(name);
            }
            Method::B | Method::Ab => {
                let mut tallies: Vec<Tally> = ROUNDS.iter().map(|_| Tally::default()).collect();
                for item in items {
                    let start = Instant::now();
                    let (graph, draft) = if cli.method == Method::B {
                        (lab.engine_graph(&item.typed), lab.base(&item.typed))
                    } else {
                        lab.a(&item.typed)
                    };
                    for (tally, (path, ms)) in
                        tallies.iter_mut().zip(lab.zenzai(&graph, draft, start)?)
                    {
                        tally.add(item, &path.text(), ms);
                    }
                }
                for (rounds, tally) in ROUNDS.iter().zip(&mut tallies) {
                    tally.print(&format!("{name}・推論 {rounds} 回まで"));
                }
            }
            Method::C | Method::Ac => {
                let (mut first, mut auto, mut unchecked) =
                    (Tally::default(), Tally::default(), Tally::default());
                let (mut either, mut harmed, mut helped, mut changed) = (0, 0, 0, 0);
                let mut gate = Gate::default();
                for item in items {
                    let start = Instant::now();
                    let (graph, draft) = if cli.method == Method::C {
                        (lab.engine_graph(&item.typed), lab.base(&item.typed))
                    } else {
                        lab.a(&item.typed)
                    };
                    first.add(item, &draft.text(), start.elapsed().as_secs_f64() * 1000.0);
                    let fixed = lab
                        .correction(&graph, &draft)?
                        .filter(|f| gate.allows(&draft.text(), f));
                    let ms = start.elapsed().as_secs_f64() * 1000.0;
                    let ok = |t: &str| item.expected.iter().any(|e| e == t);
                    let shown = fixed.clone().unwrap_or_else(|| draft.text());
                    auto.add(item, &shown, ms);
                    either += usize::from(ok(&shown) || ok(&draft.text()));
                    if let Some(f) = &fixed {
                        changed += 1;
                        harmed += usize::from(ok(&draft.text()) && !ok(f));
                        helped += usize::from(!ok(&draft.text()) && ok(f));
                        gate.record(&draft.text(), f, ok(f));
                    }
                    // 確かめ(辞書で組み立てられるか)をしない場合
                    let raw = lab
                        .zenz
                        .as_mut()
                        .expect("--zenz")
                        .greedy(&draft.reading())?;
                    unchecked.add(item, &raw.unwrap_or_else(|| draft.text()), 0.0);
                }
                first.print(&format!("{name}・先に出す"));
                auto.print(&format!("{name}・補正後"));
                unchecked.print(&format!("{name}・確かめなしの補正後"));
                println!(
                    "{name}: 補正した {changed}、直った {helped}、壊した {harmed}、どちらかが正しい {either}/{}",
                    items.len()
                );
            }
        }
    }

    if cli.keystroke > 0 && matches!(cli.method, Method::Base | Method::A | Method::A2) {
        let mut ms = Vec::new();
        for item in dirty.iter().take(cli.keystroke) {
            for end in 1..=item.typed.len() {
                // 製品は前の部分を固定するので、末尾の 30 打だけを変換し直す
                let typed = &item.typed[end.saturating_sub(30)..end];
                let start = Instant::now();
                lab.run_a(cli.method, typed);
                ms.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        ms.sort_by(f64::total_cmp);
        println!(
            "打鍵ごと(末尾の 30 打を変換し直す): p50 {:.1} p90 {:.1} p99 {:.1} ms、30 ms 超え {:.1}%({} 打鍵)",
            timing::percentile(&ms, 0.5),
            timing::percentile(&ms, 0.9),
            timing::percentile(&ms, 0.99),
            ms.iter().filter(|&&m| m > 30.0).count() as f64 * 100.0 / ms.len().max(1) as f64,
            ms.len()
        );
    }
    let (working, commit) = memory();
    println!("メモリの最大: ワーキングセット {working:.0} MiB、確保した分 {commit:.0} MiB");
    Ok(())
}
