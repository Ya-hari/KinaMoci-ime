//! 録音(16 kHz・1 チャンネル・16 ビットの WAV)を、マイクから来たのと同じ区切り方で認識して、結果を書き出す。
//! `check <onnxruntime.dll> <モデルのフォルダ> <WAV のフォルダ> <結果.jsonl> [clean|verbatim]`
//! 認識した文は、結果のファイルにだけ書き、画面には出さない。

use std::io::Write;
use std::path::Path;
use std::time::Instant;

use kinamoci_voice::RATE;
use kinamoci_voice::dictation::Dictation;
use kinamoci_voice::haas::{Cancel, Haas};
use serde_json::json;

type Failure = Box<dyn std::error::Error + Send + Sync>;

fn wav(path: &Path) -> Result<Vec<f32>, Failure> {
    let bytes = std::fs::read(path)?;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        match &bytes[at..at + 4] {
            b"fmt "
                if body[2] != 1 || body[4..8] != (RATE as u32).to_le_bytes() || body[14] != 16 =>
            {
                return Err("16 kHz・1 チャンネル・16 ビットではない".into());
            }
            b"data" => {
                let (samples, _) = body.as_chunks::<2>();
                return Ok(samples
                    .iter()
                    .map(|s| f32::from(i16::from_le_bytes(*s)) / 32_768.0)
                    .collect());
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    Err("音がない".into())
}

fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [runtime, model, sounds, out, style] = &args[..] else {
        return Err("使い方は、このファイルの先頭".into());
    };
    let mut haas = Haas::load(&std::path::absolute(runtime)?, Path::new(model), 4)?;
    let mut files: Vec<_> = std::fs::read_dir(sounds)?
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    files.retain(|p| p.extension().is_some_and(|e| e == "wav"));
    files.sort();
    let mut out = std::fs::File::create(out)?;
    for path in files {
        let audio = wav(&path)?;
        let mut dictation = Dictation::new(style == "clean");
        let (mut segments, mut last_ms) = (0, 0.0);
        // 下書きも、実際と同じように頼む(区切り方と答えに影響しないことを確かめるため)
        for part in audio.chunks(RATE / 50).map(Some).chain([None]) {
            match part {
                Some(part) => dictation.push(part),
                None => dictation.stop(),
            }
            while let Some(job) = dictation.next_job() {
                let start = Instant::now();
                let text = haas
                    .transcribe(&job.audio, job.style, &Cancel::default())?
                    .unwrap_or_default();
                dictation.finished(job.last, &text);
                if job.last {
                    segments += 1;
                    last_ms = start.elapsed().as_secs_f64() * 1e3;
                }
            }
        }
        let id = path.file_stem().unwrap_or_default().to_string_lossy();
        let sec = audio.len() as f64 / RATE as f64;
        let text = dictation.text().0;
        writeln!(
            out,
            "{}",
            json!({ "kind": "final", "id": id, "sec": sec, "ms": last_ms, "segments": segments, "text": text })
        )?;
    }
    Ok(())
}
