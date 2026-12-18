#!/usr/bin/env bash
# PR の本文(標準入力)に、「リリースに載せる一文」が書いてあるかを確かめる。
# 使い方: check-sentence.sh '<PR の題>' < 本文
#
# - 題が feat:・fix:・perf: の PR だけを見る(ほかの題は、いつも通す)
# - 欄がないか空なら、失敗(1)。載せないときは「なし」とだけ書く(通す)
# - 「なし(…)」のように、「なし」のあとに何か書いてあると、その文が説明文に載ってしまうので、失敗
# 説明は docs/release-notes/README.md。
set -euo pipefail
title=${1?使い方: check-sentence.sh <題> < 本文}
here=$(cd "$(dirname "$0")" && pwd)

type=$(sed -nE 's/^([a-z]+)(\([^)]*\))?!?:.*/\1/p' <<<"$title")
case "$type" in
    feat | fix | perf) ;;
    *) exit 0 ;;
esac

# 「なし」だけの行を印に替えてから、欄を取り出す(pr-section.sh は「なし」を空として扱うため)
mark='__KINAMOCI_NASHI__'
section=$(tr -d '\r' | sed -E "s/^[[:space:]]*(なし|なし。)[[:space:]]*$/$mark/" | "$here/pr-section.sh" 'リリースに載せる一文')

if [ -z "$section" ]; then
    echo "::error::「## リリースに載せる一文」の欄がないか、空です。使う人に向けて 1 行書いてください。載せないときは「なし」とだけ書きます(docs/release-notes/README.md)"
    exit 1
fi
if [ "$section" = "$mark" ]; then
    exit 0
fi
if grep -qE '^(- )?なし' <<<"$section"; then
    echo "::error::「リリースに載せる一文」が「なし」で始まっています。このままだと、説明文に載ります。載せないときは「なし」とだけ書いてください"
    exit 1
fi
