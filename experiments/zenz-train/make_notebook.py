#!/usr/bin/env python3
"""Kaggle に取り込むノートブック(zenz-train.ipynb)を、train.py から作る。

    python3 experiments/zenz-train/make_notebook.py work/zenz-train/kaggle/zenz-train.ipynb

train.py の中身は、ノートブックの中に写す(Kaggle では、ノートブック 1 つを取り込めば動く)。
トークンや秘密のものは使わない。
"""

import json
import sys
from pathlib import Path

BASE_REPO = "Miwa-Keita/zenz-v3.2-xsmall"
BASE_REVISION = "a5985b590c984e71d7d6088551aaec557508d4d2"
BASE_SHA256 = "bb4ac2c9ee3bfd29ff3d1fdff805679f52699ab6d5829b67c7a3f6ff827ff56a"  # model.safetensors

INTRO = f"""# zenz-v3.2-xsmall の追加学習(KinaMoci の実験)

- 設定: **Accelerator は GPU T4 ×2**、**Internet はオン**(元のモデルを Hugging Face から取る)
- 入力: データセット(prepare.py の出力。meta.json があるもの)。続きから回すときは、前の回の出力も入力に足す
- 元のモデル: [{BASE_REPO}](https://huggingface.co/{BASE_REPO})(revision `{BASE_REVISION}`)、CC BY-SA 4.0
- 学習のデータは Wikipedia 日本語版から作ったもの(CC BY-SA 4.0)。学習したモデルも **CC BY-SA 4.0**
- 下の「設定」のセルだけを変えて、Save Version → Save & Run All で回す
"""

CONFIG = f"""# 設定(ここだけ変える)
SMOKE = True              # 最初の 1 回は True(20 万件、30 分)。本番は False
TIME_LIMIT_HOURS = 0.5    # 本番は 11.0(Kaggle の 12 時間より前に、保存して終わる)
SAVE_EVERY_MIN = 10       # 本番は 30
EXPORT_EVERY_MIN = 20     # 本番は 120
EVAL_EVERY = 200          # 本番は 1000

import json
cfg = {{
    "base_repo": "{BASE_REPO}",
    "base_revision": "{BASE_REVISION}",
    "smoke": SMOKE,
    "time_limit_hours": TIME_LIMIT_HOURS,
    "save_every_min": SAVE_EVERY_MIN,
    "export_every_min": EXPORT_EVERY_MIN,
    "eval_every": EVAL_EVERY,
    "epochs": 3 if SMOKE else 1,
}}
with open("/kaggle/working/config.json", "w") as f:
    json.dump(cfg, f, indent=2)
print(cfg)
"""

FETCH = f"""# 元のモデルを、コミットのハッシュで固定して取り、重みのハッシュを確かめる
import hashlib
from huggingface_hub import snapshot_download

path = snapshot_download("{BASE_REPO}", revision="{BASE_REVISION}", local_dir="/tmp/zenz-base")
h = hashlib.sha256(open(path + "/model.safetensors", "rb").read()).hexdigest()
assert h == "{BASE_SHA256}", h
print("元のモデル:", path, h)
"""

RUN = """import torch, subprocess
n = torch.cuda.device_count()
print("GPU:", n)
!nvidia-smi --query-gpu=name,memory.total --format=csv
!torchrun --standalone --nproc_per_node={n} /kaggle/working/train.py /kaggle/working/config.json
"""

SUMMARY = """# 結果のまとめ(VM に持っていくのは export/ の一番新しいもの)
import json, os
for line in open("/kaggle/working/log.jsonl"):
    r = json.loads(line)
    if r.get("event") in ("start", "resume", "fresh", "val", "time_limit", "end", "export"):
        r.pop("cfg", None)
        print(r)
!ls -la /kaggle/working/ckpt /kaggle/working/export
!du -sh /kaggle/working
"""


def code(src):
    return {"cell_type": "code", "metadata": {}, "execution_count": None, "outputs": [], "source": src.splitlines(True)}


def markdown(src):
    return {"cell_type": "markdown", "metadata": {}, "source": src.splitlines(True)}


def main():
    out = Path(sys.argv[1] if len(sys.argv) > 1 else "work/zenz-train/kaggle/zenz-train.ipynb")
    train = (Path(__file__).parent / "train.py").read_text(encoding="utf-8")
    nb = {
        "cells": [
            markdown(INTRO),
            code(CONFIG),
            code("%%writefile /kaggle/working/train.py\n" + train),
            code(FETCH),
            code(RUN),
            code(SUMMARY),
        ],
        "metadata": {
            "kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
            "language_info": {"name": "python"},
            "kaggle": {"accelerator": "nvidiaTeslaT4", "isInternetEnabled": True, "isGpuEnabled": True},
        },
        "nbformat": 4,
        "nbformat_minor": 5,
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(nb, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(out)


if __name__ == "__main__":
    main()
