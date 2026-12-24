//! 少し遅れて届く補正(zenz)を、変換中の文節に当てはめる(`docs/zenz-correction-plan.md`)。
//!
//! 流れ: Space で変換したら [`Session::correction_reading`] の読みを、呼ぶ側が zenz に渡す。答えが来たら
//! [`Session::apply_correction`] に渡す。その間にキーが来ていれば、何も変えない(古い補正を出さない)。
//!
//! 補正は、文節ごとに当てはめる。次の文節は、元のまま残す:
//! - 補正と同じ表記の文節
//! - ユーザー辞書の語が入っている文節
//! - 覚えた表記(学習)を出している文節。元の変換を選び直した人に、同じ補正を出し続けないため
//!
//! 変えた文節では、補正が 1 番目、元の変換が 2 番目の候補になる。

use std::collections::HashMap;

use super::*;
use crate::align::AlignToken;

/// 補正を頼む読みの、長さの上限(文字)。これより長い文は、時間内に終わらない。
const MAX_READING: usize = 100;

/// 補正で変わる文節 1 つ分(元の文節をまとめることがある)。
struct Group {
    /// 元の文節の範囲
    clauses: std::ops::Range<usize>,
    /// 補正の表記
    corrected: String,
}

impl Session {
    /// Space で変換した直後で、まだ何もしていないときの、読みの全体。補正を頼めないときは `None`
    /// (英字が入っている、長すぎる、打ち間違いを直した変換)。
    pub fn correction_reading(&self) -> Option<&str> {
        self.correctable.as_deref()
    }

    /// 変換に入ったところで、補正を頼める読みを覚える。
    pub(super) fn offer_correction(&mut self) {
        self.correctable = match &self.state {
            State::Converting { clauses, .. } if !self.corrected => {
                let reading: String = clauses.iter().map(|c| c.reading.as_str()).collect();
                let letters =
                    |c: char| c.is_ascii_alphabetic() || matches!(c, 'ａ'..='ｚ' | 'Ａ'..='Ｚ');
                let fits = reading.chars().count() <= MAX_READING && !reading.contains(letters);
                fits.then_some(reading)
            }
            _ => None,
        };
    }

    /// `reading` への補正 `text` を、変換中の文節に当てはめる。画面が変わるときだけ、新しい内容を返す。
    ///
    /// 変換してからキーが来ていたとき、`text` が辞書の語とかな書きで組み立てられないときは、何も変えない。
    pub fn apply_correction(
        &mut self,
        converter: &Converter,
        reading: &str,
        text: &str,
    ) -> Option<Output> {
        if self.correctable.as_deref() != Some(reading) {
            return None;
        }
        // 1 回の変換に、補正は 1 回だけ
        self.correctable = None;
        let State::Converting { clauses, focus } = &self.state else {
            return None;
        };
        let groups: Vec<Group> = match_clauses(converter, clauses, reading, text)?
            .into_iter()
            .filter(|g| !self.keeps_original(converter, clauses, g))
            .collect();
        if groups.is_empty() {
            return None;
        }
        let whole = groups[0].clauses.len() == clauses.len();
        let old_focus = *focus;
        let State::Converting { clauses, .. } = &mut self.state else {
            unreachable!("上で確かめた")
        };
        let mut old = std::mem::take(clauses).into_iter();
        let mut new: Vec<Clause> = Vec::new();
        let mut new_focus = 0;
        let mut at = 0;
        let mut groups = groups.into_iter().peekable();
        while let Some(first) = old.next() {
            let start = at;
            let clause = match groups.next_if(|g| g.clauses.start == start) {
                Some(group) => {
                    let mut merged = vec![first];
                    merged.extend(old.by_ref().take(group.clauses.len() - 1));
                    at = group.clauses.end;
                    romaji_word::with_candidate_keys(self.typed_keys.clone(), || {
                        corrected_clause(converter, &merged, group.corrected, whole)
                    })
                }
                None => {
                    at += 1;
                    first
                }
            };
            if (start..at).contains(&old_focus) {
                new_focus = new.len();
            }
            new.push(clause);
        }
        self.state = State::Converting {
            clauses: new,
            focus: new_focus,
        };
        let mut out = self.shown();
        out.mode = Some(self.mode);
        Some(out)
    }

    /// 補正で変えない文節か(ユーザー辞書の語か、覚えた表記を出している)。
    fn keeps_original(&self, converter: &Converter, clauses: &[Clause], group: &Group) -> bool {
        let learning = self.learning.as_ref().map(learning::read);
        group.clauses.clone().any(|i| {
            let clause = &clauses[i];
            let prev = (i > 0).then(|| (clauses[i - 1].surface(), clauses[i - 1].reading.as_str()));
            clause.learned.as_deref() == Some(clause.surface())
                || learning
                    .as_ref()
                    .is_some_and(|l| l.preferred(prev, &clause.reading) == Some(clause.surface()))
                || converter.contains_user_word(&clause.reading, clause.surface())
        })
    }
}

/// 補正の表記を、元の文節の区切りに合わせて分ける。表記が変わるところだけを返す。
/// 区切りが合わないところは、合うところまでの文節を 1 つにまとめる。
///
/// `text` が、辞書の語とかな書き(読みのまま)で組み立てられなければ `None`。
fn match_clauses(
    converter: &Converter,
    clauses: &[Clause],
    reading: &str,
    text: &str,
) -> Option<Vec<Group>> {
    let words = converter
        .align_or_spell(&[AlignToken {
            reading: reading.to_string(),
            surface: text.to_string(),
        }])?
        .words;
    // 語の終わり: 読みの位置 → 表記の位置
    let mut ends: HashMap<usize, usize> = HashMap::new();
    let (mut r, mut s) = (0, 0);
    for word in &words {
        r += word.reading.chars().count();
        s += word.surface.chars().count();
        ends.insert(r, s);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut groups = Vec::new();
    let (mut from, mut from_surface, mut at) = (0, 0, 0);
    for (i, clause) in clauses.iter().enumerate() {
        at += clause.reading.chars().count();
        let Some(&end) = ends.get(&at) else {
            continue;
        };
        let corrected: String = chars[from_surface..end].iter().collect();
        let original: String = clauses[from..=i].iter().map(Clause::surface).collect();
        if corrected != original {
            groups.push(Group {
                clauses: from..i + 1,
                corrected,
            });
        }
        from = i + 1;
        from_surface = end;
    }
    Some(groups)
}

/// 補正した文節。候補は、補正・元の変換・ふつうの候補の順。
fn corrected_clause(
    converter: &Converter,
    merged: &[Clause],
    corrected: String,
    whole: bool,
) -> Clause {
    let reading: String = merged.iter().map(|c| c.reading.as_str()).collect();
    let original: String = merged.iter().map(Clause::surface).collect();
    let mut clause = clause_with_first(converter, reading, corrected.clone(), whole);
    clause
        .candidates
        .retain(|c| *c != corrected && *c != original);
    clause.candidates.insert(0, corrected.clone());
    clause.candidates.insert(1, original);
    clause.selected = 0;
    clause.correction = Some(corrected);
    clause
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::mini;
    use crate::userdict::{Pos, UserDictionary, UserWord};
    use std::sync::RwLock;

    fn press(s: &mut Session, key: Key, engine: &Converter) -> Output {
        s.send_key(&KeyEvent::new(key), Some(engine))
    }

    /// `romaji` を打って Space で変換したところ。
    fn converting(engine: &Converter, romaji: &str) -> Session {
        let mut s = Session::new(Arc::new(RomajiTable::builtin()));
        convert(&mut s, engine, romaji);
        s
    }

    fn convert(s: &mut Session, engine: &Converter, romaji: &str) {
        for c in romaji.chars() {
            press(s, Key::Char(c), engine);
        }
        press(s, Key::Space, engine);
    }

    fn text(s: &Session) -> String {
        s.preedit().unwrap().text
    }

    /// 変換して、同じ読みの補正を当てはめる。画面が変わったら、その文字列。
    fn correct(s: &mut Session, engine: &Converter, corrected: &str) -> Option<String> {
        let reading = s.correction_reading()?.to_string();
        s.apply_correction(engine, &reading, corrected)
            .map(|out| out.preedit.unwrap().text)
    }

    #[test]
    fn the_correction_comes_first_and_the_original_stays_second() {
        let engine = mini();
        let mut s = converting(&engine, "kyouto");
        assert_eq!(text(&s), "京都");
        assert_eq!(
            correct(&mut s, &engine, "今日と").as_deref(),
            Some("今日と")
        );
        let (candidates, selected) = s.candidates().unwrap();
        assert_eq!((candidates[1].as_str(), selected), ("京都", 0));
        press(&mut s, Key::Space, &engine);
        assert_eq!(text(&s), "京都");
        let out = press(&mut s, Key::Enter, &engine);
        assert_eq!(out.committed.as_deref(), Some("京都"));
    }

    #[test]
    fn the_same_text_or_text_outside_the_dictionary_changes_nothing() {
        let engine = mini();
        for corrected in ["京都", "狂徒", "", "今日", "きょう都"] {
            let mut s = converting(&engine, "kyouto");
            assert_eq!(correct(&mut s, &engine, corrected), None, "{corrected}");
            assert_eq!(text(&s), "京都");
        }
    }

    #[test]
    fn any_key_after_the_conversion_makes_the_correction_stale() {
        let engine = mini();
        for key in [
            Key::Space,
            Key::Right,
            Key::Enter,
            Key::Escape,
            Key::Char('a'),
        ] {
            let mut s = converting(&engine, "kyouto");
            let reading = s.correction_reading().unwrap().to_string();
            press(&mut s, key, &engine);
            let before = s.preedit();
            assert!(s.apply_correction(&engine, &reading, "今日と").is_none());
            assert_eq!(s.preedit(), before);
        }
        // 別の読みへの補正・確定や取り消しのあとも、使わない
        let mut s = converting(&engine, "kyouto");
        assert!(s.apply_correction(&engine, "きょう", "今日").is_none());
        s.commit();
        assert!(s.correction_reading().is_none());
        let mut s = converting(&engine, "kyouto");
        s.reset();
        assert!(s.correction_reading().is_none());
    }

    #[test]
    fn only_the_changed_clause_is_replaced() {
        let engine = mini();
        let mut s = converting(&engine, "kyouhaiitenkidesune");
        let before = text(&s);
        let (lengths, _) = s.clauses().unwrap();
        assert!(
            before.starts_with("今日は") && lengths.len() >= 2,
            "{before}"
        );
        let corrected = before.replacen("今日は", "きょうは", 1);
        assert_eq!(correct(&mut s, &engine, &corrected), Some(corrected));
        let (after, focus) = s.clauses().unwrap();
        assert_eq!((after[0], focus), (4, 0));
        assert_eq!(after[1..], lengths[1..]);
        assert_eq!(s.candidates().unwrap().0[1], "今日は");
    }

    #[test]
    fn letters_are_not_corrected() {
        let engine = mini();
        let s = converting(&engine, "kyouq");
        assert_eq!(s.correction_reading(), None);
    }

    #[test]
    fn user_words_are_kept() {
        let engine = mini();
        let mut words = UserDictionary::new();
        assert!(words.add(UserWord {
            reading: "きょうと".into(),
            surface: "京都".into(),
            pos: Pos::Noun,
            memo: String::new(),
            day: 1,
        }));
        engine.set_user_dictionary(Arc::new(RwLock::new(words)));
        let mut s = converting(&engine, "kyouto");
        assert_eq!(correct(&mut s, &engine, "今日と"), None);
        assert_eq!(text(&s), "京都");
    }

    #[test]
    fn an_accepted_correction_is_not_learned_but_a_rejected_one_teaches_the_original() {
        let engine = mini();
        let shared: SharedLearning = Arc::new(RwLock::new(Learning::new()));
        let mut s = Session::new(Arc::new(RomajiTable::builtin()));
        s.set_learning(Some(Arc::clone(&shared)));
        convert(&mut s, &engine, "kyouto");
        assert!(correct(&mut s, &engine, "今日と").is_some());
        press(&mut s, Key::Enter, &engine);
        assert_eq!(learning::read(&shared).word_count(), 0);

        // 元の変換を選び直したら、次からは、補正で変えない
        convert(&mut s, &engine, "kyouto");
        assert!(correct(&mut s, &engine, "今日と").is_some());
        press(&mut s, Key::Space, &engine);
        press(&mut s, Key::Enter, &engine);
        convert(&mut s, &engine, "kyouto");
        assert_eq!(correct(&mut s, &engine, "今日と"), None);
        assert_eq!(text(&s), "京都");
    }
}
