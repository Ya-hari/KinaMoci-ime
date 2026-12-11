# typo-lab

打ち間違いの吸収の 3 つのやり方を比べる実験です。結果は [docs/typo-experiment.md](../../docs/typo-experiment.md)。製品にはつながりません。

実験のために、このブランチでは `kinamoci-core` の次の 4 つを公開にしています: `bos_cost`・`transition_cost`・`eos_cost`・`Converter::model`。

```sh
# cmake と libclang が要る(Python の venv に pip で入れたものでよい: cmake、libclang)
export CMAKE=.../Scripts/cmake.exe LIBCLANG_PATH=.../site-packages/clang/native
export RUSTFLAGS="-C target-feature=-crt-static"
cargo build --release --manifest-path experiments/typo/Cargo.toml
experiments/typo/target/release/typo-lab work/eval-private/my.tsv \
  --dict build/base-mozc.kmdic --dict build/sudachi.kmdic --connection build/mozc.kmcon --lm work/lm/L4.kmlm \
  --method ab --penalty 6000 --zenz work/models/<モデル>.gguf --typos work/eval-private/typos/my-typos.tsv
```

`--method` は base・a・a2・b・ab・c・ac。出すのは数だけで、テストセットの文字は出しません。
