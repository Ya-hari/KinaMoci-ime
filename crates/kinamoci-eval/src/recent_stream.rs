//! `--recent`: 直前に確定した語を出やすくする仕組み(`kinamoci_core::recent`)の効果と害を、続けて打った文で測る。
//!
//! テストセットを、ファイルの順(または混ぜた順)に、1 本の文章として打ったことにする。
//!
//! 1. それまでに覚えた語を使って並べ替え、1 位が正解かを数える
//! 2. 上位の候補のうち、正解と同じ表記の候補を確定したことにして、その語を覚える(なければ、何も覚えない)
//!
//! 混ぜ方(λ)ごとに 1 本ずつ流し、λ = 0(覚えない)と比べて、良くなった問題と悪くなった問題を数える。
//! 出すのは数字だけ(問題の読みや表記は出さない)。

use kinamoci_core::Converter;
use kinamoci_core::recent::{self, Options, RecentWords};
use kinamoci_core::rerank::Rerank;

use crate::testset::Case;

pub struct Settings {
    pub lambdas: Vec<f64>,
    pub window: usize,
    pub content_only: bool,
    pub nbest: usize,
    /// `Some` なら、この種で並びを混ぜる(続けて打った効果がないはずの並び。害だけを見る)
    pub shuffle: Option<u64>,
}

pub fn run(converter: &Converter, rerank: &Rerank, cases: &[Case], settings: &Settings) -> String {
    let mut order: Vec<usize> = (0..cases.len()).collect();
    if let Some(seed) = settings.shuffle {
        let mut rng = seed.max(1);
        for i in (1..order.len()).rev() {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            order.swap(i, (rng % (i as u64 + 1)) as usize);
        }
    }
    let mut lambdas = vec![0.0];
    lambdas.extend(settings.lambdas.iter().copied().filter(|l| *l > 0.0));
    // λ ごとに、別のスレッドで流す(1 本の中は、順に)
    let results: Vec<Vec<bool>> = std::thread::scope(|scope| {
        let handles: Vec<_> = lambdas
            .iter()
            .map(|&lambda| {
                let order = &order;
                scope.spawn(move || {
                    stream(
                        converter,
                        rerank,
                        cases,
                        order,
                        Options {
                            lambda,
                            window: settings.window,
                            content_only: settings.content_only,
                        },
                        settings.nbest,
                    )
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("評価のスレッドが止まりました"))
            .collect()
    });

    let total = cases.len().max(1);
    let base = &results[0];
    let base_hits = base.iter().filter(|c| **c).count();
    let mut out = format!(
        "直前の語: {} 問、{}、覚える語 {} 語{}\n",
        cases.len(),
        if settings.shuffle.is_some() {
            "混ぜた順"
        } else {
            "ファイルの順"
        },
        settings.window,
        if settings.content_only {
            "(漢字・カタカナ・英字を含む語だけ)"
        } else {
            ""
        },
    );
    out.push_str(&format!(
        "  λ = 0      1位 {:>6} ({:.2}%)\n",
        base_hits,
        base_hits as f64 * 100.0 / total as f64
    ));
    for (lambda, result) in lambdas.iter().zip(&results).skip(1) {
        let hits = result.iter().filter(|c| **c).count();
        let better = result.iter().zip(base).filter(|(n, b)| **n && !**b).count();
        let worse = result.iter().zip(base).filter(|(n, b)| !**n && **b).count();
        out.push_str(&format!(
            "  λ = {:<6} 1位 {:>6} ({:.2}%)  差 {:+}  良くなった {} / 悪くなった {}\n",
            lambda,
            hits,
            hits as f64 * 100.0 / total as f64,
            hits as i64 - base_hits as i64,
            better,
            worse
        ));
    }
    out
}

/// 1 本の文章として流し、問題ごとに、1 位が正解だったかを返す(並びは `cases` の順)。
fn stream(
    converter: &Converter,
    rerank: &Rerank,
    cases: &[Case],
    order: &[usize],
    options: Options,
    nbest: usize,
) -> Vec<bool> {
    let mut recent = RecentWords::new(options);
    let mut correct = vec![false; cases.len()];
    for &index in order {
        let case = &cases[index];
        let candidates = recent::with_recent(&mut recent, || {
            converter.nbest_reranked(&case.reading, nbest, rerank)
        });
        correct[index] = candidates
            .first()
            .is_some_and(|c| case.expected.contains(&c.conversion.text()));
        // 正解の候補を確定したことにする(並べ替えた候補にあれば、その語の分け方で)
        if let Some(hit) = candidates
            .iter()
            .find(|c| case.expected.contains(&c.conversion.text()))
        {
            recent.push(
                hit.conversion
                    .segments
                    .iter()
                    .map(|s| (s.surface.as_str(), s.reading.as_str())),
            );
        }
    }
    correct
}
