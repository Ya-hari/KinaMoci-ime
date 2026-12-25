//! 音声入力のページ(`voice_page.rs`)が使う、画面に依存しない処理。モデルの置き場所と、`kinamoci-voice` に聞くマイクのこと。
//!
//! マイクを開くのは [`Meter`] だけ(「確かめる」を押したとき)。一覧を読むだけなら、マイクは開かない。

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};

use kinamoci_update::{ModelError, VerifyError};
use serde_json::Value;

/// Windows の設定の「マイク」のページ。開くのは、この決まった場所だけ
const MIC_SETTINGS: &str = "ms-settings:privacy-microphone";

/// 音声入力のプログラム。この版に入っているときだけ(サーバーと同じく、自分の隣を見る)。
pub fn program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let program = exe.with_file_name(format!("kinamoci-voice{}", std::env::consts::EXE_SUFFIX));
    (program.is_file() && exe.with_file_name("onnxruntime.dll").is_file()).then_some(program)
}

/// マイク 1 つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mic {
    pub id: String,
    pub name: String,
}

/// マイクを使えない理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    /// Windows の設定の「マイク」のページで直せるか
    pub in_windows_settings: bool,
}

impl Problem {
    fn new(message: impl Into<String>) -> Problem {
        Problem {
            message: message.into(),
            in_windows_settings: false,
        }
    }

    /// `kinamoci-voice` の `error` の行から読む。
    fn from_event(event: &Value) -> Problem {
        Problem {
            message: event["message"]
                .as_str()
                .unwrap_or("マイクを使えません")
                .into(),
            in_windows_settings: event["settings"] == MIC_SETTINGS,
        }
    }
}

/// Windows の設定の「マイク」のページを開く。
pub fn open_mic_settings() {
    let _ = Command::new("explorer.exe").arg(MIC_SETTINGS).spawn();
}

fn command(args: &[&str]) -> Result<Command, Problem> {
    let program =
        program().ok_or_else(|| Problem::new("音声入力のプログラムが、この版に入っていません"))?;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(command)
}

/// つながっているマイクの一覧(マイクは開かない)。
pub fn list_mics() -> Result<Vec<Mic>, Problem> {
    let output = command(&["--list-mics"])?
        .output()
        .map_err(|e| Problem::new(format!("マイクの一覧を読めませんでした: {e}")))?;
    parse_mics(&String::from_utf8_lossy(&output.stdout))
}

fn parse_mics(line: &str) -> Result<Vec<Mic>, Problem> {
    let answer: Value = serde_json::from_str(line.trim())
        .map_err(|_| Problem::new("マイクの一覧を読めませんでした"))?;
    let Some(mics) = answer["mics"].as_array() else {
        return Err(Problem::from_event(&answer));
    };
    Ok(mics
        .iter()
        .filter_map(|m| {
            Some(Mic {
                id: m["id"].as_str()?.into(),
                name: m["name"].as_str()?.into(),
            })
        })
        .collect())
}

/// 音の大きさ(0〜1)か、マイクを使えない理由。
pub type Sound = Result<f32, Problem>;

fn parse_sound(line: &str) -> Option<Sound> {
    let event: Value = serde_json::from_str(line).ok()?;
    match event["event"].as_str()? {
        "level" => Some(Ok(level(event["peak"].as_f64()? as f32))),
        "error" => Some(Err(Problem::from_event(&event))),
        _ => None,
    }
}

/// 音の波の高さ(0〜1)を、棒の長さ(0〜1)にする。耳の感じ方に近い、-60〜0 dB の目盛り。
fn level(peak: f32) -> f32 {
    (1. + 20. * peak.max(1e-6).log10() / 60.).clamp(0., 1.)
}

/// 音の大きさを測っているプロセス。捨てると、マイクも止まる。
pub struct Meter {
    child: Child,
    /// 閉じると、プロセスが自分で終わる(設定画面が落ちたときも)
    _stdin: Option<ChildStdin>,
}

impl Drop for Meter {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Meter {
    /// マイクを開いて、測り始める。`mic` がなければ、Windows の既定。0.1 秒ごとに `tell` が呼ばれる。
    pub fn start(
        mic: Option<&str>,
        mut tell: impl FnMut(Sound) + Send + 'static,
    ) -> Result<Meter, Problem> {
        let args: Vec<&str> = std::iter::once("--meter").chain(mic).collect();
        let mut child = command(&args)?
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| Problem::new(format!("マイクを確かめられませんでした: {e}")))?;
        let stdin = child.stdin.take();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some(sound) = parse_sound(&line) {
                        tell(sound);
                    }
                }
            });
        }
        Ok(Meter {
            child,
            _stdin: stdin,
        })
    }
}

/// モデルを置けなかった・消せなかったわけを、画面の文にする。やめたときは `None`。
pub fn failure(error: &ModelError) -> Option<String> {
    Some(match error {
        ModelError::Cancelled => return None,
        ModelError::Verify(VerifyError::TrustRootOutdated(_)) => {
            "確かめるための鍵が古いようで、本物か確かめられませんでした。KinaMoci を新しい版にしてから、もう一度試してください".into()
        }
        ModelError::Verify(e) => format!("本物だと確かめられなかったので、使いません({e})"),
        ModelError::DiskFull => {
            "ディスクの空きが足りません。空きを増やしてオンにし直すと、続きから始めます".into()
        }
        ModelError::InUse => {
            "音声入力のモデルを使っている最中です。1 分ほど待ってから、もう一度試してください".into()
        }
        ModelError::Busy => "ほかの設定画面で、ダウンロードしています".into(),
        ModelError::Http(e) => {
            format!("ダウンロードできませんでした({e})。オンにし直すと、続きから始めます")
        }
        ModelError::Io(e) => format!("ファイルを変えられませんでした: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn マイクの一覧を読む() {
        let line = r#"{"mics":[{"id":"{a}","name":"マイク (USB)","default":true},{"id":1}]}"#;
        assert_eq!(
            parse_mics(line),
            Ok(vec![Mic {
                id: "{a}".into(),
                name: "マイク (USB)".into()
            }])
        );
        assert_eq!(parse_mics(r#"{"mics":[]}"#), Ok(vec![]));
        assert!(parse_mics("").is_err());
        let error =
            r#"{"event":"error","id":null,"code":"mic_none","message":"ない","settings":null}"#;
        assert_eq!(parse_mics(error), Err(Problem::new("ない")));
    }

    #[test]
    fn 音の大きさと理由を読む() {
        assert_eq!(parse_sound(r#"{"event":"level","peak":1.0}"#), Some(Ok(1.)));
        assert_eq!(parse_sound(r#"{"event":"level","peak":0.0}"#), Some(Ok(0.)));
        let half = level(0.0316); // 約 -30 dB
        assert!((half - 0.5).abs() < 0.01, "{half}");
        let blocked =
            r#"{"event":"error","message":"x","settings":"ms-settings:privacy-microphone"}"#;
        assert!(matches!(parse_sound(blocked), Some(Err(p)) if p.in_windows_settings));
        // 決まった場所のほかは、開くボタンを出さない
        let other = r#"{"event":"error","message":"x","settings":"https://example.com"}"#;
        assert!(matches!(parse_sound(other), Some(Err(p)) if !p.in_windows_settings));
        assert_eq!(parse_sound("x"), None);
    }

    #[test]
    fn 失敗の文() {
        assert_eq!(failure(&ModelError::Cancelled), None);
        let old = ModelError::Verify(VerifyError::TrustRootOutdated("x".into()));
        assert!(failure(&old).unwrap().contains("新しい版"));
        let forged = ModelError::Verify(VerifyError::HashMismatch);
        assert!(failure(&forged).unwrap().contains("使いません"));
        assert!(failure(&ModelError::InUse).unwrap().contains("1 分ほど"));
    }
}
