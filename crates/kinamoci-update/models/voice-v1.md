# 音声入力のモデル voice-v1

KinaMoci の音声入力(実験的な機能、既定はオフ)で使う、音声認識のモデルです。設定画面で音声入力をオンにすると、KinaMoci がここからダウンロードします。手でダウンロードする必要はありません。アプリの版とは別に管理します。

- モデル: Haas-ja-v1.5 の ONNX 版(int8)
- 作者・配布元: Third Intelligence( https://huggingface.co/third-intelligence/Haas-ja-v1.5-ONNX )の `c456bae7792f550169e40c6141ce311f112795c7`、`Haas-ja-v1.5-int8`
- 変更: なし。配布元のファイルのうち、KinaMoci が使う 9 個だけを、そのまま載せています
- 大きさ: 全部で約 690 MB
- ライセンス: Apache License 2.0(全文は、添付の `LICENSE`)。無保証です
- 音声の認識は、パソコンの中だけで行います。声も、文字にした文も、外に送りません

KinaMoci は、ダウンロードしたファイルのハッシュ(`SHA256SUMS.txt` と同じ値)と、このリポジトリのワークフローで集めた証明(`voice-v1.sigstore.json`)を確かめてから使います。
