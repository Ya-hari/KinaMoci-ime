//! 使う人だけがダウンロードするモデル(音声入力と zenz)の、状態と画面の文。どちらのページも、これを使う。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use kinamoci_update::{Model, ModelError, VerifyError};

/// モデルの状態。
pub enum State {
    /// ない(途中まで取ってあるバイト数)
    Missing(u64),
    /// ダウンロード中(取ってあるバイト数)。`cancel` を真にすると、やめる
    Downloading {
        got: u64,
        cancel: Arc<AtomicBool>,
    },
    Removing,
    Installed,
}

impl State {
    /// 置き場所を見て決める。
    pub fn look(model: &Model, dir: Option<&Path>) -> State {
        match dir {
            Some(dir) if model.installed(dir) => State::Installed,
            Some(dir) => State::Missing(model.partial(dir)),
            None => State::Missing(0),
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self, State::Downloading { .. } | State::Removing)
    }
}

pub enum Step {
    Got(u64),
    Done(Result<(), ModelError>),
}

/// 別のスレッドで、ダウンロードして置く。最後に必ず `Step::Done` が届く。
pub fn start(model: &Model, dir: PathBuf) -> (State, UnboundedReceiver<Step>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let state = State::Downloading {
        got: model.partial(&dir),
        cancel: Arc::clone(&cancel),
    };
    let model = model.clone();
    let (steps, incoming) = unbounded();
    std::thread::spawn(move || {
        let mut shown = 0;
        let result = model.download(&dir, &cancel, &mut |got| {
            // 描き直しは、1 MB ごと
            if megabytes(got) != megabytes(shown) {
                shown = got;
                let _ = steps.unbounded_send(Step::Got(got));
            }
        });
        let _ = steps.unbounded_send(Step::Done(result));
    });
    (state, incoming)
}

fn megabytes(bytes: u64) -> u64 {
    bytes / 1_000_000
}

/// モデルの行の文。`name` は機能の名前、`total` は全部のバイト数、`enabled` は機能の設定。
pub fn model_text(name: &str, state: &State, total: u64, enabled: bool) -> String {
    let size = megabytes(total + 500_000);
    match state {
        State::Installed => format!("入っています({size} MB)"),
        State::Missing(0) if enabled => {
            format!("モデルがないので、使えません。GitHub からダウンロードします(約 {size} MB)")
        }
        State::Missing(0) => {
            format!("{name}をオンにすると、GitHub からダウンロードします(約 {size} MB)")
        }
        State::Missing(n) => {
            format!(
                "途中まであります({} / {size} MB)。続きから始められます",
                megabytes(*n)
            )
        }
        State::Downloading { cancel, .. } if cancel.load(Ordering::Relaxed) => {
            "やめています…".into()
        }
        State::Downloading { got, .. } if *got >= total => "本物か確かめています…".into(),
        State::Downloading { got, .. } => {
            format!("ダウンロードしています… {} / {size} MB", megabytes(*got))
        }
        State::Removing => "消しています…".into(),
    }
}

/// モデルを置けなかった・消せなかったわけを、画面の文にする。やめたときは `None`。
pub fn failure(name: &str, error: &ModelError) -> Option<String> {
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
            format!("{name}のモデルを使っている最中です。1 分ほど待ってから、もう一度試してください")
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

    const TOTAL: u64 = 689_660_321;

    #[test]
    fn モデルの行の文() {
        let text = |state, enabled| model_text("音声入力", &state, TOTAL, enabled);
        assert!(text(State::Missing(0), false).contains("音声入力をオンにすると"));
        assert!(text(State::Missing(0), true).contains("使えません"));
        assert!(text(State::Missing(34_500_000), false).contains("34 / 690 MB"));
        let at = |got, stop| State::Downloading {
            got,
            cancel: Arc::new(AtomicBool::new(stop)),
        };
        assert!(text(at(34_500_000, false), false).contains("34 / 690 MB"));
        assert!(text(at(TOTAL, false), false).contains("確かめています"));
        assert!(text(at(1, true), false).contains("やめています"));
        let zenz = model_text("補正", &State::Installed, Model::zenz().size(), true);
        assert!(zenz.contains("21 MB"), "{zenz}");
    }

    #[test]
    fn 失敗の文() {
        let failure = |e| failure("音声入力", &e);
        assert_eq!(failure(ModelError::Cancelled), None);
        let old = ModelError::Verify(VerifyError::TrustRootOutdated("x".into()));
        assert!(failure(old).unwrap().contains("新しい版"));
        let forged = ModelError::Verify(VerifyError::HashMismatch);
        assert!(failure(forged).unwrap().contains("使いません"));
        assert!(failure(ModelError::InUse).unwrap().contains("1 分ほど"));
    }
}
