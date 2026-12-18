#!/usr/bin/env bash
# check-sentence.sh のテスト。使い方: bash scripts/release/test-check-sentence.sh
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
fail=0

body() { # 欄の中身から、PR の本文を作る
    printf '## 変えたこと\n\nいろいろ\n\n## リリースに載せる一文(使う人向け。載せないなら「なし」)\n\n<!-- 書き方 -->\n%s\n\n## 気をつけてほしいこと\n\nなし\n' "$1"
}
check() { # 期待(ok/ng) 題 本文
    local want=$1 title=$2 text=$3 got
    if printf '%s' "$text" | bash "$here/check-sentence.sh" "$title" >/dev/null 2>&1; then got=ok; else got=ng; fi
    if [ "$got" != "$want" ]; then
        echo "NG: [$title] は $want のはずが $got"
        printf '%s\n---\n' "$text"
        fail=1
    fi
}

check ok 'fix: 直す' "$(body 'カタカナひらがなキーで日本語になるようにしました。')"
check ok 'feat(tsf): 足す' "$(body '- 新しい画面を足しました。')"
check ok 'fix: 直す' "$(body 'なし')"
check ok 'fix: 直す' "$(body 'なし。')"
check ok 'perf!: 速く' "$(body '  なし  ')"
check ng 'fix: 直す' "$(body '')"
check ng 'fix: 直す' "$(body '<!-- まだ -->')"
check ng 'feat: 足す' "$(body 'なし(使う人に見える変化は、あとの PR で書く)')"
check ng 'fix: 直す' '## 変えたこと

欄のない本文'
check ng 'fix: 直す' "$(body 'なし' | tr -d '\n' | sed 's/^/x/')"
# CRLF の本文
check ok 'fix: 直す' "$(body 'なし' | sed 's/$/\r/')"
check ok 'fix: 直す' "$(body '直しました。' | sed 's/$/\r/')"
# feat:・fix:・perf: でない題は、欄がなくても通す
check ok 'chore: 片付け' '本文だけ'
check ok 'docs: 文書' ''
check ok 'chore(deps): 依存の更新' ''
check ok 'chore(main): release 0.5.2' ''

if [ "$fail" -eq 0 ]; then echo "check-sentence.sh: OK"; fi
exit "$fail"
