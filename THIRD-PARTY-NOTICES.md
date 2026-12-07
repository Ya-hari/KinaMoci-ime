# 第三者のライセンス

KinaMoci のリポジトリと実行ファイルに含まれる、第三者の著作物と、その表示です。**バイナリを配るときは、このファイルも一緒に配ります。**

ここに書かないもの:

- 辞書パックと言語モデルの元データ: [sources.toml](sources.toml) と、各ファイルの中の表示(`kinamoci-dictool licenses` で一覧を出せます)
- 依存している Rust の crate: 許可するライセンスは [deny.toml](deny.toml)

## Mozc のローマ字表

- 対象: [data/romaji/default.tsv](data/romaji/default.tsv)。Mozc の `src/data/preedit/romanji-hiragana.tsv` をもとに、形式と並びを変え、項目を足し引きしています
- 実行ファイルに組み込まれます(`kinamoci-core` を含むもの)
- 入手先: <https://github.com/google/mozc>
- ライセンス: BSD-3-Clause

```text
Copyright 2010-2018, Google Inc.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

  * Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.
  * Redistributions in binary form must reproduce the above
    copyright notice, this list of conditions and the following disclaimer
    in the documentation and/or other materials provided with the
    distribution.
  * Neither the name of Google Inc. nor the names of its
    contributors may be used to endorse or promote products derived from
    this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```
