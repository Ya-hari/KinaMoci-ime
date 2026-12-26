//! Haas-ja-v1.5(Third Intelligence の公式 ONNX 版)での認識。
//!
//! デコードと、文字への直し方は、third-intelligence/haas-asr の `ondevice/`(Apache-2.0)を Rust に移したもの。
//! 重みは、KinaMoci のリポジトリには入っていない。

use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use ort::environment::Environment;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::{RunOptions, Session};
use ort::value::TensorRef;
use serde_json::{Value, json};

use crate::RATE;
use crate::mel::{HOP, MELS, Mel, N_FFT, PREEMPH, STD_EPS};

/// 一度に認識できる長さ。これより長い音は、呼ぶ側が区切る。
pub const MAX_SAMPLES: usize = 30 * RATE;

const BLANK: i32 = 3072;
const JOINT: usize = 640;
const STATE: usize = 48_640;
const SPEAKER: usize = 192;
const MAX_SYMBOLS: usize = 10;

/// 文の出し方。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// 話したとおり
    Verbatim = 0,
    /// 「えー」や言い直しを省く
    Clean = 1,
}

pub struct Haas {
    mel: Mel,
    tokenizer: Tokenizer,
    encoder: Session,
    step: Session,
    joint: Session,
}

/// 認識を、別のスレッドから途中で打ち切るための合図。1 回の認識に 1 つ使う。
#[derive(Default)]
pub struct Cancel {
    wanted: AtomicBool,
    /// 認識するスレッドが作る(DLL を読み込む前に作ると、別の DLL を探してしまうため)
    options: OnceLock<RunOptions>,
}

impl Cancel {
    /// 打ち切る。止まるのを待たない。
    pub fn cancel(&self) {
        self.wanted.store(true, Ordering::SeqCst);
        if let Some(options) = self.options.get() {
            let _ = options.terminate();
        }
    }

    fn is_wanted(&self) -> bool {
        self.wanted.load(Ordering::SeqCst)
    }

    fn options(&self) -> Result<&RunOptions> {
        if self.options.get().is_none() {
            let _ = self.options.set(RunOptions::new()?);
        }
        self.options.get().ok_or_else(|| "合図を作れない".into())
    }
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

impl Haas {
    /// `runtime` は onnxruntime.dll、`dir` はモデルのフォルダ。
    pub fn load(runtime: &Path, dir: &Path, threads: usize) -> Result<Self> {
        let config: Value = serde_json::from_slice(&std::fs::read(dir.join("config.json"))?)?;
        check_config(&config)?;
        // 使う DLL は、利用状況の収集を外してビルドしたもの。違う DLL でも送らないように、ここでも止める
        let env = ort::init_from(runtime)?.with_telemetry(false).build()?;
        Ok(Self {
            mel: Mel::load(dir)?,
            tokenizer: Tokenizer::load(dir, &config)?,
            // 重みが大きいので、並べ替えない。認識は少し遅くなるが、読み込みが速く、写しの分のメモリが要らない
            encoder: session(&env, &dir.join("encoder.onnx"), threads, false)?,
            step: session(&env, &dir.join("decoder_step.onnx"), 1, true)?,
            joint: session(&env, &dir.join("decoder_joint.onnx"), 1, true)?,
        })
    }

    /// [`MAX_SAMPLES`] までの音を、文にする。`cancel` で打ち切ったら `None`。
    pub fn transcribe(
        &mut self,
        audio: &[f32],
        style: Style,
        cancel: &Cancel,
    ) -> Result<Option<String>> {
        if audio.len() > MAX_SAMPLES {
            return Err("音が長すぎる".into());
        }
        if audio.len() < 2 * HOP {
            return Ok(Some(String::new()));
        }
        // 合図を先に作ってから、打ち切りを見る(その間に打ち切られても、見落とさない)
        let options = cancel.options()?;
        if cancel.is_wanted() {
            return Ok(None);
        }
        let (mel, frames) = self.mel.run(audio);
        let speaker = [0.0f32; SPEAKER];
        let inputs = ort::inputs![
            "mel" => TensorRef::from_array_view(([1usize, MELS, frames], &mel[..]))?,
            "speaker_embedding" => TensorRef::from_array_view(([1usize, SPEAKER], &speaker[..]))?,
            "speaker_weight" => TensorRef::from_array_view(([1usize], &[0.0f32][..]))?,
        ];
        let out = match self.encoder.run_with_options(inputs, options) {
            Ok(out) => out,
            Err(_) if cancel.is_wanted() => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let encoded = out["encoded_projected"].try_extract_tensor::<f32>()?.1;
        let length = out["encoded_length"].try_extract_tensor::<i32>()?.1;
        let frames = length.first().map_or(0, |n| *n as usize);
        let encoded = encoded
            .get(..frames * JOINT)
            .ok_or("エンコーダーの答えが短い")?;
        let ids = decode(&mut self.step, &mut self.joint, encoded, style, cancel)?;
        Ok(ids.map(|ids| self.tokenizer.text(&ids)))
    }
}

/// プログラムに書いた決め打ちの値が、モデルの設定と同じか確かめる。
fn check_config(c: &Value) -> Result<()> {
    let expected = [
        ("/format", json!(1)),
        ("/sample_rate", json!(RATE)),
        ("/mel/n_fft", json!(N_FFT)),
        ("/mel/hop", json!(HOP)),
        ("/mel/n_mels", json!(MELS)),
        ("/mel/preemph", json!(PREEMPH)),
        ("/mel/std_eps", json!(STD_EPS)),
        ("/blank_id", json!(BLANK)),
        ("/joint_dim", json!(JOINT)),
        ("/state_size", json!(STATE)),
        ("/speaker_embedding_dim", json!(SPEAKER)),
        ("/max_symbols", json!(MAX_SYMBOLS)),
        ("/durations", json!([0, 1, 2, 3, 4])),
        ("/modes", json!(["verbatim", "intended"])),
    ];
    for (key, value) in expected {
        if c.pointer(key) != Some(&value) {
            return Err(format!("知らない形のモデル(config.json の {key})").into());
        }
    }
    Ok(())
}

/// `prepack` は、読み込むときに、重みを計算しやすい形に並べ替えて、写しを持つか。
fn session(env: &Environment, path: &Path, threads: usize, prepack: bool) -> Result<Session> {
    let text = |e: ort::Error<_>| e.to_string();
    Ok(Session::builder(env)?
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(text)?
        .with_intra_threads(threads)
        .map_err(text)?
        .with_inter_threads(1)
        .map_err(text)?
        .with_prepacking(prepack)
        .map_err(text)?
        .commit_from_file(path)?)
}

/// 決めた文字と、進むフレームの数。空白なら、少なくとも 1 つ進む。
type Step = (i32, usize);

fn step_of(token: &[i32], duration: &[i32]) -> Result<Step> {
    let (Some(token), Some(duration)) = (token.first(), duration.first()) else {
        return Err("デコーダーの答えが空".into());
    };
    // 長さの表は [0, 1, 2, 3, 4](check_config で確かめた)なので、番号がそのまま長さ
    let duration = usize::try_from(*duration)?;
    Ok((
        *token,
        if *token == BLANK {
            duration.max(1)
        } else {
            duration
        },
    ))
}

fn decode(
    step: &mut Session,
    joint: &mut Session,
    encoded: &[f32],
    style: Style,
    cancel: &Cancel,
) -> Result<Option<Vec<usize>>> {
    let frame = |t: usize| &encoded[t * JOINT..(t + 1) * JOINT];
    let mut state = vec![0.0f32; STATE];
    let projected = std::cell::RefCell::new(vec![0.0f32; JOINT]);
    let ids = greedy(
        encoded.len() / JOINT,
        |label, t| {
            // 1 回が短いので、文字を出すたびに見れば足りる
            if cancel.is_wanted() {
                return Err("打ち切り".into());
            }
            let out = step.run(ort::inputs![
                "label" => TensorRef::from_array_view(([1usize], &[label][..]))?,
                "decoder_state" => TensorRef::from_array_view(([1usize, STATE], &state[..]))?,
                "mode" => TensorRef::from_array_view(([1usize], &[style as i32][..]))?,
                "encoded_projected" => TensorRef::from_array_view(([1usize, JOINT], frame(t)))?,
            ])?;
            let next = out["next_decoder_state"]
                .try_extract_tensor::<f32>()?
                .1
                .to_vec();
            *projected.borrow_mut() = out["decoder_projected"]
                .try_extract_tensor::<f32>()?
                .1
                .to_vec();
            let answer = step_of(
                out["token"].try_extract_tensor()?.1,
                out["duration"].try_extract_tensor()?.1,
            );
            drop(out);
            state = next;
            answer
        },
        |t| {
            let projected = projected.borrow();
            let out = joint.run(ort::inputs![
                "encoded_projected" => TensorRef::from_array_view(([1usize, JOINT], frame(t)))?,
                "decoder_projected" => TensorRef::from_array_view(([1usize, JOINT], &projected[..]))?,
            ])?;
            step_of(
                out["token"].try_extract_tensor()?.1,
                out["duration"].try_extract_tensor()?.1,
            )
        },
    );
    match ids {
        Err(_) if cancel.is_wanted() => Ok(None),
        ids => ids.map(Some),
    }
}

/// 貪欲な TDT のデコード(公式の `greedy_chunk` と同じ手順)。
/// `emit` は、決めた文字を伝えて、次に見るフレームの答えをもらう。`look` は、文字を変えずに別のフレームの答えをもらう。
fn greedy(
    frames: usize,
    mut emit: impl FnMut(i32, usize) -> Result<Step>,
    mut look: impl FnMut(usize) -> Result<Step>,
) -> Result<Vec<usize>> {
    let mut ids = Vec::new();
    if frames == 0 {
        return Ok(ids);
    }
    let mut next = emit(BLANK, 0)?;
    let (mut t, mut last, mut repeats) = (0, usize::MAX, 0);
    while t < frames {
        let mut at = t;
        let (mut token, mut duration) = next;
        t += duration;
        while token == BLANK && t < frames {
            at = t;
            (token, duration) = look(t)?;
            t += duration;
        }
        if token == BLANK {
            break;
        }
        ids.push(usize::try_from(token)?);
        repeats = if last == at { repeats + 1 } else { 1 };
        last = at;
        // 同じフレームで文字を出し続けて、止まらなくなるのを防ぐ
        if t < frames && repeats >= MAX_SYMBOLS && last == t {
            t += 1;
        }
        next = emit(token, t.min(frames - 1))?;
    }
    Ok(ids)
}

struct Tokenizer {
    pieces: Vec<String>,
    control: HashSet<String>,
    punctuation: HashSet<char>,
}

impl Tokenizer {
    fn load(dir: &Path, config: &Value) -> Result<Self> {
        let description: Value =
            serde_json::from_slice(&std::fs::read(dir.join("tokenizer.json"))?)?;
        let rows = description["pieces"]
            .as_array()
            .ok_or("tokenizer.json に pieces がない")?;
        let marks = config["punctuation"]
            .as_array()
            .ok_or("config.json に punctuation がない")?;
        Ok(Self {
            pieces: serde_json::from_slice(&std::fs::read(dir.join("vocab.json"))?)?,
            control: rows
                .iter()
                .filter(|p| p[2] == "control")
                .filter_map(|p| p[0].as_str().map(String::from))
                .collect(),
            punctuation: marks
                .iter()
                .filter_map(|v| v.as_str()?.chars().next())
                .collect(),
        })
    }

    fn text(&self, ids: &[usize]) -> String {
        let mut text = String::new();
        let mut bytes = Vec::new(); // 続いた <0xNN> は、UTF-8 のバイトの並び
        for piece in ids.iter().filter_map(|i| self.pieces.get(*i)) {
            let byte = piece.strip_prefix("<0x").and_then(|p| p.strip_suffix('>'));
            if let Some(byte) = byte.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                bytes.push(byte);
                continue;
            }
            text.push_str(&String::from_utf8_lossy(&bytes));
            bytes.clear();
            // <unk> は、公式では「⁇」になる。入力には要らないので、出さない
            if piece != "<unk>" && !self.control.contains(piece) {
                text.push_str(&piece.replace('▁', " "));
            }
        }
        text.push_str(&String::from_utf8_lossy(&bytes));
        let chars: Vec<char> = text.chars().collect();
        let kept: String = chars
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                let before_mark = chars
                    .get(i + 1)
                    .is_some_and(|n| self.punctuation.contains(n));
                !(c.is_whitespace() && before_mark) && !c.is_control()
            })
            .map(|(_, c)| c)
            .collect();
        kept.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greedy_skips_blanks_and_follows_durations() {
        // フレーム 0 は空白(2 つ進む)、2 で文字 7(1 つ進む)、3 で文字 8(終わりまで進む)
        let answers = |t: usize| match t {
            0 => (BLANK, 2),
            2 => (7, 1),
            _ => (8, 4),
        };
        let mut told = Vec::new();
        let ids = greedy(
            5,
            |label, t| {
                told.push((label, t));
                Ok(answers(t))
            },
            |t| Ok(answers(t)),
        );
        assert_eq!(ids.unwrap(), [7, 8]);
        assert_eq!(told, [(BLANK, 0), (7, 3), (8, 4)]);
    }

    #[test]
    fn greedy_never_sticks_to_one_frame() {
        // どこでも「文字 1、進まない」と答える、壊れたモデルでも終わる
        let ids = greedy(3, |_, _| Ok((1, 0)), |_| Ok((1, 0))).unwrap();
        assert_eq!(ids.len(), 3 * MAX_SYMBOLS);
        assert!(greedy(0, |_, _| panic!(), |_| panic!()).unwrap().is_empty());
    }

    #[test]
    fn a_blank_always_moves() {
        assert_eq!(step_of(&[BLANK], &[0]).unwrap(), (BLANK, 1));
        assert_eq!(step_of(&[5], &[0]).unwrap(), (5, 0));
        assert!(step_of(&[], &[]).is_err());
    }

    #[test]
    fn pieces_become_text() {
        let pieces = [
            "<unk>",
            "<s>",
            "▁今日",
            "は",
            "<0xE3>",
            "<0x81>",
            "<0x82>",
            "▁",
            "。",
            "\n",
        ];
        let t = Tokenizer {
            pieces: pieces.map(String::from).to_vec(),
            control: HashSet::from(["<s>".to_string()]),
            punctuation: HashSet::from(['。']),
        };
        assert_eq!(t.text(&[1, 2, 3, 0, 4, 5, 6, 9, 7, 8, 99]), "今日はあ。");
        assert_eq!(t.text(&[]), "");
    }

    #[test]
    fn an_unknown_model_is_refused() {
        assert!(check_config(&json!({ "format": 2 })).is_err());
    }
}
