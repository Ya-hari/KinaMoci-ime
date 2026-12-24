#!/usr/bin/env bash
# 学習したモデル(train.py の export/step-NNNNNNN)を、zenz-form で使える gguf(Q5_K_M)に直す。VM で動かす。
#
# 使い方: experiments/zenz-train/to_gguf.sh <モデルのフォルダ> <名前>
#   → work/zenz-train/gguf/<名前>-Q5_K_M.gguf
#
# 先に README.md の「VM の準備」をしておくこと(venv、llama.cpp、llama-quantize)。
# 公式の gguf(work/models/zenz-v3.2-xsmall-gguf/ggml-model-Q5_K_M.gguf)と、設定・テンソルの形・
# 量子化の種類が同じかを確かめる。違えば止まる。量子化の種類は、テンソルごとに公式に合わせる(to_gguf.py)。
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
work="${ZT_WORK:-$root/work/zenz-train}"
model="${1:?モデルのフォルダを指定してください}"
name="${2:?名前を指定してください}"
official="${ZT_OFFICIAL:-$root/work/models/zenz-v3.2-xsmall-gguf/ggml-model-Q5_K_M.gguf}"
py="$work/venv/bin/python"
quantize="$work/llama.cpp/build/bin/llama-quantize"

for f in "$py" "$quantize" "$official" "$model/model.safetensors"; do
  if [ ! -e "$f" ]; then
    echo "$f がありません" >&2
    exit 1
  fi
done

mkdir -p "$work/gguf"
f32="$work/gguf/$name-f32.gguf"
q="$work/gguf/$name-Q5_K_M.gguf"
"$py" "$here/to_gguf.py" "$work/llama.cpp" "$model" "$f32" --like "$official"
types="$work/gguf/$name-types.txt"
# shellcheck disable=SC2046  # 出力は「--output-tensor-type q6_k --token-embedding-type q5_k」のような選択肢
"$quantize" $("$py" "$here/to_gguf.py" --types-file "$work/llama.cpp" "$official" "$types") \
  --tensor-type-file "$types" "$f32" "$q" Q5_K_M > "$work/gguf/$name-quantize.log" 2>&1
"$py" "$here/to_gguf.py" --check-types "$work/llama.cpp" "$q" "$official"
rm -f "$f32"
echo "$q"
