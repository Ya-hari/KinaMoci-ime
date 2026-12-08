# KinaMoci への貢献

## 貢献のライセンス

**貢献は、MIT OR Apache-2.0 で受け取ります。** CLA(貢献者ライセンス同意書)への署名は、要りません。

あなたが、このプロジェクトに含めるつもりで提出した貢献は、はっきり別の指定をしないかぎり、追加の条件なしで、[MIT](LICENSE-MIT) と [Apache-2.0](LICENSE-APACHE) のデュアルライセンスになります(Apache-2.0 の定義する「貢献」です)。

- 設定画面(`crates/kinamoci-settings`)への貢献も、同じ条件で受け取ります。このクレートは、Slint を使っている間は GPL-3.0-or-later で配りますが、Slint を外したあとに、ほかと同じライセンスにするためです
- 提出するのは、自分で書いたもの(または、この条件で出す権利があるもの)だけにしてください。ほかから持ってきたコードやデータがあるときは、出どころとライセンスを書いて、[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) に表示を足してください。GPL などのコピーレフトのコードは、入れられません

不具合の報告や提案は、Issue で歓迎します。

## Issue を書くとき

- Windows の版、使ったアプリ、打ったキー、期待した結果と実際の結果を書いてください
- ログや `status.ps1` の結果を貼る前に、ユーザー名・パス・SID などの個人の情報を消してください
- 日本語が入力できなくなったときは、先に [docs/recovery.md](docs/recovery.md) の手順で戻してください

## 開発の手順

Rust 1.95 以降が必要です。辞書の作り方は [README](README.md#辞書を作る) にあります。

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
cargo deny check          # 依存のライセンス・入手先・脆弱性。cargo install cargo-deny --locked
```

- 作業はブランチで行い、`main` には Pull Request でまとめます
- コミットと Pull Request の題は [Conventional Commits](https://www.conventionalcommits.org/ja/) の形にします(`feat(core): ...`、`fix(windows): ...`、`docs: ...` など)。説明は日本語で構いません
- CI は、変わったファイルを見て、要るジョブだけを動かします([classify-changes.sh](.github/scripts/classify-changes.sh))。マージに必要なのは、`ci-ok` と `attribution` です
- `scripts/windows/` の PowerShell は、BOM 付きの UTF-8 で保存します(Windows PowerShell 5.1 のため。CI が確かめます)
- IME の登録・解除は、普段使いの PC で試さないでください。手順は [docs/windows-safety-checklist.md](docs/windows-safety-checklist.md) です

## 変換の質を変えるとき

`kinamoci-eval` で、変える前と後を測って、Pull Request に数字を書いてください([data/eval/README.md](data/eval/README.md))。採用するかは、保守者の非公開のテストセットで 1 位の正解率が下がらないことも見て決めます。

## リポジトリに入れないもの

- 辞書の元データ、生成した辞書や言語モデル、ニューラルモデルの重み
- Wikipedia などから作ったコーパスと評価セット
- 個人の文章、録音、ログ
- 手元の環境の情報(ユーザー名を含むパス、接続先など)

## 依存を足すとき

`cargo deny check` が通ることを確かめてください。許可するライセンスは [deny.toml](deny.toml) にあります。一覧にないライセンスを足すときは、MIT OR Apache-2.0 のコードと一緒に配れることを、Pull Request で説明してください。GPL・LGPL などのコピーレフトの依存は、足せません(Slint は、置き換えるまでの例外です)。辞書の元データを足すときは、[docs/packs.md](docs/packs.md) の手順で、ライセンスを `sources.toml` に書きます。
