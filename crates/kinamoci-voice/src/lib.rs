//! KinaMoci の音声入力(実験的。既定はオフ)。マイクの音を、PC の中だけで文字にする。
//!
//! - [`dictation`] … 1 回の音声入力の進み方(区切り、下書き、確定)。音もモデルも持たないので、どの OS でもテストできる
//! - [`haas`] … Haas-ja-v1.5(ONNX)での認識
//! - `mic`(Windows のみ)… マイクの一覧と録音、使えないときの理由
//!
//! 音と、認識した文は、ファイルにもログにも書かない。通信もしない。

pub mod dictation;
pub mod haas;
mod mel;
#[cfg(windows)]
pub mod mic;

/// 扱う音は、いつも 16 kHz・1 チャンネル。
pub const RATE: usize = 16_000;
