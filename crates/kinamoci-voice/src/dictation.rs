//! 1 回の音声入力の進み方。
//!
//! 届いた音を、話の切れ目で区切る。話している間は、くり返し認識して下書きにし、区切ったら、その区間を確定する。
//! 最初の下書きは早く出し、文字が出たら、1 秒ごとに認識し直す。下書きは、確定する文に影響しない(確定は、区間の全体を認識し直す)。
//! 認識は呼ぶ側が行う([`Dictation::next_job`] で頼みをもらい、[`Dictation::finished`] で答えを返す)。頼みは一度に 1 つだけ。

use std::collections::VecDeque;

use crate::RATE;
use crate::haas::Style;

const FRAME: usize = RATE / 50; // 20 ミリ秒ごとに、声があるかを見る
/// 話し始めてから、最初の下書きを頼むまで。Haas は、これより短い声からは、ほとんど文字を出さない。
const FIRST_DRAFT: usize = RATE * 3 / 10;
/// 下書きにまだ文字が出ないときに、頼み直す間隔。
const RETRY_DRAFT: usize = RATE * 6 / 100;
/// 文字が出たあと、新しい音がこれだけたまったら、下書きを作り直す。
const DRAFT_EVERY: usize = RATE;
/// 声の前と後ろに残す、静かな所。
const MARGIN: usize = RATE * 3 / 10;
/// 下書きに渡す、声の前の静かな所。短いほど、早く文字が出る。
const DRAFT_LEAD: usize = RATE * 2 / 10;
/// ひと区切りにする静けさ。区間が短いうちは、言葉を探している間かもしれないので、長めに待つ。
const PAUSE: usize = RATE * 8 / 10;
const LONG_PAUSE: usize = RATE * 2;
const PAUSE_IS_ENOUGH_FROM: usize = RATE * 6;
/// 切れ目がなくても、ここで区切る。最後の 3 秒の中で、いちばん静かな所で切る。
const MAX_SEGMENT: usize = RATE * 15;
const SEARCH: usize = RATE * 3;
/// 声とみなすのに要るフレームの数(0.1 秒)。マウスのクリックなどを、声と間違えないため。
const MIN_SPEECH_FRAMES: usize = 5;
/// これだけ声がなければ、終わったとみなす(マイクを開けたままにしない)。
const GIVE_UP: usize = RATE * 30;

/// 認識の頼み。
pub struct Job {
    pub audio: Vec<f32>,
    pub style: Style,
    pub last: bool,
}

/// 声があるかの見分け。周りの音の大きさに合わせて、境目を動かす。
struct Voice {
    noise: f32,
}

impl Voice {
    const FLOOR: f32 = 0.001;
    const CEILING: f32 = 0.01;

    fn hears(&mut self, frame: &[f32]) -> bool {
        let level = rms(frame);
        let speech = level > (self.noise * 3.0).max(0.004);
        self.noise = level
            .min(self.noise * 1.003)
            .clamp(Self::FLOOR, Self::CEILING);
        speech
    }
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

pub struct Dictation {
    clean: bool,
    voice: Voice,
    /// いまの区間の音
    audio: Vec<f32>,
    /// `audio` のうち、声があるかを見終わった所
    seen: usize,
    speech_frames: usize,
    /// 最初に声があった所
    speech_start: usize,
    /// 最後に声があった所の終わり
    speech_end: usize,
    /// 前に下書きを頼んだときの、`audio` の長さ(まだなら 0)
    drafted: usize,
    /// 声がないまま続いている長さ
    quiet: usize,
    /// 区切り終わって、認識を待っている区間
    closed: VecDeque<Vec<f32>>,
    /// いま頼んでいるもの(その `last`)
    asked: Option<bool>,
    stopped: bool,
    fixed: String,
    draft: String,
}

impl Dictation {
    /// `clean` は、「えー」や言い直しを省くか。
    pub fn new(clean: bool) -> Self {
        Self {
            clean,
            voice: Voice {
                noise: Voice::FLOOR,
            },
            audio: Vec::new(),
            seen: 0,
            speech_frames: 0,
            speech_start: 0,
            speech_end: 0,
            drafted: 0,
            quiet: 0,
            closed: VecDeque::new(),
            asked: None,
            stopped: false,
            fixed: String::new(),
            draft: String::new(),
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        if self.stopped {
            return;
        }
        self.audio.extend_from_slice(samples);
        while self.seen + FRAME <= self.audio.len() {
            let speech = self.voice.hears(&self.audio[self.seen..self.seen + FRAME]);
            self.seen += FRAME;
            if speech {
                if self.speech_frames == 0 {
                    self.speech_start = self.seen - FRAME;
                }
                self.speech_frames += 1;
                self.speech_end = self.seen;
                self.quiet = 0;
            } else {
                self.quiet += FRAME;
            }
            self.maybe_close();
        }
    }

    fn has_speech(&self) -> bool {
        self.speech_frames >= MIN_SPEECH_FRAMES
    }

    fn maybe_close(&mut self) {
        let pause = self.seen - self.speech_end;
        if !self.has_speech() {
            // まだ話し始めていない。直前の少しだけを残す
            if pause >= PAUSE {
                self.start_segment_at(self.seen - MARGIN);
            }
        } else if pause >= LONG_PAUSE || (pause >= PAUSE && self.speech_end >= PAUSE_IS_ENOUGH_FROM)
        {
            self.close_at(self.seen);
        } else if self.seen >= MAX_SEGMENT {
            self.close_at(quietest(&self.audio[..self.seen]));
        }
    }

    /// `at` より前を捨てて、そこから新しい区間を始める。
    fn start_segment_at(&mut self, at: usize) {
        self.audio.drain(..at);
        self.seen = self.audio.len().min(self.seen - at);
        self.speech_frames = 0;
        self.speech_start = 0;
        self.speech_end = 0;
        self.drafted = 0;
    }

    fn close_at(&mut self, at: usize) {
        let end = at.min(self.speech_end + MARGIN);
        self.closed.push_back(self.audio[..end].to_vec());
        let spoken_after = self.speech_end > at;
        let quiet_from = at
            .max(self.speech_end)
            .min(self.seen - (self.seen - at).min(MARGIN));
        self.start_segment_at(if spoken_after { at } else { quiet_from });
        if spoken_after {
            // 切った所のあとの音も、話の続き
            self.speech_frames = MIN_SPEECH_FRAMES;
            self.speech_end = self.seen;
        }
    }

    /// 話し終わり。残りを認識したら終わる。
    pub fn stop(&mut self) {
        if !self.stopped {
            if self.has_speech() {
                self.close_at(self.seen);
            }
            self.stopped = true;
        }
    }

    /// 長いこと声がない。
    pub fn gave_up(&self) -> bool {
        self.quiet >= GIVE_UP
    }

    /// 全部の認識が終わった。
    pub fn is_done(&self) -> bool {
        self.stopped && self.asked.is_none() && self.closed.is_empty()
    }

    /// 新しい下書きを頼むころか。
    fn draft_is_due(&self) -> bool {
        let at = if self.drafted == 0 {
            self.speech_start + FIRST_DRAFT
        } else if self.draft.is_empty() {
            self.drafted + RETRY_DRAFT
        } else {
            self.drafted + DRAFT_EVERY
        };
        !self.stopped && self.has_speech() && self.seen >= at
    }

    /// いま頼んでいる下書きは、もう要らない(区間が終わって、確定の認識が待っている)。打ち切ってよい。
    pub fn draft_is_stale(&self) -> bool {
        self.asked == Some(false) && !self.closed.is_empty()
    }

    /// 次に認識する音。いま頼んでいるものがあれば、なし。
    pub fn next_job(&mut self) -> Option<Job> {
        if self.asked.is_some() {
            return None;
        }
        let job = if let Some(audio) = self.closed.pop_front() {
            let style = if self.clean {
                Style::Clean
            } else {
                Style::Verbatim
            };
            Job {
                audio,
                style,
                last: true,
            }
        } else if self.draft_is_due() {
            self.drafted = self.seen;
            // 下書きでは省かない。話している途中に、出した文字が大きく変わるのを避けるため
            let from = self.speech_start.saturating_sub(DRAFT_LEAD);
            let audio = self.audio[from..self.seen].to_vec();
            Job {
                audio,
                style: Style::Verbatim,
                last: false,
            }
        } else {
            return None;
        };
        self.asked = Some(job.last);
        Some(job)
    }

    /// 頼みを打ち切った。見せている下書きは、そのまま残す。
    pub fn cancelled(&mut self) {
        self.asked = None;
    }

    /// 認識が終わった。`last` は、頼みの `last`。
    pub fn finished(&mut self, last: bool, text: &str) {
        self.asked = None;
        if last {
            join(&mut self.fixed, text);
            self.draft.clear();
        } else {
            self.draft = text.to_string();
        }
    }

    /// 見せる文の全体と、そのうち、もう変わらない所の文字の数。
    pub fn text(&self) -> (String, usize) {
        let mut text = self.fixed.clone();
        join(&mut text, &self.draft);
        (text, self.fixed.chars().count())
    }
}

/// 区間どうしをつなぐ。英単語が続くときだけ、間を空ける。
fn join(text: &mut String, next: &str) {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    if word(text.chars().last()) && word(next.chars().next()) {
        text.push(' ');
    }
    text.push_str(next);
}

/// 終わりの 3 秒の中で、いちばん静かな 0.1 秒の真ん中。
fn quietest(audio: &[f32]) -> usize {
    let window = RATE / 10;
    let from = audio.len().saturating_sub(SEARCH);
    (from..=audio.len().saturating_sub(window))
        .step_by(FRAME)
        .min_by(|a, b| rms(&audio[*a..a + window]).total_cmp(&rms(&audio[*b..b + window])))
        .map_or(audio.len(), |a| a + window / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize)
            .map(|i| (i as f32 * 0.1).sin() * 0.1)
            .collect()
    }
    fn silence(seconds: f32) -> Vec<f32> {
        vec![0.0; (seconds * RATE as f32) as usize]
    }
    fn seconds(job: &Job) -> f32 {
        job.audio.len() as f32 / RATE as f32
    }

    #[test]
    fn drafts_then_a_final() {
        let mut d = Dictation::new(true);
        d.push(&silence(2.0));
        assert!(d.next_job().is_none(), "話す前は頼まない");
        d.push(&voice(1.2));
        let job = d.next_job().unwrap();
        assert!(!job.last && job.style == Style::Verbatim);
        assert!(
            (1.35..1.45).contains(&seconds(&job)),
            "話す前の静けさは、少しだけ残す: {}",
            seconds(&job)
        );
        assert!(d.next_job().is_none(), "一度に 1 つだけ");
        d.finished(false, "えーと今日");
        assert_eq!(d.text(), ("えーと今日".to_string(), 0));
        assert!(d.next_job().is_none(), "新しい音がたまるまで待つ");
        d.push(&voice(1.0));
        d.finished(false, "");
        assert!(d.next_job().is_some());
        d.stop();
        assert!(!d.is_done());
        d.finished(false, "えーと今日は");
        let job = d.next_job().unwrap();
        assert!(job.last && job.style == Style::Clean);
        d.finished(true, "今日は");
        assert_eq!(d.text(), ("今日は".to_string(), 3));
        assert!(d.is_done());
    }

    #[test]
    fn the_first_draft_comes_early_and_retries_until_it_has_text() {
        let mut d = Dictation::new(true);
        d.push(&silence(0.5));
        d.push(&voice(0.28));
        assert!(d.next_job().is_none(), "短すぎる声では、文字が出ない");
        d.push(&voice(0.02));
        let job = d.next_job().unwrap();
        assert!((0.49..0.51).contains(&seconds(&job)), "{}", seconds(&job));
        d.finished(false, "");
        d.push(&voice(0.04));
        assert!(d.next_job().is_none());
        d.push(&voice(0.02));
        assert!(d.next_job().is_some(), "文字が出るまでは、すぐに頼み直す");
        d.finished(false, "今");
        d.push(&voice(0.9));
        assert!(d.next_job().is_none(), "文字が出たら、1 秒ごと");
        d.push(&voice(0.1));
        assert!(d.next_job().is_some());
    }

    #[test]
    fn a_draft_is_dropped_when_the_talk_ends() {
        let mut d = Dictation::new(true);
        d.push(&voice(1.0));
        assert!(!d.next_job().unwrap().last);
        d.finished(false, "今日");
        d.push(&voice(1.0));
        assert!(!d.next_job().unwrap().last && !d.draft_is_stale());
        d.stop();
        assert!(d.draft_is_stale());
        d.cancelled();
        assert!(!d.is_done());
        assert_eq!(d.text().0, "今日", "出ている文字は、消さない");
        assert!(d.next_job().unwrap().last && !d.draft_is_stale());
        d.finished(true, "今日は");
        assert!(d.is_done());
    }

    #[test]
    fn a_long_talk_is_cut_at_pauses() {
        let mut d = Dictation::new(false);
        d.push(&voice(7.0));
        d.push(&silence(1.0));
        d.push(&voice(1.0));
        let job = d.next_job().unwrap();
        assert!(job.last && job.style == Style::Verbatim);
        assert!((7.0..7.4).contains(&seconds(&job)), "{}", seconds(&job));
        d.finished(true, "一つ目。");
        let job = d.next_job().unwrap();
        assert!(!job.last && seconds(&job) < 1.7, "{}", seconds(&job));
        d.finished(false, "二つ");
        assert_eq!(d.text(), ("一つ目。二つ".to_string(), 4));
    }

    #[test]
    fn a_short_pause_does_not_cut_a_short_talk() {
        let mut d = Dictation::new(true);
        d.push(&voice(1.0));
        d.push(&silence(1.5));
        d.push(&voice(1.0));
        d.stop();
        let job = d.next_job().unwrap();
        assert!(job.last && seconds(&job) > 3.4);
        d.finished(true, "あ");
        assert!(d.is_done());
    }

    #[test]
    fn talk_without_pauses_loses_nothing() {
        let mut d = Dictation::new(true);
        for _ in 0..40 {
            d.push(&voice(1.0));
        }
        d.stop();
        let mut total = 0.0;
        while let Some(job) = d.next_job() {
            assert!(job.last && seconds(&job) <= 15.0);
            total += seconds(&job);
            d.finished(true, "あ");
        }
        assert!((39.9..=40.0).contains(&total), "{total}");
        assert!(d.is_done());
    }

    #[test]
    fn silence_and_clicks_are_not_speech() {
        let mut d = Dictation::new(true);
        for _ in 0..29 {
            d.push(&silence(1.0));
        }
        d.push(&voice(0.04));
        assert!(!d.gave_up());
        for _ in 0..30 {
            d.push(&silence(1.0));
        }
        assert!(d.gave_up());
        assert!(d.audio.len() <= RATE, "音をため続けない");
        d.stop();
        assert!(d.next_job().is_none() && d.is_done());
        assert_eq!(d.text(), (String::new(), 0));
    }

    #[test]
    fn english_words_keep_a_space_between_segments() {
        let mut text = "use Rust".to_string();
        join(&mut text, "now です");
        join(&mut text, "はい");
        assert_eq!(text, "use Rust now ですはい");
    }
}
