//! 日本語と英語の自動の見分けを、`Session` に 1 文字ずつ打って測る(`--english-check`)。
//!
//! 読みをローマ字にして打ち(半角の英数字は、そのまま打つ)、Enter で確定した文字列を、正解と比べる。
//! 出すのは数だけで、読みや表記は出さない(自分のテストセットでも、中身が残らないように)。
//!
//! - 正解に英字がある問題(英語まじり): 正解どおりに確定した数
//! - 正解に英字がない問題(日本語だけ): 正解どおりに確定した数と、**偽の英語**(確定した文字列に英字が出た)の数

use std::sync::Arc;

use kinamoci_core::Converter;
use kinamoci_core::romaji::RomajiTable;
use kinamoci_core::session::{Key, KeyEvent, LiveOptions, Session};

use crate::keystroke::romanize;
use crate::testset::Case;

/// 読みをキーの並びにする。ひらがな・長音と、半角の英小文字・数字(そのまま打つ)。
fn typed_keys(reading: &str) -> Option<String> {
    let mut out = String::new();
    let mut kana = String::new();
    for c in reading.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if !kana.is_empty() {
                out.push_str(&romanize(&kana)?);
                kana.clear();
            }
            out.push(c);
        } else {
            kana.push(c);
        }
    }
    if !kana.is_empty() {
        out.push_str(&romanize(&kana)?);
    }
    Some(out)
}

fn has_letter(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_alphabetic())
}

#[derive(Default)]
struct Count {
    total: usize,
    matched: usize,
    /// 正解に英字がないのに、英字が出た
    false_english: usize,
}

/// 打って、確定した文字列を返す。
fn commit(
    converter: &Converter,
    table: &Arc<RomajiTable>,
    keys: &str,
    typo: bool,
    times: &mut Vec<f64>,
) -> String {
    let mut session = Session::new(Arc::clone(table));
    session.set_live(LiveOptions {
        enabled: true,
        ..LiveOptions::default()
    });
    session.set_prediction(false);
    session.set_typo_absorption(typo);
    for c in keys.chars() {
        let started = std::time::Instant::now();
        session.send_key(&KeyEvent::new(Key::Char(c)), Some(converter));
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    session
        .send_key(&KeyEvent::new(Key::Enter), Some(converter))
        .committed
        .unwrap_or_default()
}

pub fn report(converter: &Converter, cases: &[Case], failures: bool) -> String {
    let table = Arc::new(RomajiTable::builtin());
    let (mut english, mut japanese) = (Count::default(), Count::default());
    let mut skipped = 0;
    let mut times: Vec<f64> = Vec::new();
    for case in cases {
        let Some(keys) = typed_keys(&case.reading) else {
            skipped += 1;
            continue;
        };
        let wants_english = case.expected.iter().any(|e| has_letter(e));
        let text = commit(converter, &table, &keys, true, &mut times);
        let count = if wants_english {
            &mut english
        } else {
            &mut japanese
        };
        count.total += 1;
        if case.expected.contains(&text) {
            count.matched += 1;
        } else if failures {
            println!(
                "外れ: {} → {text}(正解 {})",
                case.reading,
                case.expected.join("|")
            );
        }
        if !wants_english && has_letter(&text) {
            count.false_english += 1;
        }
    }
    let pct = |n: usize, d: usize| {
        if d == 0 {
            0.0
        } else {
            n as f64 * 100.0 / d as f64
        }
    };
    times.sort_by(f64::total_cmp);
    let at = |q: f64| {
        times
            .get(((times.len() as f64 * q) as usize).min(times.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.0)
    };
    format!(
        "1 打鍵の時間(ms): {} 打鍵  p50 {:.2}  p99 {:.2}  最大 {:.2}(目安は 30 ms 以内)\n\
         打って確定した文字列(ライブ変換・打ち間違いの吸収はオン。ローマ字にできなかった {skipped} 問は除く)\n\
         日本語だけの問題   {:>5} 問  正解どおり {:>5.1}%  偽の英語 {} 問\n\
         英語まじりの問題   {:>5} 問  正解どおり {:>5.1}%\n",
        times.len(),
        at(0.5),
        at(0.99),
        times.last().copied().unwrap_or(0.0),
        japanese.total,
        pct(japanese.matched, japanese.total),
        japanese.false_english,
        english.total,
        pct(english.matched, english.total),
    )
}
