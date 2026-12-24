//! zenz の貪欲生成(いちばん確からしい文字を、1 つずつ選ぶ)。注意:
//! - プロンプトは、カタカナの読みを U+EE00 と U+EE01 ではさむ
//! - 終わりの印 `</s>` は、文字列から引く
//! - モデルに書かれた前処理の名前を、公式の llama.cpp が知らないので、中身が同じ `gpt-2` に上書きする

use std::error::Error;
use std::num::NonZeroU32;
use std::path::Path;
use std::pin::pin;

use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::params::kv_overrides::ParamOverrideValue;
use llama_cpp_2::token::LlamaToken;

pub fn backend() -> Result<LlamaBackend, Box<dyn Error>> {
    let mut backend = LlamaBackend::init()?;
    backend.void_logs();
    Ok(backend)
}

pub fn load_model(backend: &LlamaBackend, path: &Path) -> Result<LlamaModel, Box<dyn Error>> {
    let mut params = pin!(LlamaModelParams::default());
    let mut value = [0 as std::os::raw::c_char; 128];
    for (d, s) in value.iter_mut().zip(b"gpt-2") {
        *d = *s as std::os::raw::c_char;
    }
    params
        .as_mut()
        .append_kv_override(c"tokenizer.ggml.pre", ParamOverrideValue::Str(value));
    Ok(LlamaModel::load_from_file(backend, path, &params)?)
}

pub struct Zenz<'m> {
    model: &'m LlamaModel,
    context: LlamaContext<'m>,
    end: LlamaToken,
    cells: usize,
}

impl<'m> Zenz<'m> {
    pub fn new(
        backend: &'m LlamaBackend,
        model: &'m LlamaModel,
        threads: i32,
        cells: usize,
    ) -> Result<Zenz<'m>, Box<dyn Error>> {
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(cells as u32))
            .with_n_batch(cells as u32)
            .with_n_ubatch(512.min(cells as u32))
            .with_n_seq_max(1)
            .with_n_threads(threads)
            .with_n_threads_batch(threads);
        let context = model.new_context(backend, params)?;
        let end = match model.vocab().tokenize(b"</s>", false, true)[..] {
            [token] => token,
            _ => return Err("このモデルの語彙に、1 つのトークンの </s> がありません".into()),
        };
        Ok(Zenz {
            model,
            context,
            end,
            cells,
        })
    }

    /// 読みから、貪欲法で表記を生成する。長すぎるか、終わりまで出ないか、途中で `stop` が `true` になれば `None`。
    pub fn greedy(
        &mut self,
        reading: &str,
        stop: impl Fn() -> bool,
    ) -> Result<Option<String>, Box<dyn Error>> {
        let katakana: String = reading
            .chars()
            .filter(|&c| c != '\n')
            .map(|c| match c {
                'ぁ'..='ゖ' => char::from_u32(c as u32 + 0x60).unwrap_or(c),
                ' ' => '\u{3000}',
                _ => c,
            })
            .collect();
        let text = format!("\u{EE00}{katakana}\u{EE01}");
        let prompt = self.model.vocab().tokenize(text.as_bytes(), true, false);
        if prompt.len() >= self.cells {
            return Ok(None);
        }
        let limit = (reading.chars().count() * 2 + 10).min(self.cells - prompt.len());
        self.context.clear_kv_cache();
        let mut batch = LlamaBatch::new(self.cells, 1);
        for (i, &token) in prompt.iter().enumerate() {
            batch.add(token, i as i32, &[0], i + 1 == prompt.len())?;
        }
        self.context.decode(&mut batch)?;
        let mut bytes = Vec::new();
        for step in 0..limit {
            if stop() {
                return Ok(None);
            }
            let logits = self.context.get_logits_ith(batch.n_tokens() - 1);
            let best = (1..logits.len()).fold(0, |b, i| if logits[i] > logits[b] { i } else { b });
            let token = LlamaToken::new(best as i32);
            if token == self.end {
                return Ok(Some(
                    String::from_utf8_lossy(&bytes).replace('\u{3000}', " "),
                ));
            }
            bytes.extend(self.model.vocab().token_to_piece(token, false, None));
            batch.clear();
            batch.add(token, (prompt.len() + step) as i32, &[0], true)?;
            self.context.decode(&mut batch)?;
        }
        Ok(None)
    }
}
