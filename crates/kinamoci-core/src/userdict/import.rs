//! ほかの IME のユーザー辞書(テキストの書き出し)の取り込み。コードは自分で書いたもので、ほかの IME のコードは写していない。
//!
//! - Microsoft IME: 辞書ツールの「テキストファイルで出力」。UTF-16、`!` で始まる行は飛ばす。「読み・表記・品詞」のタブ区切り
//! - Google 日本語入力(Mozc): 辞書ツールの「エクスポート」。「読み・表記・品詞・メモ」のタブ区切り
//! - KinaMoci: [`UserDictionary::to_text`] の形

use kinamoci_dict::kana::katakana_to_hiragana;

use super::{Pos, UnknownFormat, UserDictionary, UserWord, valid_reading};

/// 取り込みの結果。反映する前に、数を利用者に見せる。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportResult {
    /// 取り込める語(読みはひらがなに直してある)
    pub words: Vec<UserWord>,
    /// 読めなかった行・読みをひらがなにできなかった行の数
    pub skipped: usize,
    /// 品詞が KinaMoci にないので、名詞にした数
    pub pos_defaulted: usize,
}

/// バイト列を文字列にする。BOM つきの UTF-16(LE/BE)と、UTF-8(BOM はあってもなくても)を読む。
/// BOM がなくて UTF-8 でもなければ、UTF-16 LE とみなす。読めなければ `None`。
pub fn decode_text(bytes: &[u8]) -> Option<String> {
    let utf16 = |bytes: &[u8], le: bool| -> Option<String> {
        if !bytes.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&p| {
                if le {
                    u16::from_le_bytes(p)
                } else {
                    u16::from_be_bytes(p)
                }
            })
            .collect();
        String::from_utf16(&units).ok()
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, true),
        [0xfe, 0xff, rest @ ..] => utf16(rest, false),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8(rest.to_vec()).ok(),
        _ => match String::from_utf8(bytes.to_vec()) {
            Ok(text) => Some(text),
            Err(_) => utf16(bytes, true),
        },
    }
}

/// 他の IME の品詞の名前を、KinaMoci の品詞にする。`true` は、当てはまるものがなくて名詞にしたとき。
fn map_pos(name: &str) -> (Pos, bool) {
    let pos = match name.trim() {
        "名詞" | "固有名詞" | "普通名詞" | "一般名詞" => Pos::Noun,
        "人名" | "姓" | "名" | "姓名" => Pos::Person,
        "地名" | "地域" => Pos::Place,
        "組織" => Pos::Org,
        "短縮よみ" | "短縮読み" => Pos::Short,
        "顔文字" => Pos::Emoticon,
        "そのほか" | "その他" => Pos::Other,
        _ => return (Pos::Noun, true),
    };
    (pos, false)
}

/// 「読み・表記・品詞・メモ」のタブ区切り。`comment` で始まる行と、空行は飛ばす(数えない)。
fn tab_separated(text: &str, comment: Option<char>, day: u32) -> ImportResult {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut result = ImportResult::default();
    for line in text.lines() {
        if line.trim().is_empty() || comment.is_some_and(|c| line.starts_with(c)) {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 2 {
            result.skipped += 1;
            continue;
        }
        let reading = katakana_to_hiragana(f[0].trim());
        let surface = f[1].trim();
        if !valid_reading(&reading) || surface.is_empty() || surface.chars().any(char::is_control) {
            result.skipped += 1;
            continue;
        }
        let (pos, defaulted) = f.get(2).map_or((Pos::Noun, false), |p| map_pos(p));
        result.pos_defaulted += usize::from(defaulted);
        result.words.push(UserWord {
            reading,
            surface: surface.to_string(),
            pos,
            memo: f.get(3).map(|m| m.trim().to_string()).unwrap_or_default(),
            day,
        });
    }
    result
}

/// Microsoft IME のテキスト書き出し(文字にしたもの。バイト列は [`decode_text`] で)。
pub fn from_microsoft_ime(text: &str, day: u32) -> ImportResult {
    tab_separated(text, Some('!'), day)
}

/// Google 日本語入力(Mozc)のエクスポート。
pub fn from_mozc(text: &str, day: u32) -> ImportResult {
    tab_separated(text, Some('#'), day)
}

/// KinaMoci の形。
pub fn from_kinamoci(text: &str) -> Result<ImportResult, UnknownFormat> {
    let (dictionary, skipped) = UserDictionary::from_text(text)?;
    Ok(ImportResult {
        words: dictionary.words().to_vec(),
        skipped,
        pos_defaulted: 0,
    })
}

impl UserDictionary {
    /// 取り込む。すでにある同じ読みと表記は、取り込まず(古いまま)、飛ばした数を返す。取り込んだ数は `.0`。
    pub fn import(&mut self, words: &[UserWord]) -> (usize, usize) {
        let (mut added, mut already) = (0, 0);
        for w in words {
            if self.lookup(&w.reading).any(|e| e.surface == w.surface) {
                already += 1;
            } else if self.add(w.clone()) {
                added += 1;
            }
        }
        (added, already)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xfe];
        for unit in text.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn decodes_utf16_and_utf8() {
        assert_eq!(decode_text(&utf16le("あ\t亜\n")).unwrap(), "あ\t亜\n");
        assert_eq!(decode_text("あ".as_bytes()).unwrap(), "あ");
        let mut bom = vec![0xef, 0xbb, 0xbf];
        bom.extend("あ".as_bytes());
        assert_eq!(decode_text(&bom).unwrap(), "あ");
        assert!(decode_text(&[0xff, 0xfe, 0x00]).is_none());
    }

    #[test]
    fn microsoft_ime_export() {
        let text = "!Microsoft IME Dictionary Tool\n!Version: 98.10\n\
                    きなもち\tKinaMoci\t名詞\n\
                    たなか\t田中\t人名\n\
                    ニチニチ\t日々\t副詞\n\
                    abc\tx\t名詞\n\
                    ばらばら\n";
        let r = from_microsoft_ime(text, 100);
        assert_eq!(r.words.len(), 3);
        assert_eq!((r.skipped, r.pos_defaulted), (2, 1));
        assert_eq!(r.words[1].pos, Pos::Person);
        // カタカナの読みは、ひらがなに直す
        assert_eq!(r.words[2].reading, "にちにち");
        assert_eq!(r.words[2].pos, Pos::Noun);
        assert_eq!(r.words[0].day, 100);
    }

    #[test]
    fn mozc_export_keeps_the_memo() {
        let r = from_mozc("きなもち\tKinaMoci\t固有名詞\tアプリ名\n#comment\n", 1);
        assert_eq!(r.words.len(), 1);
        assert_eq!((r.words[0].memo.as_str(), r.skipped), ("アプリ名", 0));
    }

    #[test]
    fn importing_skips_words_already_there() {
        let mut d = UserDictionary::new();
        let r = from_mozc("あ\t亜\t名詞\nあ\t阿\t名詞\n", 1);
        assert_eq!(d.import(&r.words), (2, 0));
        assert_eq!(d.import(&r.words), (0, 2));
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn kinamoci_format_is_read_back() {
        let mut d = UserDictionary::new();
        d.import(&from_mozc("あ\t亜\t名詞\n", 1).words);
        let r = from_kinamoci(&d.to_text()).unwrap();
        assert_eq!(r.words.len(), 1);
        assert!(from_kinamoci("x").is_err());
    }
}
