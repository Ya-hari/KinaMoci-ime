//! 1 文字ずつ打ったことにして、ライブ変換の固定(`kinamoci_core::live`)を測る。
//!
//! 出すのは数だけで、読みや表記は出さない(自分のテストセットでも、中身が残らないように)。

use std::time::Instant;

use kinamoci_core::Converter;
use kinamoci_core::live::{self, LiveClause, LiveConversion};

use crate::metrics::char_accuracy;
use crate::testset::Case;
use crate::timing::percentile;

/// 時間を測る周の数。打鍵ごとの中央値を使う(ほかの処理の影響を減らす)。
const RUNS: usize = 5;

/// 末尾のこの数の文節より前が書き換わったら、「前の方が書き換わった」と数える。
const STABLE_BEFORE: usize = 2;

/// つないだ問題の正解の組み合わせは、ここまでにする。
const MAX_EXPECTED: usize = 64;

/// 続く `size` 問をつないで、長い入力を作る(区切りは入れない)。余りは使わない。
pub fn join(cases: &[Case], size: usize) -> Vec<Case> {
    if size <= 1 {
        return cases.to_vec();
    }
    cases
        .chunks_exact(size)
        .map(|chunk| {
            let mut joined = chunk[0].clone();
            for case in &chunk[1..] {
                joined.reading.push_str(&case.reading);
                joined.expected = joined
                    .expected
                    .iter()
                    .flat_map(|head| case.expected.iter().map(move |tail| head.clone() + tail))
                    .take(MAX_EXPECTED)
                    .collect();
            }
            joined
        })
        .collect()
}

fn text(clauses: &[LiveClause]) -> String {
    clauses.iter().map(|c| c.surface.as_str()).collect()
}

/// 測った結果。
#[derive(Default)]
struct Counts {
    cases: usize,
    /// 固定が起きた問題
    fixed: usize,
    full_top1: usize,
    typed_top1: usize,
    full_chars: f64,
    typed_chars: f64,
    /// 打ち終わりが、文全体の変換と同じだった問題
    same: usize,
    keys: usize,
    rewrites: usize,
    millis: Vec<f64>,
}

fn run(converter: &Converter, cases: &[Case], fix_over: usize, keep: usize) -> Counts {
    let mut counts = Counts::default();
    for case in cases {
        let mut live = LiveConversion::new(fix_over, keep);
        let mut shown: Vec<LiveClause> = Vec::new();
        for (index, c) in case.reading.char_indices() {
            let prefix = &case.reading[..index + c.len_utf8()];
            let start = Instant::now();
            let next = live.update(converter, prefix);
            counts.millis.push(start.elapsed().as_secs_f64() * 1000.0);
            let head = &shown[..shown.len().saturating_sub(STABLE_BEFORE)];
            if !text(&next).starts_with(&text(head)) {
                counts.rewrites += 1;
            }
            counts.keys += 1;
            shown = next;
        }
        let typed = text(&shown);
        let full = text(&live::clauses(converter, &case.reading));
        let correct = |output: &str| case.expected.iter().any(|e| e == output);
        let chars = |output: &str| {
            case.expected
                .iter()
                .map(|e| char_accuracy(output, e))
                .fold(0.0, f64::max)
        };
        counts.cases += 1;
        counts.fixed += usize::from(!live.fixed().is_empty());
        counts.typed_top1 += usize::from(correct(&typed));
        counts.full_top1 += usize::from(correct(&full));
        counts.typed_chars += chars(&typed);
        counts.full_chars += chars(&full);
        counts.same += usize::from(typed == full);
    }
    counts
}

fn ratio(part: f64, whole: usize) -> String {
    format!("{:.1}%", part * 100.0 / whole.max(1) as f64)
}

/// 固定しながら打った場合を、文全体の変換と比べた表を作る。
pub fn report(converter: &Converter, cases: &[Case], fix_over: usize, keep: usize) -> String {
    // 1 周目は、言語モデルのページを読み込むための暖機(時間に入れない)
    run(converter, cases, fix_over, keep);
    let mut counts = run(converter, cases, fix_over, keep);
    let mut passes = vec![std::mem::take(&mut counts.millis)];
    passes.extend((1..RUNS).map(|_| run(converter, cases, fix_over, keep).millis));
    counts.millis = (0..passes[0].len())
        .map(|key| {
            let mut samples: Vec<f64> = passes.iter().map(|p| p[key]).collect();
            samples.sort_by(f64::total_cmp);
            samples[RUNS / 2]
        })
        .collect();
    counts.millis.sort_by(f64::total_cmp);
    let lengths: usize = cases.iter().map(|c| c.reading.chars().count()).sum();
    let long = cases
        .iter()
        .filter(|c| c.reading.chars().count() > fix_over)
        .count();
    let n = counts.cases;
    let millis = |q: f64| {
        if counts.millis.is_empty() {
            0.0
        } else {
            percentile(&counts.millis, q)
        }
    };
    format!(
        "{n} 問、読みの平均 {:.1} 文字、{fix_over} 文字を超えるもの {long} 問、固定が起きたもの {} 問\n\
         1位: 文全体 {} / 打ちながら {}\n\
         文字単位: 文全体 {} / 打ちながら {}\n\
         打ち終わりが文全体の変換と一致: {}\n\
         末尾の {STABLE_BEFORE} 文節より前が書き換わった打鍵: {}/{}({})\n\
         1 打鍵の時間(ms): p50 {:.1}、p95 {:.1}、p99 {:.1}、最大 {:.1}\n",
        lengths as f64 / n.max(1) as f64,
        counts.fixed,
        ratio(counts.full_top1 as f64, n),
        ratio(counts.typed_top1 as f64, n),
        ratio(counts.full_chars, n),
        ratio(counts.typed_chars, n),
        ratio(counts.same as f64, n),
        counts.rewrites,
        counts.keys,
        ratio(counts.rewrites as f64, counts.keys),
        millis(0.50),
        millis(0.95),
        millis(0.99),
        counts.millis.last().copied().unwrap_or(0.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(reading: &str, expected: &[&str]) -> Case {
        Case {
            file: "test.tsv".to_string(),
            line: 1,
            reading: reading.to_string(),
            expected: expected.iter().map(|s| s.to_string()).collect(),
            tags: Vec::new(),
            left_context: String::new(),
            unwanted: Vec::new(),
        }
    }

    #[test]
    fn joins_neighbouring_cases() {
        let cases = [
            case("あ", &["亜", "阿"]),
            case("い", &["胃"]),
            case("う", &["鵜"]),
        ];
        let joined = join(&cases, 2);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].reading, "あい");
        assert_eq!(joined[0].expected, ["亜胃", "阿胃"]);
        assert_eq!(join(&cases, 1).len(), 3);
    }
}
