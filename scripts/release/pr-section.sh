#!/usr/bin/env bash
# PR の本文(標準入力)から、「## <見出し>」で始まる節の中身を、標準出力に書く。
# 使い方: pr-section.sh '<見出しの先頭の文字>' < 本文
#   - 見出しは、先頭が合えばよい(例: 'リリースに載せる一文')
#   - HTML のコメントは外す。前後の空行も外す
#   - 中身が空か「なし」だけなら、何も出さない
set -euo pipefail
heading=${1:?使い方: pr-section.sh <見出し> < 本文}

tr -d '\r' | awk -v h="$heading" '
    BEGIN { on = 0; incomment = 0 }
    {
        line = $0
        # HTML のコメント(複数行も)を外す
        out = ""
        while (length(line) > 0) {
            if (incomment) {
                p = index(line, "-->")
                if (p == 0) { line = ""; break }
                line = substr(line, p + 3); incomment = 0
            } else {
                p = index(line, "<!--")
                if (p == 0) { out = out line; line = ""; break }
                out = out substr(line, 1, p - 1); line = substr(line, p + 4); incomment = 1
            }
        }
        line = out
        if (line ~ /^## /) {
            on = (index(substr(line, 4), h) == 1)
            next
        }
        if (on) print line
    }' | awk '
    { a[NR] = $0 }
    END {
        s = 1; e = NR
        while (s <= e && a[s] ~ /^[ \t]*$/) s++
        while (e >= s && a[e] ~ /^[ \t]*$/) e--
        if (s > e) exit
        if (s == e) { t = a[s]; gsub(/[ \t]/, "", t); if (t == "なし" || t == "なし。") exit }
        for (i = s; i <= e; i++) print a[i]
    }'
