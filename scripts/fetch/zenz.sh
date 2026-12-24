#!/usr/bin/env bash
# zenz(かな漢字変換のモデル。CC BY-SA 4.0)を、決まった版(コミット)で取得する。
#
# 使い方: scripts/fetch/zenz.sh xsmall|small [出力先]
#   出力先の既定は work/sources/zenz-xsmall か work/sources/zenz-small
#
# できるもの:
#   model.gguf   モデルの重み(配布元のファイルのまま。xsmall は約 21 MB、small は約 74 MB)
#   NOTICE.txt   入手先・版・ライセンスの表示
#
# 版は sources.toml の revision(コミットの SHA)。sha256 を scripts/fetch/zenz.sha256 と比べ、違えば止める。
# 新しい版を使うときは、revision と sha256 を直し、配布元のライセンスを読み直すこと。
set -euo pipefail

size="${1:-}"
case "$size" in
  xsmall | small) ;;
  *)
    echo "使い方: scripts/fetch/zenz.sh xsmall|small [出力先]" >&2
    exit 2
    ;;
esac
id="zenz-$size"
root="$(cd "$(dirname "$0")/../.." && pwd)"
out="${2:-$root/work/sources/$id}"
revision="$(sed -n "/^\[sources.$id\]/,/^\[/{s/^revision = \"\([0-9a-f]\{40\}\)\".*/\1/p;}" "$root/sources.toml" | head -n 1)"
expected="$(awk -v id="$id" '$2 == id {print $1}' "$root/scripts/fetch/zenz.sha256")"
if [ -z "$revision" ] || [ -z "$expected" ]; then
  echo "sources.toml の [sources.$id] の revision か、zenz.sha256 の $id がありません" >&2
  exit 1
fi
repo="https://huggingface.co/Miwa-Keita/zenz-v3.2-$size-gguf"

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum | cut -d' ' -f1; }
else
  sha256() { shasum -a 256 | cut -d' ' -f1; }
fi

mkdir -p "$out"
# ライセンスの表示を確かめる(変わっていたら、止める)
readme="$(curl -fsSL --retry 3 "$repo/raw/$revision/README.md")"
if ! printf '%s\n' "$readme" | tr -d '\r' | grep -qx "license: cc-by-sa-4.0"; then
  echo "配布元の README の license が cc-by-sa-4.0 ではありません。ライセンスを確かめてください" >&2
  exit 1
fi

if [ ! -f "$out/model.gguf" ] || [ "$(sha256 < "$out/model.gguf")" != "$expected" ]; then
  curl -fsSL --retry 3 -o "$out/model.gguf.part" "$repo/resolve/$revision/ggml-model-Q5_K_M.gguf"
  actual="$(sha256 < "$out/model.gguf.part")"
  if [ "$actual" != "$expected" ]; then
    rm -f "$out/model.gguf.part"
    echo "sha256 が違います($actual)。取得したものが、決めた版と違います。" >&2
    exit 1
  fi
  mv "$out/model.gguf.part" "$out/model.gguf"
fi

cat > "$out/NOTICE.txt" <<NOTICE
zenz-v3.2-$size(かな漢字変換のモデル。GGUF、Q5_K_M)

作者: Keita Miwa
入手先: $repo (版 $revision)
ライセンス: Creative Commons 表示-継承 4.0 国際(CC BY-SA 4.0)
  https://creativecommons.org/licenses/by-sa/4.0/legalcode.ja
変更: なし(ファイルの名前だけを変えています)

このモデルは、KinaMoci のコード(MIT OR Apache-2.0)とは別のライセンスです。
モデルを改変して配るときは、同じライセンス(CC BY-SA 4.0)で配る必要があります。無保証です。

前の版(zenz-v2.5)の説明には、ku-nlp/gpt2-small-japanese-char(CC BY-SA 4.0)を使ったとあります。
  https://huggingface.co/ku-nlp/gpt2-small-japanese-char
この版(v3.2)の説明には、書かれていません。
NOTICE
echo "完了: $out"
