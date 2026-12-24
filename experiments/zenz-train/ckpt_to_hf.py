#!/usr/bin/env python3
"""train.py のチェックポイント(ckpt/step-NNNNNNN/state.pt)を、transformers の形に直す(VM で使う)。

    venv/bin/python ckpt_to_hf.py <state.pt> <元のモデルのフォルダ> <出力のフォルダ>

書き出し(export/)は 2 時間ごとなので、その間のチェックポイントを測りたいときに使う。
できたフォルダは、to_gguf.sh にそのまま渡せる。
"""

import shutil
import sys
from pathlib import Path

import torch
from transformers import GPT2LMHeadModel


def main():
    state, base, out = (Path(a) for a in sys.argv[1:4])
    blob = torch.load(state, map_location="cpu", weights_only=False)
    model = GPT2LMHeadModel.from_pretrained(base, dtype=torch.float32)
    model.load_state_dict(blob["model"])
    model.save_pretrained(out, safe_serialization=True)
    for name in ("vocab.json", "merges.txt", "tokenizer_config.json", "special_tokens_map.json", "generation_config.json"):
        if (base / name).exists():
            shutil.copy(base / name, out / name)
    print(f"{out}(step {blob['state']['step']})")


if __name__ == "__main__":
    main()
