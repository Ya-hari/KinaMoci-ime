# zenz の補正のモデル zenz-v1

KinaMoci の「zenz の補正」で使う、かな漢字変換のモデルです。KinaMoci 0.7.0 から、`setup.exe` と zip に同じものを入れるので、手でダウンロードする必要はありません。モデルが入っていないときは、設定画面からここのファイルをダウンロードできます。アプリの版とは別に管理します。

- モデル: zenz-v3.2-xsmall(GGUF、Q5_K_M)
- 作者・配布元: Keita Miwa( https://huggingface.co/Miwa-Keita/zenz-v3.2-xsmall-gguf )の `42cab8392a3727d1cf80932cf2275b7d523fbb9f`、`ggml-model-Q5_K_M.gguf`
- 変更: なし。ファイルの名前だけを `zenz.gguf` に変えています
- 大きさ: 約 21 MB
- 一緒に載せている `zenz.gguf.meta.json` は、モデルの出典・ライセンス・ハッシュを書いた、KinaMoci の説明のファイルです
- ライセンス: Creative Commons 表示-継承 4.0 国際(CC BY-SA 4.0)。https://creativecommons.org/licenses/by-sa/4.0/deed.ja
- KinaMoci のコード(MIT OR Apache-2.0)とは別のライセンスです。モデルを改変して配るときは、同じライセンスで配る必要があります。無保証です
- 補正は、パソコンの中だけで行います。打った文字も、変換した文も、外に送りません

設定画面からダウンロードしたときは、KinaMoci が、ファイルのハッシュ(`SHA256SUMS.txt` と同じ値)と、このリポジトリのワークフローで集めた証明(`zenz-v1.sigstore.json`)を確かめてから使います。
