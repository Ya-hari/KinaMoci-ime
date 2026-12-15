# 英単語の辞書パック(english.kmdic)

日本語と英語の自動の見分け([english-detect-plan.md](english-detect-plan.md))に使う、英単語の辞書パック。元データは EJDict-hand(英和辞書。**CC0**)の見出しだけ(意味の文は使わない)。

## 何が入るか

- 見出しは、**英単語を、いまのローマ字の表で打ったときの読み**(かなにならない英字が全角で残る形。`github` → `ぎてゅｂ` のような形)。表記は、英単語そのもの(半角)
- 読みは、入力と同じ `Session` に 1 字ずつ打って作る(入力の作り方とずれない)
- 取り込む見出し: 小文字の英字だけの語(3 字以上)。カンマで区切った異表記は、別の見出し。大文字を含む語・句・略語・アポストロフィや数字を含む語は入れない
- **全部かなとして読めてしまう綴り(`name` → `なめ`)は入れない。** 日本語のままにして、候補に出すだけ(計画の B 段)
- 品詞は Mozc の「名詞,一般」。コストは長い語ほど低い(`max(3500, 9000 - 500 × 長さ)`。仮の値で、英語まじりの評価セットで決め直す)

数(EJDict-hand、2026-12-14 に取得した版 `bea8345`):

| | 数 |
|---|---|
| 読んだ行 | 45,408 |
| 取り込める形の見出し | 35,029 |
| かなとして読めるので入れない | 3,314(9.5%) |
| 読みに使えない文字がある | 44 |
| **パックの語** | **31,671**(約 1.8 MB) |

## 作り方

```sh
scripts/fetch/ejdict.sh                      # work/sources/ejdict に取得(版は sources.toml の revision。sha256 を確かめる)
kinamoci-dictool import-ejdict               # work/packs/ejdict.tsv(読み・左ID・右ID・コスト・表記)
kinamoci-dictool build-pack work/packs/ejdict.tsv --source ejdict --name english \
  --description "EJDict-hand(CC0)の見出しの英単語" -o build/english.kmdic
kinamoci-dictool licenses build/english.kmdic   # CC0-1.0 と NOTICE.txt が出る
```

## 辞書の符号

辞書の読みの符号は、**全角の英字(`Ａ`〜`Ｚ`・`ａ`〜`ｚ`)を、半角の英字と同じ符号にする**(`kinamoci-dict` の `kana.rs`)。入力中の読みは、かなにならない英字を全角で持つため。符号を読みに戻すと、半角になる。作った辞書の読み方は変わらない(使える文字が増えただけ)。

## このパックを読み込むのは

このパックを作るところまでが、最初の PR。サーバーへの読み込みと、英語の節点の目印・打ち間違いの吸収との決まりは、次の PR(計画の PR 2)。
