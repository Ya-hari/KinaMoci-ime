//! ユーザー辞書の「単語を登録する」窓の、起動の指定と、入力の検査(設計は #83)。
//!
//! 窓は、設定のプログラムを `--register-word <読み>` で開いたときだけ出る(`add_word_window.rs`)。
//! 入力中の Ctrl+F7 で、サーバーがこの形で開く(core #104)。読みは、省いてもよい(空の読みで開く)。
//! 設定の画面は作らず、この小さな窓だけを出す。

use std::ffi::OsString;

/// 品詞の選択肢(#83 の案)。先頭が、最初に選ばれているもの。
pub const PARTS: [&str; 7] = [
    "名詞",
    "人名",
    "地名",
    "組織",
    "短縮よみ",
    "顔文字",
    "そのほか",
];

/// 窓を開くときの指定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// 最初から入れておく読み(なければ空)
    pub reading: String,
}

/// 引数に `--register-word` があれば、登録の窓の指定を返す。次の引数が読み(`--` で始まるものは、読みとしない)。
pub fn from_args(args: impl Iterator<Item = OsString>) -> Option<Request> {
    let args: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    let at = args.iter().position(|a| a == "--register-word")?;
    let reading = args
        .get(at + 1)
        .filter(|r| !r.starts_with("--"))
        .map(|r| r.trim().to_string())
        .unwrap_or_default();
    Some(Request { reading })
}

/// 検査を通った、登録する語。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub reading: String,
    pub surface: String,
    /// `PARTS` の何番目か
    pub part: usize,
}

/// 入力を整えて、登録できるか調べる。だめなときは、画面に出す理由を返す。
pub fn check(reading: &str, surface: &str, part: usize) -> Result<Word, &'static str> {
    let reading = reading.trim();
    let surface = surface.trim();
    if reading.is_empty() {
        return Err("読みを入れてください");
    }
    if surface.is_empty() {
        return Err("表記を入れてください");
    }
    // 辞書は、タブと改行で区切るので、入れられない
    if [reading, surface]
        .iter()
        .any(|t| t.chars().any(char::is_control))
    {
        return Err("タブや改行は入れられません");
    }
    Ok(Word {
        reading: reading.to_string(),
        surface: surface.to_string(),
        part: part.min(PARTS.len() - 1),
    })
}

/// 語を、サーバーへ渡す。管理用パイプに登録の要求(`AddUserWords`)がまだないため、今は、できないと返すだけ。
pub fn submit(_word: &Word) -> Result<(), &'static str> {
    Err("登録のしくみ(サーバー側)がまだないため、今は登録できません")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Option<Request> {
        from_args(list.iter().map(OsString::from))
    }

    #[test]
    fn the_window_opens_only_with_register_word() {
        assert_eq!(args(&[]), None);
        assert_eq!(args(&["--page", "usage"]), None);
        // 前の合図(--add-word)は、もう使わない
        assert_eq!(args(&["--add-word", "--reading", "きなこ"]), None);
        assert_eq!(
            args(&["--register-word"]),
            Some(Request {
                reading: String::new()
            })
        );
    }

    #[test]
    fn the_reading_is_taken_from_the_next_argument() {
        assert_eq!(
            args(&["--register-word", " きなこ "]).unwrap().reading,
            "きなこ"
        );
        assert_eq!(args(&["--register-word", "--page"]).unwrap().reading, "");
        assert_eq!(
            args(&["--page", "about", "--register-word", "きなこ"])
                .unwrap()
                .reading,
            "きなこ"
        );
    }

    #[test]
    fn empty_and_broken_input_is_refused() {
        assert!(check("", "黄粉", 0).is_err());
        assert!(check("きなこ", "  ", 0).is_err());
        assert!(check("きな\tこ", "黄粉", 0).is_err());
        assert!(check("きなこ", "黄\n粉", 0).is_err());
    }

    #[test]
    fn good_input_is_trimmed_and_the_part_is_kept_in_range() {
        let word = check(" きなこ ", " 黄粉 ", 99).unwrap();
        assert_eq!(word.reading, "きなこ");
        assert_eq!(word.surface, "黄粉");
        assert_eq!(word.part, PARTS.len() - 1);
    }

    #[test]
    fn registration_is_not_available_yet() {
        let word = check("きなこ", "黄粉", 0).unwrap();
        assert!(submit(&word).is_err());
    }
}
