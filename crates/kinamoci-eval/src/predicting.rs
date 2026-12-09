//! 1 文字ずつ打ったことにして、予測変換(`kinamoci_core::predict`)を測る。
//!
//! 文全体の変換が正解の問題だけを使う(正解の区切りと表記が分かるため)。予測が当たったら選んで、
//! その続きは新しい入力として打つ(アプリと同じで、確定した前の語は、次の予測に使わない)。
//! 出すのは数だけで、読みや表記は出さない。

use std::time::Instant;

use kinamoci_core::Converter;
use kinamoci_core::predict::{MIN_READING, predict};

use crate::testset::Case;
use crate::timing::percentile;

#[derive(Default)]
struct Counts {
    used: usize,
    kana: usize,
    /// 予測を選んだ回数
    accepted: usize,
    /// 打たずに済んだかな(Tab の 1 打を引いた数)
    saved: usize,
    /// 予測が 1 件以上出た打鍵と、そのうち当たりがあったもの
    shown: usize,
    hit: usize,
    millis: Vec<f64>,
}

fn run(converter: &Converter, cases: &[Case], limit: usize, chain: f64) -> Counts {
    let mut counts = Counts::default();
    for case in cases {
        let expected = converter.best(&case.reading).text();
        if !case.expected.contains(&expected) {
            continue;
        }
        counts.used += 1;
        counts.kana += case.reading.chars().count();
        // 打ち終えた所(予測で確定した所まで)の、読みと表記の長さ(バイト)
        let (mut done, mut text_done) = (0, 0);
        let mut at = 0;
        while at < case.reading.len() {
            at += case.reading[at..].chars().next().map_or(1, char::len_utf8);
            let typed = &case.reading[done..at];
            if typed.chars().count() < MIN_READING || at == case.reading.len() {
                continue;
            }
            let start = Instant::now();
            let found = predict(converter, typed, limit, chain);
            counts.millis.push(start.elapsed().as_secs_f64() * 1000.0);
            if found.is_empty() {
                continue;
            }
            counts.shown += 1;
            let right = found.iter().find(|p| {
                case.reading[done..].starts_with(&p.reading)
                    && expected[text_done..].starts_with(&p.text())
            });
            let Some(p) = right else {
                continue;
            };
            counts.hit += 1;
            let saved = (p.reading.chars().count() - typed.chars().count()).saturating_sub(1);
            if saved > 0 {
                counts.accepted += 1;
                counts.saved += saved;
                done += p.reading.len();
                text_done += p.text().len();
                at = done;
            }
        }
    }
    counts
}

/// 測った結果の表を作る。
pub fn report(converter: &Converter, cases: &[Case], limit: usize, chain: f64) -> String {
    converter.prepare_prediction();
    // 1 周目は、言語モデルのページを読み込むための暖機
    run(converter, cases, limit, chain);
    let mut counts = run(converter, cases, limit, chain);
    counts.millis.sort_by(f64::total_cmp);
    let ratio =
        |part: usize, whole: usize| format!("{:.1}%", part as f64 * 100.0 / whole.max(1) as f64);
    let millis = |q: f64| {
        if counts.millis.is_empty() {
            0.0
        } else {
            percentile(&counts.millis, q)
        }
    };
    format!(
        "{} 問(うち、文全体の変換が正解の {} 問を使う)、予測は {limit} 件まで、つなげる確率 {chain}\n\
         予測が出た打鍵のうち、当たりがあったもの: {}/{}({})\n\
         予測を選んだ回数: {}、打たずに済んだかな: {}/{}({})\n\
         予測の時間(ms): p50 {:.1}、p95 {:.1}、p99 {:.1}、最大 {:.1}\n",
        cases.len(),
        counts.used,
        counts.hit,
        counts.shown,
        ratio(counts.hit, counts.shown),
        counts.accepted,
        counts.saved,
        counts.kana,
        ratio(counts.saved, counts.kana),
        millis(0.50),
        millis(0.95),
        millis(0.99),
        counts.millis.last().copied().unwrap_or(0.0),
    )
}
