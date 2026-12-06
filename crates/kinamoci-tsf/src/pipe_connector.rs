//! 本物のサーバー(IME 用の名前付きパイプ)への、つなぎ方。

use std::io;
use std::time::Instant;

use kinamoci_ipc::ime::ImeClient;
use kinamoci_ipc::pipe_stream::PipeStream;

use crate::backend::{Connector, REQUEST_TIMEOUT};
use crate::log;

/// このユーザーのサーバーに、名前付きパイプでつなぐ。サーバーを起動することは、しない(自動起動は、あとの PR)。
pub struct PipeConnector;

impl Connector for PipeConnector {
    type Stream = PipeStream;

    fn connect(&mut self) -> io::Result<ImeClient<PipeStream>> {
        // 読み書き 1 回ごとの時間切れも、同じ長さにする(`connect` の引数が、そうなる)
        ImeClient::connect(REQUEST_TIMEOUT)
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn log(&self, message: &str) {
        log::write(message);
    }
}
