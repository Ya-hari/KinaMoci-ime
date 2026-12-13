#!/usr/bin/env bash
# リリース PR の本文から、put-notes.sh が入れた説明文の本体を取り出して、標準出力に書く。
# 使い方: scripts/release/take-notes.sh <リリース PR の本文のファイル>
#   本体は、<!-- kinamoci-notes:text --> の次の行から、<!-- kinamoci-notes:end --> の前まで。
#   なければ、何も出さずに、終了コード 1 で終わる。
set -euo pipefail
body=${1:?使い方: take-notes.sh <本文のファイル>}
tr -d '\r' < "$body" | awk '
    $0 == "<!-- kinamoci-notes:end -->" { if (on) found = 1; on = 0; next }
    on { print }
    $0 == "<!-- kinamoci-notes:text -->" { on = 1 }
    END { exit (found ? 0 : 1) }'
