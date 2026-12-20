//! 日本語と英語の自動の見分けを、`Session` に 1 文字ずつ打って測る(`--english-check`)。
//!
//! 読みをローマ字(ヘボン式。`--english-kunrei` なら訓令式)にして打ち(半角の英数字は、そのまま打つ)、Enter で確定した文字列を、正解と比べる。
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

/// ヘボン式で打つかな(英語まじりの文は、`shi` `chi` `tsu` `fu` `ji` と打つ人が多い。`pushした` を `pushshita`)。
const HEPBURN: [(&str, &str); 14] = [
    ("しゃ", "sha"),
    ("しゅ", "shu"),
    ("しょ", "sho"),
    ("ちゃ", "cha"),
    ("ちゅ", "chu"),
    ("ちょ", "cho"),
    ("じゃ", "ja"),
    ("じゅ", "ju"),
    ("じょ", "jo"),
    ("し", "shi"),
    ("ち", "chi"),
    ("つ", "tsu"),
    ("ふ", "fu"),
    ("じ", "ji"),
];

/// ひらがなを、ヘボン式でキーの並びにする(ほかのかなは [`romanize`] と同じ)。
fn romanize_hepburn(kana: &str) -> Option<String> {
    let chars: Vec<char> = kana.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut double = false;
    while i < chars.len() {
        if chars[i] == 'っ' && i + 1 < chars.len() {
            double = true;
            i += 1;
            continue;
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        let one = chars[i].to_string();
        let (keys, used) = if let Some((_, k)) = HEPBURN.iter().find(|(h, _)| *h == two) {
            ((*k).to_string(), 2)
        } else if let Some((_, k)) = HEPBURN.iter().find(|(h, _)| *h == one) {
            ((*k).to_string(), 1)
        } else if two.chars().count() == 2 && romanize(&two).is_some_and(|r| r.len() == 3) {
            // きゃ などの拗音
            (romanize(&two)?, 2)
        } else {
            (romanize(&one)?, 1)
        };
        if double {
            out.extend(keys.chars().next());
            double = false;
        }
        out.push_str(&keys);
        i += used;
    }
    if double {
        out.push_str("xtu");
    }
    Some(out)
}

/// 読みをキーの並びにする。ひらがな・長音(ヘボン式で打つ)と、半角の英小文字・数字(そのまま打つ)。
/// `kunrei` なら、かなを訓令式(`tya` `sya` `si`)で打つ。
fn typed_keys(reading: &str, kunrei: bool) -> Option<String> {
    let kana_keys = if kunrei { romanize } else { romanize_hepburn };
    let mut out = String::new();
    let mut kana = String::new();
    for c in reading.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if !kana.is_empty() {
                out.push_str(&kana_keys(&kana)?);
                kana.clear();
            }
            out.push(c);
        } else {
            kana.push(c);
        }
    }
    if !kana.is_empty() {
        out.push_str(&kana_keys(&kana)?);
    }
    Some(out)
}

/// 英字のまとまり(続いた ASCII の英字)。
fn letter_runs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut run = String::new();
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            run.push(c.to_ascii_lowercase());
        } else if !run.is_empty() {
            out.push(std::mem::take(&mut run));
        }
    }
    if !run.is_empty() {
        out.push(run);
    }
    out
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
    /// 英字のまとまりが、どの正解とも違う(英単語が、かなと英字に分かれた・前後のかなを取り込んだ)
    broken_words: usize,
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

pub fn report(converter: &Converter, cases: &[Case], kunrei: bool, failures: bool) -> String {
    let table = Arc::new(RomajiTable::builtin());
    let (mut english, mut japanese) = (Count::default(), Count::default());
    let mut skipped = 0;
    let mut times: Vec<f64> = Vec::new();
    for case in cases {
        let Some(keys) = typed_keys(&case.reading, kunrei) else {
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
        if wants_english
            && !case
                .expected
                .iter()
                .any(|e| letter_runs(e) == letter_runs(&text))
        {
            count.broken_words += 1;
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
         英語まじりの問題   {:>5} 問  正解どおり {:>5.1}%  英単語が崩れた {} 問\n",
        times.len(),
        at(0.5),
        at(0.99),
        times.last().copied().unwrap_or(0.0),
        japanese.total,
        pct(japanese.matched, japanese.total),
        japanese.false_english,
        english.total,
        pct(english.matched, english.total),
        english.broken_words,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kana_is_typed_in_hepburn_and_letters_as_they_are() {
        assert_eq!(typed_keys("pushした", false).as_deref(), Some("pushshita"));
        assert_eq!(
            typed_keys("きっちゃてん", false).as_deref(),
            Some("kicchatenn")
        );
        assert_eq!(
            typed_keys("きょうはgithub", false).as_deref(),
            Some("kyouhagithub")
        );
        assert_eq!(typed_keys("ふつう", false).as_deref(), Some("futsuu"));
        assert_eq!(
            typed_keys("ごちゃごちゃ", true).as_deref(),
            Some("gotyagotya")
        );
    }
}
