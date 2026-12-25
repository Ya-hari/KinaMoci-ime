//! 1 つの Session の音声入力: 出している文と、キーを押したときの動き(`docs/voice-input.md`)。

use kinamoci_ipc::ime::{self, Key, KeyParams};

use crate::voice::{FIRST_POLL_MS, POLL_MS, Stage, Ticket};

const CONFIRM: &str = "Enter で確定、Esc で取り消し";
const NOTHING_HEARD: &str = "声が聞こえませんでした";

/// 音声入力の途中(文が確定していない間も含む)。
pub struct Dictation {
    /// `None` なら、聞くのも認識も終わって、確定を待っている
    ticket: Option<Ticket>,
    text: String,
    message: String,
    /// 話している途中に Enter を押した。残りが文になったら、確定する
    commit_when_done: bool,
    /// 聞いていて、最初の文字を待っている
    awaiting_text: bool,
}

/// [`Dictation::press`] の結果。
#[derive(Debug, PartialEq, Eq)]
pub enum Press {
    /// 続ける
    Keep,
    /// 終わる。`Some` なら、その文で確定する
    End(Option<String>),
    /// この文で確定して終わり、もう一度始める
    Restart(String),
    /// この文(空のことがある)で確定して終わり、キーは、ふつうの入力として扱う
    PassOn(String),
}

impl Dictation {
    pub fn new(ticket: Ticket) -> Dictation {
        Dictation {
            ticket: Some(ticket),
            text: String::new(),
            message: String::new(),
            commit_when_done: false,
            awaiting_text: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// DLL に送る様子。
    pub fn voice(&self) -> ime::Voice {
        ime::Voice {
            message: self.message.clone(),
            active: true,
            poll_after_ms: self.ticket.is_some().then_some(if self.awaiting_text {
                FIRST_POLL_MS
            } else {
                POLL_MS
            }),
        }
    }

    /// 認識の様子を取り込む。
    pub fn update(&mut self) {
        let Some(ticket) = &self.ticket else { return };
        let view = ticket.view();
        self.text = view.text;
        // モデルの読み込みが終わるまでは、文字は出ないので、急がない
        self.awaiting_text = view.stage == Stage::Listening && view.ready && self.text.is_empty();
        self.message = match view.stage {
            Stage::Preparing => "準備中です",
            Stage::Listening if !view.ready => "聞いています(文字が出るまで、少しかかります)",
            Stage::Listening => "聞いています",
            Stage::Finishing => "文字にしています",
            Stage::Done => match &view.problem {
                Some(problem) => problem,
                None if self.text.is_empty() => NOTHING_HEARD,
                None => CONFIRM,
            },
        }
        .to_string();
        if view.stage == Stage::Done {
            self.ticket = None;
            // うまくいかなかったときは、理由を見てもらってから、使う人が確定する
            self.commit_when_done &= view.problem.is_none();
        }
    }

    /// 終わっているなら、その終わり方。文がなければ `End(None)`、Enter を押してあれば `End(Some(文))`。
    pub fn settled(&self) -> Option<Press> {
        if self.ticket.is_some() {
            None
        } else if self.text.is_empty() {
            Some(Press::End(None))
        } else {
            self.commit_when_done
                .then(|| Press::End(Some(self.text.clone())))
        }
    }

    /// 話し終わりにする。
    pub fn stop(&self) {
        if let Some(ticket) = &self.ticket {
            ticket.stop();
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// このキーを受け取るか。まだ文が出ていない間は、音声入力に関わらないキー(矢印やショートカット)を、アプリに渡す。
    pub fn eats(&self, params: &KeyParams, calls: bool) -> bool {
        let plain = !params.modifiers.ctrl && !params.modifiers.alt;
        calls
            || !self.text.is_empty()
            || (plain
                && matches!(
                    params.key,
                    Key::Char { .. } | Key::Space | Key::Enter | Key::Escape | Key::ToggleMode
                ))
    }

    /// 受け取ったキーを処理する。`calls` は、音声入力を呼び出すキーか。
    pub fn press(&mut self, params: &KeyParams, calls: bool) -> Press {
        let text = || Some(self.text.clone()).filter(|t| !t.is_empty());
        if calls {
            return match (&self.ticket, text()) {
                (Some(ticket), _) => {
                    ticket.stop();
                    Press::Keep
                }
                (None, Some(text)) => Press::Restart(text),
                (None, None) => Press::End(None),
            };
        }
        let plain = !params.modifiers.ctrl && !params.modifiers.alt;
        match params.key {
            Key::Enter => match &self.ticket {
                // 1 回目: 話し終わりにして、最後の言葉まで文にしてから確定する。2 回目: 待たずに確定する
                Some(ticket) if !self.commit_when_done => {
                    ticket.stop();
                    self.commit_when_done = true;
                    Press::Keep
                }
                _ => Press::End(text()),
            },
            Key::Escape => Press::End(None),
            Key::Backspace => {
                // 直し始めたので、続きは聞かない
                self.ticket = None;
                self.commit_when_done = false;
                self.message = CONFIRM.to_string();
                self.text.pop();
                if self.text.is_empty() {
                    Press::End(None)
                } else {
                    Press::Keep
                }
            }
            Key::ToggleMode => Press::PassOn(self.text.clone()),
            Key::Char { .. } if plain => Press::PassOn(self.text.clone()),
            _ => Press::Keep,
        }
    }
}

/// 音声入力の文 `text` を確定してから `key` を処理した答え `out` を、1 つにまとめる。
/// キーは受け取ると答えてあるので、入力を始めない文字(数字など)は、確定に足す。
pub fn join(text: String, key: Key, out: &mut ime::Output) {
    let mut all = text;
    all.push_str(out.committed.as_deref().unwrap_or_default());
    if !out.consumed
        && let Key::Char { ch } = key
    {
        all.push(ch);
    }
    out.committed = Some(all).filter(|t| !t.is_empty());
    out.consumed = true;
}
