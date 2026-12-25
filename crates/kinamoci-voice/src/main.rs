//! kinamoci-voice: マイクの音を文字にするプロセス(実験的)。使うときだけ起動し、使わなくなったら自分で終わる(メモリも戻る)。
//!
//! ```text
//! kinamoci-voice --model <モデルのフォルダ> [--runtime <onnxruntime.dll>] [--idle-secs 60]   # 音声入力
//! kinamoci-voice --list-mics                                                              # マイクの一覧(1 行の JSON)
//! kinamoci-voice --meter [マイクの id]                                                     # 音の大きさ。標準入力が閉じるまで
//! ```
//! `--runtime` を省くと、この実行ファイルの隣の onnxruntime.dll を使う。
//!
//! 音声入力のやり取り(標準入出力。1 行に 1 つの JSON、UTF-8):
//!
//! ```text
//! 頼み: {"cmd":"start","id":1,"mic":null,"clean":true}   mic は一覧の id(null なら Windows の既定)。clean は「えー」や言い直しを省くか
//!       {"cmd":"stop","id":1}                             話し終わり。残りを認識して done を返す
//!       {"cmd":"cancel","id":1}                           捨てる。何も返さない
//! 答え: {"event":"ready"}                                 モデルの読み込みが終わった(その前に start を送ってよい。録音は先に始まる)
//!       {"event":"listening","id":1}                      マイクの音が届き始めた
//!       {"event":"text","id":1,"text":"…","fixed":5}      ここまでの文の全体。前から fixed 文字は、もう変わらない
//!       {"event":"done","id":1,"text":"…","reason":"stop"}  終わり。reason は stop / silence(30 秒、声がない)/ mic(下の error のあと)
//!       {"event":"error","id":1,"code":"mic_blocked","message":"…","settings":"ms-settings:…"}  settings は、開けば直せるときだけ
//! ```
//! モデルを読み込めない・認識に失敗したときは、`"code":"failed"` の error を出して終わる。
//! 標準入力が閉じたら終わる(サーバーが落ちても、残らない)。音と文は、どこにも書かない。通信はしない。

#[cfg(windows)]
mod app {
    use std::io::{BufRead, Write};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::time::{Duration, Instant};

    use kinamoci_voice::dictation::{Dictation, Job};
    use kinamoci_voice::haas::{Cancel, Haas};
    use kinamoci_voice::mic::{self, MicError, Recording};
    use serde_json::{Value, json};
    use windows::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
    };

    type Failure = Box<dyn std::error::Error + Send + Sync>;

    enum Message {
        Line(String),
        Closed,
        Ready,
        Failed(String),
        Sound(u64, Result<Vec<f32>, MicError>),
        /// `text` が `None` なら、打ち切った
        Text {
            id: u64,
            last: bool,
            text: Option<String>,
        },
    }

    /// 認識するスレッドへの頼み。
    struct Order {
        id: u64,
        job: Job,
        cancel: Arc<Cancel>,
    }

    struct Run {
        id: u64,
        dictation: Dictation,
        /// いま頼んでいる認識を、打ち切る合図
        cancel: Arc<Cancel>,
        mic: Option<Recording>,
        heard: bool,
        reason: &'static str,
        shown: (String, usize),
    }

    impl Drop for Run {
        fn drop(&mut self) {
            // 取り消した・新しく始めた。前の認識を待たせない
            self.cancel.cancel();
        }
    }

    fn say(value: &Value) -> std::io::Result<()> {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{value}")?;
        out.flush()
    }

    fn mic_error(id: Option<u64>, e: &MicError) -> Value {
        json!({ "event": "error", "id": id, "code": e.code(), "message": e.to_string(), "settings": e.settings() })
    }

    pub fn main() -> Result<(), Failure> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match args.first().map(String::as_str) {
            Some("--list-mics") => return list_mics(),
            Some("--meter") => return meter(args.get(1).cloned()),
            _ => {}
        }
        let (mut model, mut runtime, mut idle) = (None, None, 60);
        let mut rest = args.into_iter();
        while let Some(flag) = rest.next() {
            let value = rest.next().ok_or_else(|| format!("{flag} の値がない"))?;
            match flag.as_str() {
                "--model" => model = Some(PathBuf::from(value)),
                "--runtime" => runtime = Some(PathBuf::from(value)),
                "--idle-secs" => idle = value.parse()?,
                _ => return Err(format!("知らない引数: {flag}").into()),
            }
        }
        let model = model.ok_or("--model がない")?;
        // DLL は、いつも決まった場所のものを使う(名前だけで探すと、別の場所のものを読むおそれがある)
        let runtime = match runtime {
            Some(path) => std::path::absolute(path)?,
            None => std::env::current_exe()?.with_file_name("onnxruntime.dll"),
        };
        // SAFETY: 自分のプロセスの優先度を変えるだけ。認識の間も、文字を打つほうを先にするため。失敗しても困らない
        let _ = unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };

        let (tell, messages) = channel();
        let jobs = recognizer(runtime, model, tell.clone());
        let lines = tell.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if lines.send(Message::Line(line)).is_err() {
                    return;
                }
            }
            let _ = lines.send(Message::Closed);
        });
        serve(&messages, &tell, &jobs, Duration::from_secs(idle))
    }

    /// 認識するスレッド。最初にモデルを読み込む。
    fn recognizer(runtime: PathBuf, model: PathBuf, tell: Sender<Message>) -> Sender<Order> {
        let (send, orders) = channel::<Order>();
        std::thread::spawn(move || {
            // N100 では 4 がいちばん速かった。それより多い PC では未測定
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
            let work = || -> Result<(), Failure> {
                let mut haas = Haas::load(&runtime, &model, threads)?;
                let _ = tell.send(Message::Ready);
                for Order { id, job, cancel } in orders {
                    let text = haas.transcribe(&job.audio, job.style, &cancel)?;
                    let _ = tell.send(Message::Text {
                        id,
                        last: job.last,
                        text,
                    });
                }
                Ok(())
            };
            if let Err(e) = work() {
                let _ = tell.send(Message::Failed(e.to_string()));
            }
        });
        send
    }

    fn serve(
        messages: &Receiver<Message>,
        tell: &Sender<Message>,
        jobs: &Sender<Order>,
        idle: Duration,
    ) -> Result<(), Failure> {
        let mut run: Option<Run> = None;
        // 読み込みが終わるまでは、数えない(PC が混んでいると、頼みが届く前に時間がたつことがあるため)
        let mut used: Option<Instant> = None;
        loop {
            let message = match messages.recv_timeout(Duration::from_secs(1)) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout)
                    if run.is_none() && used.is_some_and(|t| t.elapsed() >= idle) =>
                {
                    return Ok(());
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            match message {
                Message::Closed => return Ok(()),
                Message::Ready => {
                    used = Some(Instant::now());
                    say(&json!({ "event": "ready" }))?;
                }
                Message::Failed(e) => {
                    say(
                        &json!({ "event": "error", "id": run.as_ref().map(|r| r.id), "code": "failed", "message": e, "settings": null }),
                    )?;
                    return Err(e.into());
                }
                Message::Line(line) => {
                    let v: Value = serde_json::from_str(&line).unwrap_or_default();
                    let Some(id) = v["id"].as_u64() else { continue };
                    match v["cmd"].as_str() {
                        Some("start") => {
                            drop(run.take()); // 前のマイクを、先に止める
                            let tell = tell.clone();
                            let mic = v["mic"].as_str().map(String::from);
                            run = Some(Run {
                                id,
                                dictation: Dictation::new(v["clean"].as_bool().unwrap_or(true)),
                                cancel: Arc::default(),
                                mic: Some(mic::record(mic, move |sound| {
                                    let _ = tell.send(Message::Sound(id, sound));
                                })),
                                heard: false,
                                reason: "stop",
                                shown: (String::new(), 0),
                            });
                        }
                        Some("stop") => {
                            if let Some(run) = run.as_mut().filter(|r| r.id == id) {
                                finish(run, messages, tell);
                            }
                        }
                        Some("cancel") if run.as_ref().is_some_and(|r| r.id == id) => run = None,
                        _ => {}
                    }
                }
                Message::Sound(id, sound) => {
                    let Some(run) = run.as_mut().filter(|r| r.id == id) else {
                        continue;
                    };
                    match sound {
                        Ok(samples) => {
                            if !run.heard {
                                run.heard = true;
                                say(&json!({ "event": "listening", "id": id }))?;
                            }
                            run.dictation.push(&samples);
                            if run.dictation.gave_up() && run.mic.is_some() {
                                run.reason = "silence";
                                run.mic = None;
                                run.dictation.stop();
                            }
                        }
                        Err(e) => {
                            say(&mic_error(Some(id), &e))?;
                            run.reason = "mic";
                            run.mic = None;
                            run.dictation.stop(); // そこまでに話した分は、文にする
                        }
                    }
                }
                Message::Text { id, last, text } => {
                    if let Some(run) = run.as_mut().filter(|r| r.id == id) {
                        match text {
                            Some(text) => run.dictation.finished(last, &text),
                            None => run.dictation.cancelled(),
                        }
                    }
                }
            }
            if let Some(now) = run.as_mut() {
                used = used.map(|_| Instant::now());
                if now.dictation.draft_is_stale() {
                    now.cancel.cancel();
                }
                if let Some(job) = now.dictation.next_job() {
                    now.cancel = Arc::default();
                    let _ = jobs.send(Order {
                        id: now.id,
                        job,
                        cancel: Arc::clone(&now.cancel),
                    });
                }
                let (text, fixed) = now.dictation.text();
                if now.dictation.is_done() {
                    say(
                        &json!({ "event": "done", "id": now.id, "text": text, "reason": now.reason }),
                    )?;
                    run = None;
                } else if now.shown != (text.clone(), fixed) {
                    say(&json!({ "event": "text", "id": now.id, "text": text, "fixed": fixed }))?;
                    now.shown = (text, fixed);
                }
            }
        }
    }

    /// 話し終わり。マイクを止めて、もう届いている音まで入れてから、区切る(最後の言葉を落とさないため)。
    fn finish(run: &mut Run, messages: &Receiver<Message>, tell: &Sender<Message>) {
        run.mic = None; // 止まるまで待つ。このあと、音は増えない
        let waiting: Vec<Message> = messages.try_iter().collect();
        for message in waiting {
            match message {
                Message::Sound(id, Ok(samples)) if id == run.id => run.dictation.push(&samples),
                Message::Sound(..) => {}
                other => {
                    let _ = tell.send(other); // 順番は変わらない(音だけを先に取り出す)
                }
            }
        }
        run.dictation.stop();
    }

    fn list_mics() -> Result<(), Failure> {
        let answer = match mic::list() {
            Ok(mics) => json!({ "mics": mics.iter()
                .map(|m| json!({ "id": m.id, "name": m.name, "default": m.default })).collect::<Vec<_>>() }),
            Err(e) => mic_error(None, &e),
        };
        Ok(say(&answer)?)
    }

    /// 設定画面で、マイクの音の大きさを見せるため。0.1 秒ごとに、0〜1 の大きさを出す。
    fn meter(id: Option<String>) -> Result<(), Failure> {
        let (tell, sounds) = channel();
        let _mic = mic::record(id, move |sound| {
            let _ = tell.send(Some(sound));
        });
        std::thread::spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            std::process::exit(0);
        });
        let (mut peak, mut count) = (0.0f32, 0);
        while let Ok(Some(sound)) = sounds.recv() {
            match sound {
                Ok(samples) => {
                    peak = samples.iter().fold(peak, |p, s| p.max(s.abs()));
                    count += samples.len();
                    if count >= kinamoci_voice::RATE / 10 {
                        say(&json!({ "event": "level", "peak": peak }))?;
                        (peak, count) = (0.0, 0);
                    }
                }
                Err(e) => say(&mic_error(None, &e))?,
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn main() {
    if let Err(e) = app::main() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("kinamoci-voice は、いまは Windows だけで動きます");
    std::process::exit(1);
}
