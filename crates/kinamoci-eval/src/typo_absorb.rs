//! `--typos` に `--typo-absorb` を足したとき: 打ち間違いの吸収を入れた、いまの入力での正解率と、直せなかった打ち間違いの
//! 種類(キーの上での違い)を数える。
//!
//! 1 問ずつ、`Session` に、打ったローマ字を 1 文字ずつ送る(ライブ変換・打ち間違いの吸収はオン、予測はオフ)。
//! - **Enter**: ライブ変換で見せているまま確定した文字列
//! - **Space → Enter**: 変換して、1 位のまま確定した文字列
//!
//! 種類は、打ったローマ字と、意図した読みのローマ字(読みの書き方は、打ったものに一番近いつづりを選ぶ)の違いで決める。
//! 出すのは数だけで、打った文字や表記は出さない。

use std::collections::BTreeMap;
use std::sync::Arc;

use kinamoci_core::Converter;
use kinamoci_core::romaji::RomajiTable;
use kinamoci_core::session::{Key, KeyEvent, LiveOptions, Session};

use crate::typos::TypoCase;

/// キーの上での、1 か所の違い。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Op {
    /// 隣のキーを押した
    Adjacent,
    /// 隣でない、別のキーを押した
    OtherKey,
    /// 同じキーを 2 回押した(前か後ろと同じ文字が、余計に入った)
    Doubled,
    /// 隣のキーも一緒に押した(前か後ろの隣のキーが、余計に入った)
    ExtraAdjacent,
    /// そのほかの文字が、余計に入った
    ExtraOther,
    /// 重ねる文字(っ の `tt` など)が 1 つ抜けた
    MissingDouble,
    /// 1 文字抜けた
    Missing,
    /// 隣り合う 2 文字が入れ替わった
    Swapped,
}

impl Op {
    fn name(self) -> &'static str {
        match self {
            Op::Adjacent => "隣のキー",
            Op::OtherKey => "別のキー(隣でない)",
            Op::Doubled => "重なり(同じキーを 2 回)",
            Op::ExtraAdjacent => "余計(隣のキーも押した)",
            Op::ExtraOther => "余計(そのほか)",
            Op::MissingDouble => "抜け(重ねる文字)",
            Op::Missing => "抜け",
            Op::Swapped => "入れ替わり",
        }
    }
}

/// 1 問の打ち間違いの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CaseKind {
    One(Op),
    /// 2 か所以上
    Several,
    /// ローマ字は、意図した読みのつづりの 1 つと同じ(打ち間違いではなく、変換の側)
    NoTypo,
    /// 読みがない、またはかな以外の文字があって、分けられない
    Unknown,
}

impl CaseKind {
    fn name(self) -> String {
        match self {
            CaseKind::One(op) => op.name().to_string(),
            CaseKind::Several => "2 か所以上".to_string(),
            CaseKind::NoTypo => "ローマ字は正しい".to_string(),
            CaseKind::Unknown => "分けられない".to_string(),
        }
    }
}

/// かな(1〜3 文字)ごとの、ローマ字のつづり。
struct Spellings {
    by_kana: BTreeMap<String, Vec<String>>,
    longest: usize,
}

impl Spellings {
    fn new(table: &RomajiTable) -> Spellings {
        let mut by_kana: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (input, rule) in table.rules() {
            if rule.rest.is_empty() && !rule.output.is_empty() {
                by_kana
                    .entry(rule.output.clone())
                    .or_default()
                    .push(input.to_string());
            }
        }
        // ん は、子音の前なら n 1 つでも打てる。っ は、次の子音を重ねて打てる
        by_kana.entry("ん".into()).or_default().push("n".into());
        let doubled = by_kana.entry("っ".into()).or_default();
        for c in "bcdfghjkmpqrstvwxyz".chars() {
            doubled.push(c.to_string());
        }
        let longest = by_kana.keys().map(|k| k.chars().count()).max().unwrap_or(1);
        Spellings { by_kana, longest }
    }

    /// 読み `reading` を、打った `typed` に一番近く書いたローマ字。かなでない文字があれば `None`。
    fn closest(&self, reading: &str, typed: &[u8]) -> Option<Vec<u8>> {
        let kana: Vec<char> = reading.chars().collect();
        let (n, t) = (kana.len(), typed.len());
        const INF: usize = usize::MAX / 2;
        // best[i][j]: 読みの i 文字目までを、打った j 文字目までで書いたときの、違いの数(× 16 に、つづりの長さを足す)
        let mut best = vec![vec![INF; t + 1]; n + 1];
        let mut back: Vec<Vec<Option<(usize, usize, usize)>>> = vec![vec![None; t + 1]; n + 1];
        let mut pieces: Vec<Vec<(usize, &[u8])>> = vec![Vec::new(); n];
        for (i, list) in pieces.iter_mut().enumerate() {
            for len in 1..=self.longest.min(n - i) {
                let key: String = kana[i..i + len].iter().collect();
                if let Some(spellings) = self.by_kana.get(&key) {
                    for s in spellings {
                        list.push((len, s.as_bytes()));
                    }
                }
            }
        }
        best[0][0] = 0;
        for i in 0..n {
            for j in 0..=t {
                if best[i][j] == INF {
                    continue;
                }
                for (p, (len, s)) in pieces[i].iter().enumerate() {
                    for end in j..=(j + s.len() + 2).min(t) {
                        // 違いが同じなら、短いつづり(`u` と `wu` なら `u`)を選ぶ
                        let cost = best[i][j] + levenshtein(s, &typed[j..end]) * 16 + s.len();
                        if cost < best[i + len][end] {
                            best[i + len][end] = cost;
                            back[i + len][end] = Some((i, j, p));
                        }
                    }
                }
            }
        }
        if best[n][t] == INF {
            return None;
        }
        let mut parts = Vec::new();
        let (mut i, mut j) = (n, t);
        while i > 0 {
            let (pi, pj, p) = back[i][j]?;
            let (len, spelling) = pieces[pi][p];
            parts.push((len == 1 && kana[pi] == 'っ', spelling.to_vec()));
            i = pi;
            j = pj;
        }
        parts.reverse();
        // 重ねて打つ っ は、次のかなの最初の子音にそろえる(どの子音でも違いの数は同じなので、選び直す)
        for k in 0..parts.len() {
            if parts[k].0
                && parts[k].1.len() == 1
                && let Some(first) = parts.get(k + 1).and_then(|(_, s)| s.first().copied())
            {
                parts[k].1 = vec![first];
            }
        }
        Some(parts.into_iter().flat_map(|(_, s)| s).collect())
    }
}

fn levenshtein(a: &[u8], b: &[u8]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, &x) in a.iter().enumerate() {
        let mut row = vec![i + 1; b.len() + 1];
        for (j, &y) in b.iter().enumerate() {
            row[j + 1] = (prev[j] + usize::from(x != y))
                .min(prev[j + 1] + 1)
                .min(row[j] + 1);
        }
        prev = row;
    }
    prev[b.len()]
}

/// 意図したローマ字 `want` から、打った `typed` への違い(入れ替えも 1 か所と数える)。
pub fn ops(want: &[u8], typed: &[u8]) -> Vec<Op> {
    let (n, m) = (want.len(), typed.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    d[0] = (0..=m).collect();
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[i - 1][j - 1] + usize::from(want[i - 1] != typed[j - 1]);
            let mut v = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
            if i > 1
                && j > 1
                && want[i - 1] == typed[j - 2]
                && want[i - 2] == typed[j - 1]
                && want[i - 1] != want[i - 2]
            {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && want[i - 1] == typed[j - 1] && d[i][j] == d[i - 1][j - 1] {
            i -= 1;
            j -= 1;
        } else if i > 1
            && j > 1
            && want[i - 1] == typed[j - 2]
            && want[i - 2] == typed[j - 1]
            && d[i][j] == d[i - 2][j - 2] + 1
        {
            out.push(Op::Swapped);
            i -= 2;
            j -= 2;
        } else if i > 0 && j > 0 && d[i][j] == d[i - 1][j - 1] + 1 {
            let (a, b) = (want[i - 1], typed[j - 1]);
            out.push(if crate::typo_noise::adjacent(a, b) {
                Op::Adjacent
            } else {
                Op::OtherKey
            });
            i -= 1;
            j -= 1;
        } else if j > 0 && d[i][j] == d[i][j - 1] + 1 {
            // 打った文字が余計
            let c = typed[j - 1];
            let prev = j.checked_sub(2).map(|k| typed[k]);
            let next = typed.get(j).copied();
            out.push(if prev == Some(c) || next == Some(c) {
                Op::Doubled
            } else if [prev, next]
                .into_iter()
                .flatten()
                .any(|x| crate::typo_noise::adjacent(c, x))
            {
                Op::ExtraAdjacent
            } else {
                Op::ExtraOther
            });
            j -= 1;
        } else {
            // 意図した文字が抜けた
            let c = want[i - 1];
            let doubled = (i >= 2 && want[i - 2] == c) || want.get(i) == Some(&c);
            out.push(if doubled {
                Op::MissingDouble
            } else {
                Op::Missing
            });
            i -= 1;
        }
    }
    out.reverse();
    out
}

fn kind_of(spellings: &Spellings, case: &TypoCase) -> CaseKind {
    let Some(reading) = &case.reading else {
        return CaseKind::Unknown;
    };
    let typed = case.typed.as_bytes();
    if !case.typed.is_ascii() {
        return CaseKind::Unknown;
    }
    let Some(want) = spellings.closest(reading, &typed.to_ascii_lowercase()) else {
        return CaseKind::Unknown;
    };
    match ops(&want, &typed.to_ascii_lowercase()).as_slice() {
        [] => CaseKind::NoTypo,
        [op] => CaseKind::One(*op),
        _ => CaseKind::Several,
    }
}

/// 打って確定した文字列(`space` なら Space で変換してから)。
fn commit(
    converter: &Converter,
    table: &Arc<RomajiTable>,
    keys: &str,
    typo: bool,
    space: bool,
) -> String {
    let mut session = Session::new(Arc::clone(table));
    session.set_live(LiveOptions {
        enabled: true,
        ..LiveOptions::default()
    });
    session.set_prediction(false);
    session.set_typo_absorption(typo);
    for c in keys.chars() {
        session.send_key(&KeyEvent::new(Key::Char(c)), Some(converter));
    }
    if space {
        session.send_key(&KeyEvent::new(Key::Space), Some(converter));
    }
    session
        .send_key(&KeyEvent::new(Key::Enter), Some(converter))
        .committed
        .unwrap_or_default()
}

/// `intended_top1[i]`: 正しい読みで変換したとき、1 位が正解か(読みがなければ `None`)。
pub fn report(converter: &Converter, cases: &[TypoCase], intended_top1: &[Option<bool>]) -> String {
    let table = Arc::new(RomajiTable::builtin());
    let spellings = Spellings::new(&table);
    let total = cases.len().max(1) as f64;
    let mut hits = [0usize; 4];
    // 種類ごとの (問題数, 吸収ありで正しい, 正しい読みなら 1 位)
    let mut kinds: BTreeMap<CaseKind, (usize, usize, usize)> = BTreeMap::new();
    let mut ops_left: BTreeMap<Op, usize> = BTreeMap::new();
    let (mut typo_caused, mut conversion_side) = (0, 0);
    for (case, intended) in cases.iter().zip(intended_top1) {
        let ok = |text: String| case.expected.contains(&text);
        let results = [
            ok(commit(converter, &table, &case.typed, false, false)),
            ok(commit(converter, &table, &case.typed, true, false)),
            ok(commit(converter, &table, &case.typed, false, true)),
            ok(commit(converter, &table, &case.typed, true, true)),
        ];
        for (h, r) in hits.iter_mut().zip(results) {
            *h += usize::from(r);
        }
        let absorbed = results[3];
        let kind = kind_of(&spellings, case);
        let entry = kinds.entry(kind).or_default();
        entry.0 += 1;
        entry.1 += usize::from(absorbed);
        entry.2 += usize::from(*intended == Some(true));
        if !absorbed {
            match intended {
                Some(true) => {
                    typo_caused += 1;
                    if let Some(reading) = &case.reading
                        && case.typed.is_ascii()
                    {
                        let typed = case.typed.to_ascii_lowercase();
                        if let Some(want) = spellings.closest(reading, typed.as_bytes()) {
                            for op in ops(&want, typed.as_bytes()) {
                                *ops_left.entry(op).or_default() += 1;
                            }
                        }
                    }
                }
                _ => conversion_side += 1,
            }
        }
    }
    let pct = |n: usize| format!("{:.1}%", n as f64 * 100.0 / total);
    let mut out = format!(
        "\n打ち間違いの吸収(Session に 1 文字ずつ打つ。ライブ変換オン、予測オフ)\n\
         {:<28} {:>8} {:>8}\n\
         {:<28} {:>8} {:>8}\n\
         {:<28} {:>8} {:>8}\n",
        "",
        "吸収なし",
        "吸収あり",
        "Enter(ライブ変換のまま)",
        pct(hits[0]),
        pct(hits[1]),
        "Space → Enter",
        pct(hits[2]),
        pct(hits[3]),
    );
    out.push_str(&format!(
        "\nSpace → Enter で、吸収ありでも正しくない: {} 問\n\
         \x20 打ち間違いのせい(正しい読みなら 1 位): {typo_caused} 問\n\
         \x20 変換の側(正しい読みでも 1 位でない、または読みがない): {conversion_side} 問\n",
        typo_caused + conversion_side
    ));
    out.push_str(&format!(
        "\n1 問ごとの種類(キーの上での違い)\n{:<28} {:>5} {:>12} {:>14}\n",
        "", "問題数", "吸収あり 正", "正しい読み 1位"
    ));
    for (kind, (count, absorbed, intended)) in &kinds {
        out.push_str(&format!(
            "{:<28} {:>5} {:>12} {:>14}\n",
            kind.name(),
            count,
            absorbed,
            intended
        ));
    }
    out.push_str("\n直せなかった打ち間違い(打ち間違いのせいの問題)の、違い 1 か所ずつの数\n");
    for (op, count) in &ops_left {
        out.push_str(&format!("{:<28} {:>5}\n", op.name(), count));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(reading: &str, typed: &str) -> CaseKind {
        let spellings = Spellings::new(&RomajiTable::builtin());
        let case = TypoCase {
            line: 1,
            typed: typed.to_string(),
            reading: Some(reading.to_string()),
            expected: vec![],
            tags: vec![],
        };
        kind_of(&spellings, &case)
    }

    #[test]
    fn kinds_are_found_on_the_keys() {
        assert_eq!(classify("かんじ", "kanji"), CaseKind::NoTypo);
        assert_eq!(classify("かんじ", "kannji"), CaseKind::NoTypo);
        assert_eq!(classify("しごと", "shigoto"), CaseKind::NoTypo);
        assert_eq!(classify("きって", "kitte"), CaseKind::NoTypo);
        assert_eq!(classify("きょう", "kyoi"), CaseKind::One(Op::Adjacent));
        assert_eq!(classify("きょう", "kyo"), CaseKind::One(Op::Missing));
        assert_eq!(classify("きって", "kite"), CaseKind::One(Op::MissingDouble));
        assert_eq!(classify("きょう", "kyouu"), CaseKind::One(Op::Doubled));
        assert_eq!(
            classify("きょう", "kyoiu"),
            CaseKind::One(Op::ExtraAdjacent)
        );
        assert_eq!(classify("きょう", "kyuo"), CaseKind::One(Op::Swapped));
        assert_eq!(classify("きょう", "kyuoi"), CaseKind::Several);
        assert_eq!(classify("かんじ", "漢字"), CaseKind::Unknown);
    }
}
