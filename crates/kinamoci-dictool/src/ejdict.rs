//! EJDict-hand(英和辞書。CC0)の見出しから、英単語の辞書パックの TSV を作る(`import-ejdict`)。
//!
//! 日本語と英語の自動の見分け(`docs/english-detect-plan.md`)に使う。**見出しは、英単語を、いまのローマ字の表で打ったときの
//! 読み**(かなにならない英字が全角で残る。`github` → `ぎてゅｂ` のような形)。その読みから引くと、表記は、英単語そのもの(半角)。
//!
//! - 取り込む見出し: 小文字の英字だけの語(3 字以上)。カンマで区切った異表記は、別の見出しとして扱う。大文字を含む語・句・
//!   略語・アポストロフィや数字を含む語は、取り込まない
//! - **全部かなとして読めてしまう綴り(`name` → `なめ`)は、取り込まない。** 日本語の読みとぶつかるので、日本語のまま
//!   (候補に出すだけ。計画の B 段)
//! - 読みは、入力と同じ `Session` に、1 字ずつ打って、できた入力中の文字列にする(読みの作り方が、入力とずれないように)
//! - 品詞は Mozc の「名詞,一般」。コストは、長いほど低くする(短い語は、日本語の打ち間違いと偶然ぶつかりやすい)
//!
//! 辞書の読みの符号は、全角の英字も、半角の英字と同じ符号にする(`kinamoci_dict::kana`)。

use std::collections::BTreeSet;
use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use kinamoci_core::romaji::RomajiTable;
use kinamoci_core::session::{Key, KeyEvent, Session};
use kinamoci_dict::{Connection, kana};

/// 取り込む語の品詞(Mozc の `id.def` の名前)。
pub const POS_NAME: &str = "名詞,一般,*,*,*,*,*";

/// 取り込む語の、最小の長さ(文字数)。
pub const MIN_LEN: usize = 3;

/// コストの決め方。`cost = max(min, base - per_letter * 長さ)`。
#[derive(Debug, Clone, Copy)]
pub struct CostRule {
    pub base: i32,
    pub per_letter: i32,
    pub min: i32,
}

impl Default for CostRule {
    fn default() -> CostRule {
        // 仮の値。英語まじりの評価セットで、決め直す(計画の PR 4)
        CostRule {
            base: 9000,
            per_letter: 500,
            min: 3500,
        }
    }
}

impl CostRule {
    pub fn cost(&self, len: usize) -> i16 {
        (self.base - self.per_letter * len as i32).max(self.min) as i16
    }
}

/// 数え上げ。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// 読んだ行
    pub lines: usize,
    /// 取り込める形の見出し(小文字の英字だけで、3 字以上。重なりを除く)
    pub headwords: usize,
    /// かなとして読めてしまうので、取り込まなかった見出し
    pub readable: usize,
    /// 読みに使えない文字があって、取り込まなかった見出し
    pub unencodable: usize,
    /// 書いた語
    pub written: usize,
}

/// 1 行(`見出し<TAB>意味`)から、取り込める形の見出しを取り出す。カンマで区切った異表記も、別々に返す。
pub fn headwords(line: &str) -> Vec<String> {
    let head = line.split('\t').next().unwrap_or("");
    head.split(',')
        .map(str::trim)
        .filter(|w| w.chars().count() >= MIN_LEN && w.chars().all(|c| c.is_ascii_lowercase()))
        .map(str::to_string)
        .collect()
}

/// 英単語を打ったときの、変換に使う読み(かなにならない英字は、全角で残る。末尾の `n` は `ん`)。
pub fn typed_reading(table: &Arc<RomajiTable>, word: &str) -> String {
    let mut session = Session::new(Arc::clone(table));
    session.set_prediction(false);
    let mut text = String::new();
    for c in word.chars() {
        let out = session.send_key(&KeyEvent::new(Key::Char(c)), None);
        if let Some(preedit) = out.preedit {
            text = preedit.text;
        }
    }
    // 変換のとき、保留中の `n` は `ん` になる(確定のときの読みに合わせる)
    if text.ends_with('ｎ') {
        text.pop();
        text.push('ん');
    }
    text
}

/// 読みに、全角の英字が 1 つでもあるか(なければ、全部かなとして読めている)。
fn has_fullwidth_letter(reading: &str) -> bool {
    reading.chars().any(|c| matches!(c, 'ａ'..='ｚ'))
}

/// 1 語を、取り込む語(読み・表記)にする。取り込まないなら、理由。
pub fn entry_of(table: &Arc<RomajiTable>, word: &str) -> Result<(String, String), Skip> {
    let reading = typed_reading(table, word);
    if !has_fullwidth_letter(&reading) {
        return Err(Skip::Readable);
    }
    if kana::encode(&reading).is_err() {
        return Err(Skip::Unencodable);
    }
    Ok((reading, word.to_string()))
}

/// 取り込まなかった理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    Readable,
    Unencodable,
}

/// `source_dir` の `*.txt`(EJDict-hand の `src/`)から、TSV を `output` に書く。
pub fn import(
    source_dir: &Path,
    connection: &Path,
    output: &Path,
    cost: CostRule,
) -> Result<Report, Box<dyn Error>> {
    let connection = Connection::open(connection)
        .map_err(|e| format!("{} を開けません: {e}", connection.display()))?;
    let pos = (0..connection.pos_name_count())
        .find(|&id| connection.pos_name(id as u16) == Some(POS_NAME))
        .ok_or(format!("連接表に品詞「{POS_NAME}」がありません"))? as u16;

    let mut files: Vec<_> = std::fs::read_dir(source_dir)
        .map_err(|e| format!("{} を読めません: {e}", source_dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "txt"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!(
            "{} に .txt がありません(scripts/fetch/ejdict.sh で取得してください)",
            source_dir.display()
        )
        .into());
    }

    let table = Arc::new(RomajiTable::builtin());
    let mut report = Report::default();
    let mut words = BTreeSet::new();
    for file in &files {
        let text = std::fs::read_to_string(file)
            .map_err(|e| format!("{} を読めません: {e}", file.display()))?;
        for line in text.lines() {
            report.lines += 1;
            words.extend(headwords(line));
        }
    }
    report.headwords = words.len();

    let mut out = String::from(
        "# EJDict-hand(CC0)の見出しから作った英単語。読み(英字が全角で残る形)→ 英単語\n\
         # 読み<TAB>左ID<TAB>右ID<TAB>コスト<TAB>表記\n",
    );
    for word in &words {
        match entry_of(&table, word) {
            Ok((reading, surface)) => {
                out.push_str(&format!(
                    "{reading}\t{pos}\t{pos}\t{}\t{surface}\n",
                    cost.cost(word.chars().count())
                ));
                report.written += 1;
            }
            Err(Skip::Readable) => report.readable += 1,
            Err(Skip::Unencodable) => report.unencodable += 1,
        }
    }
    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(output, out)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Arc<RomajiTable> {
        Arc::new(RomajiTable::builtin())
    }

    #[test]
    fn takes_lowercase_words_of_three_or_more_letters_and_splits_variants() {
        assert_eq!(headwords("github\t意味"), ["github"]);
        assert_eq!(headwords("color, colour\t色"), ["color", "colour"]);
        // 大文字・句・アポストロフィ・数字・短い語は取り込まない
        assert!(headwords("Japan\t日本").is_empty());
        assert!(headwords("ice cream\t氷菓").is_empty());
        assert!(headwords("'em\t=them").is_empty());
        assert!(headwords("a1\t").is_empty());
        assert!(headwords("go\t行く").is_empty());
    }

    #[test]
    fn a_word_that_cannot_be_read_as_kana_gets_a_reading_with_fullwidth_letters() {
        let (reading, surface) = entry_of(&table(), "test").unwrap();
        assert_eq!(surface, "test");
        assert!(
            reading.contains('ｔ') || reading.contains('ｓ'),
            "{reading}"
        );
        assert!(kana::encode(&reading).is_ok());
        // 全角の英字は、半角と同じ符号なので、半角の綴りと同じ見出しになる
        let half: String = reading
            .chars()
            .map(|c| match c {
                'ａ'..='ｚ' => char::from_u32(c as u32 - 0xFEE0).unwrap(),
                _ => c,
            })
            .collect();
        assert_eq!(kana::encode(&reading), kana::encode(&half));
    }

    #[test]
    fn a_word_that_reads_as_kana_is_left_to_japanese() {
        // `name` は `なめ`、`make` は `まけ` と読めてしまう
        assert_eq!(entry_of(&table(), "name"), Err(Skip::Readable));
        assert_eq!(entry_of(&table(), "make"), Err(Skip::Readable));
        // 末尾の `n` は、確定のとき `ん` になるので、`abandon`(あばんどん)も読める
        assert_eq!(entry_of(&table(), "abandon"), Err(Skip::Readable));
    }

    #[test]
    fn a_final_n_becomes_kana_n_like_when_committing() {
        // `abdomen` は、打っている途中は `あｂどめｎ`、確定のときの読みは `あｂどめん`
        let (reading, surface) = entry_of(&table(), "abdomen").unwrap();
        assert_eq!(surface, "abdomen");
        assert!(
            reading.ends_with('ん') && reading.contains('ｂ'),
            "{reading}"
        );
    }

    #[test]
    fn longer_words_cost_less_down_to_the_minimum() {
        let rule = CostRule::default();
        assert!(rule.cost(3) > rule.cost(6));
        assert_eq!(rule.cost(30), 3500);
    }
}
