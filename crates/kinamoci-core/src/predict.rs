//! 予測変換: 打っている読みの続きを、言語モデルの語彙から補う。案は docs/prediction.md。
//!
//! 打った読みを変換して区切り、**末尾の 1〜3 語の始まり**のどこかから、語を 1 つ補う。
//! 並べる順は、「そこまでの文」と「補う語」を合わせた、言語モデルの確率。
//! 言語モデルがないときと、読みの索引([`Converter::prepare_prediction`])ができるまでは、予測は出ない。

use kinamoci_dict::ngram::{BOS, EOS, NgramModel, UNK};

use crate::{Converter, Segment};

/// 予測を出すのに要る、読みの文字数。1 文字では、当たりが低く、引く語が多くて遅い。
pub const MIN_READING: usize = 2;

/// 補う語の始まりを、末尾の何語まで戻って探すか。
const STARTS: usize = 3;

/// 1 つの予測につなげる語は、ここまで(最初の語を含む)。
const MAX_WORDS: usize = 3;

/// 次の語の確率がこれより高ければ、つなげて 1 つの予測にする。
pub const CHAIN: f64 = 0.7;

/// 予測の 1 件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prediction {
    /// 予測を選んだときの、全体の読み(打った読みを含み、それより長い)
    pub reading: String,
    /// 予測で置き換え始める位置(打った読みの中の、バイト)
    pub start: usize,
    /// `start` より前の表記(変換した結果)
    pub head: String,
    /// `start` からの表記(予測した語)
    pub word: String,
}

impl Prediction {
    /// 確定する文字列。
    pub fn text(&self) -> String {
        format!("{}{}", self.head, self.word)
    }
}

/// 順位を決める前の候補。
struct Candidate<'a> {
    /// 常用対数の確率(大きいほど上)
    score: f64,
    /// 区切りの何番目から置き換えるか
    segment: usize,
    word: &'a str,
    reading: &'a str,
    id: u32,
}

fn log_prob(model: &NgramModel, u: u32, v: u32, w: u32) -> f64 {
    let mut p = model.prob(u, v, w);
    if w == UNK {
        p /= model.unk_types() as f64;
    }
    p.max(1e-20).log10()
}

/// `ids` の `at` 番目の直前の 2 語。
fn context(ids: &[u32], at: usize) -> (u32, u32) {
    let before = |n: usize| at.checked_sub(n).map_or(BOS, |i| ids[i]);
    (before(2), before(1))
}

impl Converter {
    /// 予測に使う、読みの索引を作る。時間がかかるので、打鍵の処理の外で呼ぶ。言語モデルがなければ、何もしない。
    pub fn prepare_prediction(&self) {
        if let Some((model, _)) = self.language_model.get() {
            model.prepare_reading_index();
        }
    }

    /// 予測を出せるか(読みの索引ができているか)。
    pub fn prediction_ready(&self) -> bool {
        self.language_model
            .get()
            .is_some_and(|(model, _)| model.reading_index_ready())
    }

    /// 言語モデルが付いているか。
    pub fn has_language_model(&self) -> bool {
        self.language_model.get().is_some()
    }
}

/// `reading`(打った、かなの読み)の続きの予測を、多くて `limit` 件返す。
///
/// `chain` より高い確率で次の語が決まるときは、つなげて 1 件にする(1.0 以上なら、つなげない)。
pub fn predict(converter: &Converter, reading: &str, limit: usize, chain: f64) -> Vec<Prediction> {
    let Some((model, _)) = converter.language_model.get() else {
        return Vec::new();
    };
    if limit == 0 || reading.chars().count() < MIN_READING || !model.reading_index_ready() {
        return Vec::new();
    }
    let segments: Vec<Segment> = converter.best(reading).segments;
    let ids: Vec<u32> = segments
        .iter()
        .map(|s| model.word_id(&s.surface, &s.reading))
        .collect();
    // 区切りの手前までの文の確率
    let mut before = vec![0.0];
    for (i, &id) in ids.iter().enumerate() {
        let (u, v) = context(&ids, i);
        before.push(before[i] + log_prob(model, u, v, id));
    }
    let offsets: Vec<usize> = segments
        .iter()
        .scan(0, |at, s| {
            let start = *at;
            *at += s.reading.len();
            Some(start)
        })
        .collect();

    let mut candidates: Vec<Candidate> = Vec::new();
    for segment in segments.len().saturating_sub(STARTS)..segments.len() {
        let prefix = &reading[offsets[segment]..];
        if prefix.chars().count() < MIN_READING {
            continue;
        }
        let (u, v) = context(&ids, segment);
        candidates.extend(
            model
                .words_with_reading_prefix(prefix)
                .filter(|w| w.reading != prefix)
                .map(|w| Candidate {
                    score: before[segment] + log_prob(model, u, v, w.id),
                    segment,
                    word: w.surface,
                    reading: w.reading,
                    id: w.id,
                }),
        );
    }
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));

    let mut out: Vec<Prediction> = Vec::new();
    let mut texts: Vec<String> = Vec::new();
    for c in candidates {
        let head: String = segments[..c.segment]
            .iter()
            .map(|s| s.surface.as_str())
            .collect();
        let text = format!("{head}{}", c.word);
        if texts.contains(&text) {
            continue;
        }
        texts.push(text);
        let start = offsets[c.segment];
        let mut prediction = Prediction {
            reading: format!("{}{}", &reading[..start], c.reading),
            start,
            head,
            word: c.word.to_string(),
        };
        let (_, v) = context(&ids, c.segment);
        extend(model, (v, c.id), chain, &mut prediction);
        out.push(prediction);
        if out.len() == limit {
            break;
        }
    }
    out
}

/// 次の語がほぼ決まるなら、つなげる。次の語は、2-gram でいちばん多いものを選んで、3-gram の確率で確かめる
/// (後ろに続く語が何十万もある語があるので、全部の確率は計算しない)。
fn extend(model: &NgramModel, mut last: (u32, u32), chain: f64, prediction: &mut Prediction) {
    if chain >= 1.0 {
        return;
    }
    for _ in 1..MAX_WORDS {
        let (u, v) = last;
        let best = model
            .successors(v)
            .filter(|&(w, _)| w != UNK && w != BOS && w != EOS)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((w, _)) = best else {
            return;
        };
        let Some(word) = model.word(w).filter(|_| model.prob(u, v, w) > chain) else {
            return;
        };
        prediction.word.push_str(word.surface);
        prediction.reading.push_str(word.reading);
        last = (v, w);
    }
}

#[cfg(test)]
mod tests {
    use kinamoci_dict::ngram::{NgramBuilder, vocab_key};

    use super::*;
    use crate::testutil;

    /// 「天気」と「天ぷら」を知っていて、「天気」のあとに「予報」が続く言語モデルを付けた変換器。
    fn converter() -> Converter {
        let words = [
            ("天気", "てんき"),
            ("天ぷら", "てんぷら"),
            ("予報", "よほう"),
        ];
        let mut vocab = ["<unk>", "<s>", "</s>"].map(String::from).to_vec();
        vocab.extend(words.iter().map(|(s, r)| vocab_key(s, r)));
        let mut builder = NgramBuilder::new(vocab).unwrap();
        for (id, p1) in [(3, 0.3), (4, 0.1), (5, 0.05)] {
            builder.set_unigram(id, p1, 0.1);
        }
        builder.add_bigram(3, 5, 0.9);
        let model = NgramModel::from_bytes(builder.build().unwrap()).unwrap();
        let converter = testutil::mini();
        assert!(converter.attach_language_model(model, 0.5));
        converter.prepare_prediction();
        converter
    }

    fn words(predictions: &[Prediction]) -> Vec<&str> {
        predictions.iter().map(|p| p.word.as_str()).collect()
    }

    #[test]
    fn completes_the_reading_in_order_of_probability() {
        let converter = converter();
        let found = predict(&converter, "てん", 3, 1.0);
        assert_eq!(words(&found), ["天気", "天ぷら"]);
        assert_eq!(found[0].reading, "てんき");
        assert_eq!(found[0].start, 0);
        assert_eq!(predict(&converter, "てん", 1, 1.0).len(), 1);
    }

    #[test]
    fn keeps_the_converted_head() {
        let converter = converter();
        let reading = "きょうはてん";
        let found = predict(&converter, reading, 3, 1.0);
        let first = &found[0];
        assert_eq!(first.word, "天気");
        assert_eq!(&reading[first.start..], "てん");
        assert_eq!(first.head, converter.best("きょうは").text());
        assert_eq!(first.reading, "きょうはてんき");
    }

    #[test]
    fn chains_a_nearly_certain_next_word() {
        let converter = converter();
        let found = predict(&converter, "てん", 3, 0.5);
        assert_eq!(words(&found), ["天気予報", "天ぷら"]);
        assert_eq!(found[0].reading, "てんきよほう");
    }

    #[test]
    fn nothing_for_one_character_or_without_a_model() {
        let converter = converter();
        assert!(predict(&converter, "て", 3, 1.0).is_empty());
        assert!(predict(&converter, "てんき", 3, 1.0).is_empty());
        assert!(predict(&testutil::mini(), "てん", 3, 1.0).is_empty());
    }
}
