#!/usr/bin/env bash
# EJDict-hand(英和辞書。CC0)の見出しのファイル(src/a.txt〜z.txt)を、決まった版(コミット)で取得する。
#
# 使い方: scripts/fetch/ejdict.sh [出力先]
#   出力先の既定は work/sources/ejdict
#
# できるもの:
#   a.txt〜z.txt  見出し<TAB>意味(アルファベットごと)
#   NOTICE.txt    ライセンスの文(CC0 1.0)と、入手先・版
#
# 版は sources.toml の revision(コミットの SHA)。取得した 26 個のファイルを、名前の順につないだものの
# sha256 を、scripts/fetch/ejdict.sha256 と比べる。違えばエラーにして止める。
# 新しい版を使うときは、sources.toml の revision と、EJDICT_UPDATE=1 を付けて動かして、sha256 を直すこと。
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
out="${1:-$root/work/sources/ejdict}"
sums="$root/scripts/fetch/ejdict.sha256"
revision="$(sed -n '/^\[sources.ejdict\]/,/^\[/{s/^revision = "\([0-9a-f]\{40\}\)".*/\1/p;}' "$root/sources.toml" | head -n 1)"
if [ -z "$revision" ]; then
  echo "sources.toml の [sources.ejdict] に revision(40 桁のコミット)がありません" >&2
  exit 1
fi
base="https://raw.githubusercontent.com/kujirahand/EJDict/$revision"

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum | cut -d' ' -f1 | tr -d '\\'; }
else
  sha256() { shasum -a 256 | cut -d' ' -f1; }
fi

mkdir -p "$out"
for c in a b c d e f g h i j k l m n o p q r s t u v w x y z; do
  curl -fsSL --retry 3 -o "$out/$c.txt" "$base/src/$c.txt"
done
curl -fsSL --retry 3 -o "$out/LICENSE" "$base/LICENSE"

expected="$(awk '{print $1}' "$sums")"
actual="$(cat "$out"/[a-z].txt | sha256)"
if [ "$actual" != "$expected" ]; then
  if [ "${EJDICT_UPDATE:-0}" = 1 ]; then
    echo "$actual  a.txt..z.txt" > "$sums"
    echo "  sha256 を更新しました($actual)"
  else
    echo "sha256 が違います($actual)。取得したものが、決めた版と違います。" >&2
    echo "新しい版を使うなら、sources.toml の revision を直して、EJDICT_UPDATE=1 を付けて動かしてください" >&2
    exit 1
  fi
fi

# ライセンスの文を確かめる(CC0 でなくなっていたら、止める)
if ! head -n 3 "$out/LICENSE" | grep -q "CC0 1.0 Universal" && ! grep -q "CC0 1.0 Universal" "$out/LICENSE"; then
  echo "LICENSE が CC0 1.0 ではありません。ライセンスが変わっていないか、確かめてください" >&2
  exit 1
fi
{
  echo "EJDict-hand(英和辞書。見出しの英単語だけを使う)"
  echo "入手先: https://github.com/kujirahand/EJDict (版 $revision)"
  echo "ライセンス: CC0 1.0 Universal(パブリックドメイン。著作権を主張しない)"
  echo
  echo "このデータは、Creative Commons CC0 1.0 Universal の下で、著作権と関連する権利を放棄して公開されている。"
  echo "(全文は、取得した LICENSE ファイルにある)"
} > "$out/NOTICE.txt"
echo "完了"
