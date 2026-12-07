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
//! 品詞の名前が分からないとき(連接表に名前がないとき)は、どの語も自立語として扱うので、語ごとの区切りになる。

use std::ops::Range;

use kinamoci_dict::Connection;

use crate::converter::Segment;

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
