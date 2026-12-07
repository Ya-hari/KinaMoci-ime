# KinaMoci への貢献

## 外部からの Pull Request について

**貢献者ライセンス同意書(CLA)が決まるまで、外部からの Pull Request はマージしません。** CLA の本文は、見直しているところです。決まったら、このページに手順を書きます。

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

`cargo deny check` が通ることを確かめてください。許可するライセンスは [deny.toml](deny.toml) にあります。一覧にないライセンスを足すときは、GPL-3.0 と一緒に配れることを、Pull Request で説明してください。辞書の元データを足すときは、[docs/packs.md](docs/packs.md) の手順で、ライセンスを `sources.toml` に書きます。
