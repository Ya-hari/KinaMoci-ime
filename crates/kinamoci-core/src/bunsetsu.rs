//! 文節(自立語に付属語をくっつけた、変換の単位)。
//!
//! 変換器が返すのは、辞書の語の並び([`Conversion`])。これを、Mozc の品詞の名前(連接表の品詞の一覧。
//! `id.def` の名前)で、文節にまとめる。
//!
//! - **付属語**(前の語にくっつける): 助詞・助動詞、接尾(名詞・動詞・形容詞)、非自立(名詞・動詞・形容詞)、
//!   名詞の特殊(「そう」「よう」)、読点・句点
//! - **接頭詞**: 次の語にくっつける(「お」+「茶」)
//! - **数**: 数が続くときは、1 つにする(「一」「二」「三」)
//! - それ以外は**自立語**で、新しい文節を始める
//!
//! 辞書には、「いい天気」のように、形容詞と名詞がまとめて 1 語になっているものがある(左の品詞は形容詞、
//! 右の品詞は名詞)。語の中は区切れないので、文節に分ける前に、2 語に分ける([`split_adjective_noun`])。
//!
//! 品詞の名前が分からないとき(連接表に名前がないとき)は、どの語も自立語として扱うので、語ごとの区切りになる。

use std::ops::Range;

use kinamoci_dict::Connection;

use crate::Converter;
use crate::converter::Segment;
use crate::lattice::{Node, Origin};

/// 語の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 自立語(新しい文節を始める)
    Independent,
    /// 付属語(前の語にくっつける)
    Attached,
    /// 接頭詞(次の語にくっつける)
    Prefix,
    /// 数
    Number,
}

fn kind_of(name: &str) -> Kind {
    const ATTACHED: [&str; 11] = [
        "助詞",
        "助動詞",
        "名詞,接尾",
        "動詞,接尾",
        "形容詞,接尾",
        "名詞,非自立",
        "動詞,非自立",
        "形容詞,非自立",
        "名詞,特殊",
        "記号,読点",
        "記号,句点",
    ];
    if name.starts_with("接頭詞") {
        Kind::Prefix
    } else if name.starts_with("名詞,数") {
        Kind::Number
    } else if ATTACHED.iter().any(|prefix| name.starts_with(prefix)) {
        Kind::Attached
    } else {
        Kind::Independent
    }
}

fn kind_of_id(connection: &Connection, id: u16) -> Kind {
    // 名前がない ID は、自立語(語ごとの区切り)
    connection.pos_name(id).map_or(Kind::Independent, kind_of)
}

/// 言い切り・名詞につながる形の、自立した形容詞(「いい」「高い」)。
fn is_plain_adjective(name: &str) -> bool {
    name.starts_with("形容詞,自立") && name.contains(",基本形")
}

/// 自立語の名詞(接尾・非自立・数などは除く)。
fn is_independent_noun(name: &str) -> bool {
    name.starts_with("名詞,") && kind_of(name) == Kind::Independent
}

/// 「形容詞 + 名詞」が 1 語になっているものを、辞書の 2 語に分ける。ほかの語は、そのまま。
///
/// 表記と読みは変えない(分けた 2 語をつなげると、もとの語になる)。辞書に、その区切り方の形容詞と名詞が
/// ないときは、分けない。分けた語は、辞書の語の品詞とコストを持つ。
pub fn split_adjective_noun(converter: &Converter, segments: Vec<Segment>) -> Vec<Segment> {
    let connection = converter.connection();
    let mut out = Vec::with_capacity(segments.len());
    for segment in segments {
        let compound = connection
            .pos_name(segment.left_id)
            .is_some_and(is_plain_adjective)
            && connection
                .pos_name(segment.right_id)
                .is_some_and(is_independent_noun);
        match compound.then(|| divide(converter, &segment)).flatten() {
            Some(words) => out.extend(words),
            None => out.push(segment),
        }
    }
    out
}

/// 語を、形容詞と名詞の 2 語に分ける。分け方がいくつもあるときは、コストの合計が一番小さいもの。
fn divide(converter: &Converter, segment: &Segment) -> Option<[Segment; 2]> {
    let connection = converter.connection();
    let lattice = converter.lattice(&segment.reading);
    let from_dictionary = |node: &Node| node.origin != Origin::Unknown;
    let word = |node: &Node| Segment {
        reading: lattice.reading(node.start, node.end),
        surface: node.surface.clone(),
        left_id: node.left_id,
        right_id: node.right_id,
        word_cost: node.cost,
        penalty: node.penalty,
        origin: node.origin,
    };
    let mut best: Option<(i64, [Segment; 2])> = None;
    for &head_id in lattice.starts_at(0) {
        let head = lattice.node(head_id);
        let Some(rest) = segment.surface.strip_prefix(head.surface.as_str()) else {
            continue;
        };
        if head.end >= lattice.len()
            || !from_dictionary(head)
            || !connection
                .pos_name(head.left_id)
                .is_some_and(is_plain_adjective)
        {
            continue;
        }
        for &tail_id in lattice.starts_at(head.end) {
            let tail = lattice.node(tail_id);
            if tail.end != lattice.len()
                || tail.surface != rest
                || !from_dictionary(tail)
                || !connection
                    .pos_name(tail.left_id)
                    .is_some_and(is_independent_noun)
            {
                continue;
            }
            let cost = i64::from(head.cost) + i64::from(tail.cost);
            if best.as_ref().is_none_or(|(lowest, _)| cost < *lowest) {
                best = Some((cost, [word(head), word(tail)]));
            }
        }
    }
    best.map(|(_, words)| words)
}

/// 語の並びを、文節に分ける。戻り値は、`segments` の添え字の範囲(隙間なく、順に並ぶ)。
pub fn group(connection: &Connection, segments: &[Segment]) -> Vec<Range<usize>> {
    let mut groups: Vec<Range<usize>> = Vec::new();
    let mut previous: Option<Kind> = None;
    for (index, segment) in segments.iter().enumerate() {
        let kind = kind_of_id(connection, segment.left_id);
        let joins = match (previous, kind) {
            (None, _) => false,
            // 接頭詞の次は、何でもくっつける
            (Some(Kind::Prefix), _) => true,
            (Some(_), Kind::Attached) => true,
            (Some(Kind::Number), Kind::Number) => true,
            _ => false,
        };
        match groups.last_mut() {
            Some(last) if joins => last.end = index + 1,
            _ => groups.push(index..index + 1),
        }
        previous = Some(kind);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::mini_with;

    /// 「いい天気」が 1 語で入った辞書(左は形容詞 5、右は名詞 1)。
    fn compound_words(engine: &Converter, reading: &str) -> Vec<String> {
        let words = split_adjective_noun(engine, engine.convert(reading).segments);
        words.into_iter().map(|w| w.surface).collect()
    }

    #[test]
    fn an_adjective_noun_word_is_split_into_its_two_words() {
        let engine = mini_with(&[("いいてんき", 5, 1, 100, "いい天気")]);
        assert_eq!(engine.convert("いいてんき").segments.len(), 1);
        assert_eq!(compound_words(&engine, "いいてんき"), ["いい", "天気"]);
        let words = split_adjective_noun(&engine, engine.convert("いいてんき").segments);
        assert_eq!(
            (words[0].reading.as_str(), words[1].reading.as_str()),
            ("いい", "てんき")
        );
        assert_eq!(group(engine.connection(), &words), [0..1, 1..2]);
    }

    #[test]
    fn a_word_that_is_not_adjective_plus_noun_or_cannot_be_divided_stays() {
        // 辞書に「良い」も「陽気」もないので、分けられない
        let engine = mini_with(&[("いいようき", 5, 1, 100, "良い陽気")]);
        assert_eq!(compound_words(&engine, "いいようき"), ["良い陽気"]);
        // 左が形容詞でない語(名詞 + 名詞)は、分けない
        let engine = mini_with(&[("てんきてん", 1, 1, 100, "天気点")]);
        assert_eq!(compound_words(&engine, "てんきてん"), ["天気点"]);
    }

    #[test]
    fn classifies_mozc_pos_names() {
        for name in [
            "助詞,格助詞,一般,*,*,*,*",
            "助動詞,*,*,*,特殊・デス,基本形,*",
            "名詞,接尾,一般,*,*,*,*",
            "動詞,非自立,*,*,一段,連用形,*",
            "形容詞,接尾,*,*,*,*,*",
            "名詞,非自立,一般,*,*,*,*",
            "名詞,特殊,助動詞語幹,*,*,*,*",
            "記号,読点,*,*,*,*,*",
        ] {
            assert_eq!(kind_of(name), Kind::Attached, "{name}");
        }
        for name in [
            "名詞,一般,*,*,*,*,*",
            "名詞,固有名詞,人名,姓,*,*,*",
            "動詞,自立,*,*,五段・カ行イ音便,連用形,*",
            "形容詞,自立,*,*,形容詞・イ段,基本形,*",
            "副詞,一般,*,*,*,*,*",
            "接続詞,*,*,*,*,*,*",
            "連体詞,*,*,*,*,*,*",
            "記号,一般,*,*,*,*,*",
            "BOS/EOS,*,*,*,*,*,*",
        ] {
            assert_eq!(kind_of(name), Kind::Independent, "{name}");
        }
        assert_eq!(kind_of("接頭詞,名詞接続,*,*,*,*,*"), Kind::Prefix);
        assert_eq!(kind_of("名詞,数,*,*,*,*,*"), Kind::Number);
    }
}
