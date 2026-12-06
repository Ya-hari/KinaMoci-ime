//! キーの処理の担当(バックエンド)。サーバーにつないでいる間は、サーバーに任せる。つなげないときは、DLL の中の簡単な動きに切り替える。
//!
//! - **Remote**: IME 用パイプでサーバーにつなぎ、キーを送って、結果(確定した文字・入力中の文字)を受け取る。変換はサーバーがする
//! - **Local**: `kinamoci_core::Session` を、変換器なし(`None`)で使う。ローマ字をひらがなにして、Space と Enter で、ひらがなのまま確定する
//!
//! 逃げ道(`docs/ime.md`、`docs/ime-3b-plan.md`):
//! - 時間切れ・切断・読めない応答のとき、**画面に出ているとおりに確定**して(変換中なら、選んでいる候補のまま)、Local に切り替える
//! - つなぎ直しは、入力中でないときだけ。失敗が続くと、間を 5 秒 → 30 秒 → 60 秒と空け、そのあとは、`activate` まで Local のまま
//! - サーバーを起動することは、ここではしない(つなげなければ Local)
//!
//! Windows に依存しないので、偽の通信路で、どの OS でもテストできる。

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kinamoci_core::romaji::RomajiTable;
use kinamoci_core::session::{
    Key, KeyEvent, Modifiers, Notice, Output, Preedit, PreeditState, Session,
};
use kinamoci_ipc::client::ClientError;
use kinamoci_ipc::ime::{self, ImeClient};
use kinamoci_ipc::protocol::PROTOCOL_VERSION;

/// サーバーへの要求 1 回の、待つ時間の上限。打鍵が、これ以上は止まらない。
pub const REQUEST_TIMEOUT: Duration = Duration::from_millis(200);

/// つなぎ直しに失敗したあと、次に試すまでの間(1 回目の失敗のあと、2 回目のあと、3 回目のあと)。4 回目の失敗で、あきらめる。
pub const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// サーバーへのつなぎ方。本物は、名前付きパイプ。テストでは、偽の通信路。
pub trait Connector {
    type Stream: Read + Write;

    /// つなぐ。サーバーが動いていなければ、`Err`。
    fn connect(&mut self) -> io::Result<ImeClient<Self::Stream>>;

    /// いまの時刻(つなぎ直しの間の判断に使う)。
    fn now(&self) -> Instant;

    /// ログに書く(何もしなくてよい)。
    fn log(&self, _message: &str) {}
}

struct Remote<S: Read + Write> {
    client: ImeClient<S>,
    session: u64,
}

/// キーの処理の担当。アプリのスレッドごとに 1 つ。
pub struct Backend<C: Connector> {
    connector: C,
    remote: Option<Remote<C::Stream>>,
    local: Session,
    table: Arc<RomajiTable>,
    app: Option<String>,
    /// 画面に出ている、入力中の文字列(Remote でも Local でも、いまの画面と同じに保つ)
    shown: Option<Preedit>,
    /// 逃げ道に落ちたとき、まだ確定していない文字(次のキー、または `commit` で確定する)
    pending: Option<String>,
    failures: u32,
    retry_at: Option<Instant>,
    gave_up: bool,
}

impl<C: Connector> Backend<C> {
    pub fn new(connector: C, table: Arc<RomajiTable>, app: Option<String>) -> Backend<C> {
        Backend {
            connector,
            remote: None,
            local: Session::new(Arc::clone(&table)),
            table,
            app,
            shown: None,
            pending: None,
            failures: 0,
            retry_at: None,
            gave_up: false,
        }
    }

    /// 使い始め(`Activate`)。つなぎ直しの記録を、すべて消す。つなぐのは、最初の入力のとき。
    pub fn activate(&mut self) {
        self.drop_remote();
        self.local = Session::new(Arc::clone(&self.table));
        self.shown = None;
        self.pending = None;
        self.failures = 0;
        self.retry_at = None;
        self.gave_up = false;
    }

    /// 入力中か(画面に、下線つきの文字が出ているか)。
    pub fn is_composing(&self) -> bool {
        self.shown.is_some() || self.pending.is_some()
    }

    /// サーバーにつながっているか。
    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    /// このキーを、IME が受け取るか。状態は変えない(つなぎ直しは、することがある)。
    ///
    /// 入力中でなく、入力を始めるキーでもないときは、サーバーに聞かない(打鍵のたびの通信を、避ける)。
    pub fn test_key(&mut self, event: &KeyEvent) -> bool {
        if self.pending.is_some() {
            // 逃げ道に落ちたあとの、確定していない文字を、次のキーで確定する
            return true;
        }
        if !self.is_composing() {
            // 入力中でなければ、`local` は、何もない状態。サーバーも同じ決まりなので、ここで答えられる
            if !self.local.test_key(event) {
                return false;
            }
            self.ensure_connected();
        }
        let Some(remote) = self.remote.as_mut() else {
            return self.local.test_key(event);
        };
        let result =
            remote
                .client
                .test_key(remote.session, to_ipc_key(event.key), to_ipc_mods(event));
        match result {
            Ok(eaten) => eaten,
            Err(e) => {
                self.fail_over(&e);
                // 入力中だったなら、次のキー(`send_key`)で、画面のとおりに確定する
                self.pending.is_some() || self.local.test_key(event)
            }
        }
    }

    /// キーを処理して、画面に反映する内容を返す。
    pub fn send_key(&mut self, event: &KeyEvent) -> Output {
        if let Some(text) = self.pending.take() {
            return self.flush_pending(text, event);
        }
        if !self.is_composing() {
            self.ensure_connected();
        }
        let Some(remote) = self.remote.as_mut() else {
            let out = self.local.send_key(event, None);
            return self.apply(out);
        };
        let result =
            remote
                .client
                .send_key(remote.session, to_ipc_key(event.key), to_ipc_mods(event));
        match result {
            Ok(out) => {
                let out = from_ipc_output(out);
                self.apply(out)
            }
            Err(e) => {
                self.fail_over(&e);
                match self.pending.take() {
                    Some(text) => self.flush_pending(text, event),
                    None => {
                        let out = self.local.send_key(event, None);
                        self.apply(out)
                    }
                }
            }
        }
    }

    /// 入力中の文字を、いま画面に出ているとおりに確定する(フォーカスが移るときなど)。
    pub fn commit(&mut self) -> Output {
        if let Some(text) = self.pending.take() {
            self.shown = None;
            return committed(text);
        }
        let Some(remote) = self.remote.as_mut() else {
            let out = self.local.commit();
            return self.apply(out);
        };
        match remote.client.commit(remote.session) {
            Ok(out) => {
                let out = from_ipc_output(out);
                self.apply(out)
            }
            Err(e) => {
                self.fail_over(&e);
                self.pending
                    .take()
                    .map(committed)
                    .unwrap_or_else(|| self.apply(Output::default()))
            }
        }
    }

    /// 入力中の状態を、確定せずに捨てる(アプリが、入力中の文字を、すでに終わらせたとき)。
    pub fn reset(&mut self) {
        self.shown = None;
        self.pending = None;
        self.local.reset();
        if let Some(remote) = self.remote.as_mut()
            && let Err(e) = remote.client.reset(remote.session)
        {
            self.fail_over(&e);
            self.pending = None;
        }
    }

    // ---- 内部 ----------------------------------------------------------------

    fn apply(&mut self, out: Output) -> Output {
        self.shown = out.preedit.clone();
        out
    }

    fn drop_remote(&mut self) {
        // 接続を閉じれば、サーバーは、その接続の Session を片付ける
        self.remote = None;
    }

    /// つながらなくなった。画面に出ている文字を、確定待ちにして、Local に切り替える。
    fn fail_over(&mut self, error: &ClientError) {
        self.connector.log(&format!(
            "server connection lost; using the local mode: {error}"
        ));
        self.drop_remote();
        self.pending = self.shown.take().map(|p| p.text);
        self.local = Session::new(Arc::clone(&self.table));
        self.note_failure();
    }

    fn note_failure(&mut self) {
        self.failures += 1;
        match RETRY_DELAYS.get(self.failures as usize - 1) {
            Some(delay) => self.retry_at = Some(self.connector.now() + *delay),
            None => {
                self.gave_up = true;
                self.retry_at = None;
                self.connector
                    .log("giving up reconnecting until the next activation");
            }
        }
    }

    /// 確定待ちの文字を、確定する。いま来たキーが、文字なら、その文字は、新しい入力として始める
    /// (確定のあとに文字を打つ、ふつうの流れを止めないため)。文字以外のキーは、捨てる(入力中のキーの、ふつうの意味を、再現できないため)。
    fn flush_pending(&mut self, text: String, event: &KeyEvent) -> Output {
        let mut out = committed(text);
        if let Key::Char(c) = event.key
            && !event.modifiers.ctrl
            && !event.modifiers.alt
        {
            let local = self.local.send_key(event, None);
            if local.consumed {
                if let Some(more) = local.committed {
                    out.committed
                        .get_or_insert_with(String::new)
                        .push_str(&more);
                }
                out.preedit = local.preedit;
            } else {
                // 入力を始めない文字(数字など)は、そのまま文字として足す
                out.committed.get_or_insert_with(String::new).push(c);
            }
        }
        self.apply(out)
    }

    /// 入力中でなければ、つなぐ(間の決まりに従う)。
    fn ensure_connected(&mut self) {
        if self.remote.is_some() || self.gave_up {
            return;
        }
        if let Some(at) = self.retry_at
            && self.connector.now() < at
        {
            return;
        }
        match self.try_connect() {
            Ok(remote) => {
                self.remote = Some(remote);
                self.failures = 0;
                self.retry_at = None;
            }
            Err(message) => {
                self.connector
                    .log(&format!("cannot use the server: {message}"));
                self.note_failure();
            }
        }
    }

    fn try_connect(&mut self) -> Result<Remote<C::Stream>, String> {
        let mut client = self.connector.connect().map_err(|e| e.to_string())?;
        let hello = client
            .hello(
                "kinamoci-tsf",
                env!("CARGO_PKG_VERSION"),
                self.app.as_deref(),
            )
            .map_err(|e| e.to_string())?;
        if hello.protocol != PROTOCOL_VERSION {
            return Err(format!(
                "protocol mismatch (server {}, dll {PROTOCOL_VERSION})",
                hello.protocol
            ));
        }
        let session = client.create_session().map_err(|e| e.to_string())?;
        Ok(Remote { client, session })
    }
}

fn committed(text: String) -> Output {
    Output {
        consumed: true,
        committed: Some(text),
        preedit: None,
        notice: None,
    }
}

// ---- 型の変換(core ↔ ipc)-------------------------------------------------------

fn to_ipc_key(key: Key) -> ime::Key {
    match key {
        Key::Char(ch) => ime::Key::Char { ch },
        Key::Space => ime::Key::Space,
        Key::Enter => ime::Key::Enter,
        Key::Backspace => ime::Key::Backspace,
        Key::Delete => ime::Key::Delete,
        Key::Escape => ime::Key::Escape,
        Key::Tab => ime::Key::Tab,
        Key::Left => ime::Key::Left,
        Key::Right => ime::Key::Right,
        Key::Up => ime::Key::Up,
        Key::Down => ime::Key::Down,
        Key::Home => ime::Key::Home,
        Key::End => ime::Key::End,
        Key::PageUp => ime::Key::PageUp,
        Key::PageDown => ime::Key::PageDown,
        Key::Other => ime::Key::Other,
    }
}

fn to_ipc_mods(event: &KeyEvent) -> ime::Modifiers {
    let Modifiers { ctrl, alt, shift } = event.modifiers;
    ime::Modifiers { ctrl, alt, shift }
}

fn from_ipc_output(out: ime::Output) -> Output {
    Output {
        consumed: out.consumed,
        committed: out.committed,
        preedit: out.preedit.map(|p| Preedit {
            text: p.text,
            cursor: p.cursor,
            state: match p.state {
                ime::PreeditState::Input => PreeditState::Input,
                ime::PreeditState::Converting => PreeditState::Converting,
            },
        }),
        notice: match out.notice {
            Some(ime::Notice::EngineNotReady) => Some(Notice::EngineNotReady),
            Some(ime::Notice::Unknown) | None => None,
        },
    }
}

#[cfg(test)]
mod tests;
