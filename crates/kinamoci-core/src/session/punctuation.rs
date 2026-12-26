//! 句読点の形(「、。」か「，．」など)。
//!
//! 変換器・学習・記録の中では、句読点は、いつも「、」「。」。**画面に出すときと、確定するときだけ、形を変える**
//! (辞書と言語モデルは「、」「。」で作ってあるので、変換の結果は、この設定では変わらない)。
//!
//! 変えるのは、句読点を打った文節だけ。辞書の語に入っている「。」(「モーニング娘。」など)は、そのまま。
//! 変えても文字の数は同じなので、文節の位置は、ずれない。

use std::borrow::Cow;

use super::{Session, State};

/// 句読点の形。既定は「、。」。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Punctuation {
    /// 「、」の代わりに「，」を使う
    pub comma: bool,
    /// 「。」の代わりに「．」を使う
    pub period: bool,
}

impl Punctuation {
    /// 変えるものと、変えたあとの組。
    fn pairs(self) -> impl Iterator<Item = (char, char)> {
        [
            self.comma.then_some(('、', '，')),
            self.period.then_some(('。', '．')),
        ]
        .into_iter()
        .flatten()
    }

    /// 打ったままの文字(読み)の句読点を、この形にする。
    fn typed<'a>(self, text: &'a str) -> Cow<'a, str> {
        if !self.pairs().any(|(from, _)| text.contains(from)) {
            return Cow::Borrowed(text);
        }
        let one = |c| {
            self.pairs()
                .find(|&(from, _)| from == c)
                .map_or(c, |(_, to)| to)
        };
        Cow::Owned(text.chars().map(one).collect())
    }

    /// 読み `reading` の文節の、候補の句読点を、この形にする。候補に「、」と「，」が両方あっても、同じものが
    /// 2 つにならないように、入れ替える(選べば、もう一方も入れられる)。
    fn candidate<'a>(self, reading: &str, text: &'a str) -> Cow<'a, str> {
        if !self.pairs().any(|(from, _)| reading.contains(from)) {
            return Cow::Borrowed(text);
        }
        let one = |c| {
            self.pairs()
                .filter(|&(from, _)| reading.contains(from))
                .find_map(|(from, to)| match c {
                    c if c == from => Some(to),
                    c if c == to => Some(from),
                    _ => None,
                })
                .unwrap_or(c)
        };
        Cow::Owned(text.chars().map(one).collect())
    }
}

impl Session {
    /// 句読点の形を決める。次に画面に出すものから効く。
    pub fn set_punctuation(&mut self, punctuation: Punctuation) {
        self.punctuation = punctuation;
    }

    /// 打ったままの読みを、画面に出す形にする。
    pub(super) fn show_reading<'a>(&self, reading: &'a str) -> Cow<'a, str> {
        self.punctuation.typed(reading)
    }

    /// 選んでいる文節の候補を、画面に出す形にする。
    pub(super) fn show_candidates<'a>(
        &self,
        reading: &str,
        candidates: &'a [String],
    ) -> Cow<'a, [String]> {
        if !self
            .punctuation
            .pairs()
            .any(|(from, _)| reading.contains(from))
        {
            return Cow::Borrowed(candidates);
        }
        candidates
            .iter()
            .map(|c| self.punctuation.candidate(reading, c).into_owned())
            .collect()
    }

    /// 予測の窓の 1 つを、画面に出す形にする。
    pub(super) fn show_suggestion<'a>(&self, text: &'a str) -> Cow<'a, str> {
        // 打った読みに句読点がなければ、予測の語が、もとから持っているもの
        if self.show_reading(&self.suggest.reading) == self.suggest.reading {
            Cow::Borrowed(text)
        } else {
            self.show_reading(text)
        }
    }

    /// いまの入力の全体の文字列(`text`。見せているものか、確定するもの)を、画面に出す形にする。
    pub(super) fn show_text(&self, text: String) -> String {
        if self.punctuation == Punctuation::default() {
            return text;
        }
        // 文節ごとの、読みと、表記の文字の数
        let clauses: Vec<(&str, usize)> = match &self.state {
            State::Direct => Vec::new(),
            State::Input(_) if self.suggest.selected_text().is_some() => {
                return self.show_suggestion(&text).into_owned();
            }
            State::Input(_) => self
                .live
                .shown
                .iter()
                .map(|c| (c.reading.as_str(), c.surface.chars().count()))
                .collect(),
            State::Converting { clauses, .. } => clauses
                .iter()
                .map(|c| (c.reading.as_str(), c.surface().chars().count()))
                .collect(),
        };
        let mut rest = text.as_str();
        let mut out = String::with_capacity(text.len());
        for (reading, length) in clauses {
            let end = rest
                .char_indices()
                .nth(length)
                .map_or(rest.len(), |(i, _)| i);
            let (clause, after) = rest.split_at(end);
            out.push_str(&self.punctuation.candidate(reading, clause));
            rest = after;
        }
        // 残りは、まだ変換していない読み
        out.push_str(&self.punctuation.typed(rest));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WESTERN: Punctuation = Punctuation {
        comma: true,
        period: true,
    };

    #[test]
    fn only_the_chosen_marks_change() {
        assert_eq!(WESTERN.typed("はい、そう。"), "はい，そう．");
        let comma = Punctuation {
            comma: true,
            period: false,
        };
        assert_eq!(comma.typed("はい、そう。"), "はい，そう。");
        assert_eq!(Punctuation::default().typed("はい、そう。"), "はい、そう。");
    }

    #[test]
    fn a_word_that_has_the_mark_by_itself_is_kept() {
        assert_eq!(
            WESTERN.candidate("もーにんぐむすめ", "モーニング娘。"),
            "モーニング娘。"
        );
        // 打った文節では、入れ替える(同じ候補が 2 つにならない)
        assert_eq!(WESTERN.candidate("、", "、"), "，");
        assert_eq!(WESTERN.candidate("、", "，"), "、");
        // 読みにないほうは、変えない
        assert_eq!(WESTERN.candidate("、", "。"), "。");
    }
}
