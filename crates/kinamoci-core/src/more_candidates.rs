//! Space で変換したときの、候補の一覧の後ろに足す候補(1 位と、今までの候補の並びは変えない)。
//!
//! 1. 辞書の同じ読みの語: 文節の頭の語と同じ読みの、辞書のほかの語(後ろの助詞などは、そのまま付ける)
//! 2. 文字の形: 半角カタカナ
//!
//! 打っている途中(ライブ変換・予測)では使わない。打鍵の時間は変わらない。

use kinamoci_dict::kana;

use crate::Converter;

/// 辞書の同じ読みの語を、多くても何個足すか(一覧が長くなりすぎないように)。
pub const MAX_DICTIONARY_WORDS: usize = 60;

/// `list`(今までの候補)の後ろに、足す候補を付ける。`list` にすでにあるものは、足さない。
pub fn append(converter: &Converter, reading: &str, list: &mut Vec<String>) {
    let push = |list: &mut Vec<String>, text: String| {
        if !text.is_empty() && !list.contains(&text) {
            list.push(text);
        }
    };
    for word in dictionary_words(converter, reading) {
        push(list, word);
    }
    if let Some(half) = halfwidth_katakana(reading) {
        push(list, half);
    }
}

/// 文節の頭の語と同じ読みの、辞書の語(コストの小さい順)。後ろの語(助詞など)の表記は、そのまま付ける。
///
/// 後ろに語が続くときは、頭の語と右の品詞が同じ語だけにする(後ろとのつながりが、同じになる)。
/// 文節が 1 語だけなら、品詞は問わない(人名・地名なども出る)。英単語の辞書と、無効にした辞書は引かない。
pub fn dictionary_words(converter: &Converter, reading: &str) -> Vec<String> {
    let segments = converter.convert(reading).segments;
    let Some(head) = segments.first() else {
        return Vec::new();
    };
    let tail: String = segments[1..].iter().map(|s| s.surface.as_str()).collect();
    let skip = converter.english_dictionary();
    let mut found: Vec<(i16, String)> = Vec::new();
    for (i, dictionary) in converter.dictionaries().iter().enumerate() {
        if Some(i) == skip {
            continue;
        }
        for entry in dictionary.lookup(&head.reading) {
            if !tail.is_empty() && entry.right_id != head.right_id {
                continue;
            }
            found.push((entry.cost, format!("{}{tail}", entry.surface)));
        }
    }
    // 同じコストなら、辞書の順(基本の辞書が先)
    found.sort_by_key(|(cost, _)| *cost);
    let mut out: Vec<String> = Vec::new();
    for (_, text) in found {
        if !out.contains(&text) {
            out.push(text);
            if out.len() == MAX_DICTIONARY_WORDS {
                break;
            }
        }
    }
    out
}

/// ひらがな(とカタカナ・長音)だけの読みを、半角カタカナにする。半角にない字(ゎ・ゐ・ゑ など)があれば `None`。
pub fn halfwidth_katakana(reading: &str) -> Option<String> {
    let mut out = String::new();
    for c in kana::hiragana_to_katakana(reading).chars() {
        out.push_str(halfwidth_of(c)?);
    }
    (!out.is_empty()).then_some(out)
}

/// 全角カタカナ 1 字の、半角の形(濁点・半濁点は、2 字になる)。
fn halfwidth_of(c: char) -> Option<&'static str> {
    const PLAIN: &str = "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン";
    const HALF: [&str; 46] = [
        "ｱ", "ｲ", "ｳ", "ｴ", "ｵ", "ｶ", "ｷ", "ｸ", "ｹ", "ｺ", "ｻ", "ｼ", "ｽ", "ｾ", "ｿ", "ﾀ", "ﾁ", "ﾂ",
        "ﾃ", "ﾄ", "ﾅ", "ﾆ", "ﾇ", "ﾈ", "ﾉ", "ﾊ", "ﾋ", "ﾌ", "ﾍ", "ﾎ", "ﾏ", "ﾐ", "ﾑ", "ﾒ", "ﾓ", "ﾔ",
        "ﾕ", "ﾖ", "ﾗ", "ﾘ", "ﾙ", "ﾚ", "ﾛ", "ﾜ", "ｦ", "ﾝ",
    ];
    if let Some(i) = PLAIN.chars().position(|p| p == c) {
        return Some(HALF[i]);
    }
    Some(match c {
        'ァ' => "ｧ",
        'ィ' => "ｨ",
        'ゥ' => "ｩ",
        'ェ' => "ｪ",
        'ォ' => "ｫ",
        'ッ' => "ｯ",
        'ャ' => "ｬ",
        'ュ' => "ｭ",
        'ョ' => "ｮ",
        'ー' => "ｰ",
        '・' => "･",
        'ガ' => "ｶﾞ",
        'ギ' => "ｷﾞ",
        'グ' => "ｸﾞ",
        'ゲ' => "ｹﾞ",
        'ゴ' => "ｺﾞ",
        'ザ' => "ｻﾞ",
        'ジ' => "ｼﾞ",
        'ズ' => "ｽﾞ",
        'ゼ' => "ｾﾞ",
        'ゾ' => "ｿﾞ",
        'ダ' => "ﾀﾞ",
        'ヂ' => "ﾁﾞ",
        'ヅ' => "ﾂﾞ",
        'デ' => "ﾃﾞ",
        'ド' => "ﾄﾞ",
        'バ' => "ﾊﾞ",
        'ビ' => "ﾋﾞ",
        'ブ' => "ﾌﾞ",
        'ベ' => "ﾍﾞ",
        'ボ' => "ﾎﾞ",
        'パ' => "ﾊﾟ",
        'ピ' => "ﾋﾟ",
        'プ' => "ﾌﾟ",
        'ペ' => "ﾍﾟ",
        'ポ' => "ﾎﾟ",
        'ヴ' => "ｳﾞ",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{mini, mini_with};

    #[test]
    fn halfwidth_katakana_covers_voiced_small_and_long_marks() {
        assert_eq!(halfwidth_katakana("ねこ").as_deref(), Some("ﾈｺ"));
        assert_eq!(
            halfwidth_katakana("がっこうぱーてぃー").as_deref(),
            Some("ｶﾞｯｺｳﾊﾟｰﾃｨｰ")
        );
        assert_eq!(halfwidth_katakana("ゔぁ").as_deref(), Some("ｳﾞｧ"));
        // 半角にない字があれば、出さない
        assert_eq!(halfwidth_katakana("くゎ"), None);
        assert_eq!(halfwidth_katakana("abc"), None);
        assert_eq!(halfwidth_katakana(""), None);
    }

    #[test]
    fn dictionary_words_keep_the_tail_and_the_same_right_part_of_speech() {
        // てんき(天気・転機)は同じ品詞。てんき + が(助詞)なら、どちらにも「が」を付ける
        let converter = mini_with(&[("てんき", 1, 1, 9000, "転機")]);
        let words = dictionary_words(&converter, "てんき");
        assert!(words.contains(&"天気".to_string()), "{words:?}");
        assert!(words.contains(&"転機".to_string()), "{words:?}");
        let mut list = vec!["天気".to_string()];
        append(&converter, "てんき", &mut list);
        // 先頭は変えない。後ろに、辞書の語と半角カタカナ
        assert_eq!(list[0], "天気");
        assert!(list.contains(&"転機".to_string()), "{list:?}");
        assert_eq!(list.last().map(String::as_str), Some("ﾃﾝｷ"));
        assert_eq!(list.iter().filter(|s| *s == "天気").count(), 1);
    }

    #[test]
    fn nothing_is_added_for_an_empty_reading() {
        let converter = mini();
        assert!(dictionary_words(&converter, "").is_empty());
        let mut list = Vec::new();
        append(&converter, "", &mut list);
        assert!(list.is_empty());
    }
}
