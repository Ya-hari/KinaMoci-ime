#!/usr/bin/env bash
# リリース PR の本文に、説明文の下書きを、印で囲んで入れる。結果を標準出力に書く(GitHub には何も書き込まない)。
#
# 使い方: scripts/release/put-notes.sh <リリース PR の本文のファイル> <説明文のファイル>
#   - 本文に、すでに印(begin〜end)があれば、その間を入れ替える。何度回しても、印は 1 組だけ
#   - なければ、本文の末尾に足す
# 印: <!-- kinamoci-notes:begin --> と <!-- kinamoci-notes:end -->(間に、<!-- kinamoci-notes:text --> があり、その次の行から end の前までが、説明文の本体。take-notes.sh が取り出す)
set -euo pipefail

body=${1:?使い方: put-notes.sh <本文のファイル> <説明文のファイル>}
notes=${2:?使い方: put-notes.sh <本文のファイル> <説明文のファイル>}
begin='<!-- kinamoci-notes:begin -->'
end='<!-- kinamoci-notes:end -->'

# 本文から、今ある印の間(印を含む)を取り除く
tr -d '\r' < "$body" | awk -v b="$begin" -v e="$end" '
    $0 == b { skip = 1; next }
    skip && $0 == e { skip = 0; next }
    !skip { a[++n] = $0 }
    END {
        last = n
        while (last >= 1 && a[last] ~ /^[ \t]*$/) last--
        for (i = 1; i <= last; i++) print a[i]
    }'
echo
echo "$begin"
echo '---'
echo
echo '## リリースの説明文(下書き。マージすると、この内容が、リリースの説明文になります)'
echo
echo '<!-- kinamoci-notes:text -->'
tr -d '\r' < "$notes"
echo "$end"
