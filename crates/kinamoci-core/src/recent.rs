//! 直前に確定した語を、しばらくの間だけ出やすくする(語のつながりの統計 4: キャッシュ)。
//!
//! 言語モデルで候補を並べ替えるとき([`crate::rerank`])、語の確率を、直前に確定した語の割合と混ぜる。
//!
//! ```text
//! P(語 | 前の 2 語) = (1 − λ) × 言語モデルの確率 + λ × (直近の語のうち、その語の割合)
//! ```
//!
//! - 覚えるのは、直近 [`Options::window`] 語だけ。古いものから消える。**ファイルには書かない**(入力ごとの `Session` の
//!   メモリの中だけ)
//! - 学習しない場所(パスワード欄など)で確定した語は、覚えない(`Session` が渡さない)
//! - 既定では、ひらがなだけの語(助詞など)と、記号・数字だけの語は覚えない。どの候補にも同じように出る語で、
//!   区切り方だけを変えてしまうため
//!
//! 変換器は、いくつもの入力で共有しているので、覚えた語は変換器には持たせない。`Session` が、キーを処理するあいだだけ
//! [`with_recent`] で渡す(`crate::romaji_word` の打ったキーと同じ形)。

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

/// 混ぜ方。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// 直近の語の割合を、どれだけ混ぜるか(0 なら使わない)
    pub lambda: f64,
    /// 覚えておく語の数
    pub window: usize,
    /// 漢字・カタカナ・英字を含む語だけを覚える
    pub content_only: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            lambda: 0.05,
            window: 200,
            content_only: true,
        }
    }
}

/// 直近に確定した語。
#[derive(Debug, Clone, Default)]
pub struct RecentWords {
    options: Options,
    /// 古い順
    order: VecDeque<(String, String)>,
    /// 表記 → (読み, 回数)
    counts: HashMap<String, Vec<(String, u32)>>,
}

impl RecentWords {
    pub fn new(options: Options) -> RecentWords {
        RecentWords {
            options,
            ..RecentWords::default()
        }
    }

    pub fn options(&self) -> Options {
        self.options
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.counts.clear();
    }

    /// 確定した語(表記と読み)を、前から順に覚える。
    pub fn push<'a>(&mut self, words: impl IntoIterator<Item = (&'a str, &'a str)>) {
        if self.options.window == 0 || self.options.lambda <= 0.0 {
            return;
        }
        for (surface, reading) in words {
            if surface.is_empty() || (self.options.content_only && !is_content(surface)) {
                continue;
            }
            self.order
                .push_back((surface.to_string(), reading.to_string()));
            let list = self.counts.entry(surface.to_string()).or_default();
            match list.iter_mut().find(|(r, _)| r == reading) {
                Some((_, n)) => *n += 1,
                None => list.push((reading.to_string(), 1)),
            }
            while self.order.len() > self.options.window {
                let Some((s, r)) = self.order.pop_front() else {
                    break;
                };
                self.forget_one(&s, &r);
            }
        }
    }

    fn forget_one(&mut self, surface: &str, reading: &str) {
        let Some(list) = self.counts.get_mut(surface) else {
            return;
        };
        if let Some(at) = list.iter().position(|(r, _)| r == reading) {
            list[at].1 -= 1;
            if list[at].1 == 0 {
                list.swap_remove(at);
            }
        }
        if list.is_empty() {
            self.counts.remove(surface);
        }
    }

    /// 直近の語のうち、この語の割合(覚えていなければ 0)。
    pub fn share(&self, surface: &str, reading: &str) -> f64 {
        if self.order.is_empty() {
            return 0.0;
        }
        let count = self
            .counts
            .get(surface)
            .and_then(|list| list.iter().find(|(r, _)| r == reading))
            .map_or(0, |(_, n)| *n);
        f64::from(count) / self.order.len() as f64
    }
}

/// 漢字・カタカナ・英字のどれかを含むか。
fn is_content(surface: &str) -> bool {
    surface
        .chars()
        .any(|c| c.is_alphabetic() && !matches!(c, 'ぁ'..='ゖ' | 'ー'))
}

thread_local! {
    static CURRENT: RefCell<Option<RecentWords>> = const { RefCell::new(None) };
}

/// `recent` を渡して `f` を呼ぶ(そのあいだの並べ替えが、覚えた語を使う)。`f` の中で [`record`] したものは、
/// 終わったあとで `recent` に入っている。
pub fn with_recent<R>(recent: &mut RecentWords, f: impl FnOnce() -> R) -> R {
    struct Restore<'a> {
        recent: &'a mut RecentWords,
        previous: Option<RecentWords>,
    }
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let previous = self.previous.take();
            if let Some(back) = CURRENT.with(|c| std::mem::replace(&mut *c.borrow_mut(), previous))
            {
                *self.recent = back;
            }
        }
    }
    let taken = std::mem::take(recent);
    let previous = CURRENT.with(|c| c.borrow_mut().replace(taken));
    let _restore = Restore { recent, previous };
    f()
}

/// いま渡されている覚えた語に、確定した語を足す(渡されていなければ、何もしない)。
pub fn record<'a>(words: impl IntoIterator<Item = (&'a str, &'a str)>) {
    CURRENT.with(|c| {
        if let Some(recent) = c.borrow_mut().as_mut() {
            recent.push(words);
        }
    });
}

/// いま渡されている覚えた語で、`f` を呼ぶ。渡されていないか、空か、使わない設定なら `None`。
pub(crate) fn with_current<R>(f: impl FnOnce(&RecentWords) -> R) -> Option<R> {
    CURRENT.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|r| !r.is_empty() && r.options.lambda > 0.0)
            .map(f)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_latest_words() {
        let mut recent = RecentWords::new(Options {
            window: 2,
            ..Options::default()
        });
        recent.push([("東京", "とうきょう"), ("は", "は"), ("大阪", "おおさか")]);
        // 助詞は覚えない
        assert_eq!(recent.len(), 2);
        assert_eq!(recent.share("東京", "とうきょう"), 0.5);
        recent.push([("京都", "きょうと")]);
        assert_eq!(recent.share("東京", "とうきょう"), 0.0);
        assert_eq!(recent.share("京都", "きょうと"), 0.5);
        // 読みが違えば、別の語
        assert_eq!(recent.share("京都", "けいと"), 0.0);
    }

    #[test]
    fn words_recorded_inside_come_back_and_nothing_stays_behind() {
        let mut recent = RecentWords::new(Options::default());
        with_recent(&mut recent, || {
            record([("箸", "はし")]);
            assert_eq!(with_current(|r| r.len()), Some(1));
        });
        assert_eq!(recent.len(), 1);
        // 外では、渡されていない
        assert_eq!(with_current(|r| r.len()), None);
        record([("橋", "はし")]);
        assert_eq!(recent.len(), 1);
    }
}
