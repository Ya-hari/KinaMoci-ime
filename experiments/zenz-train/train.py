#!/usr/bin/env python3
"""zenz を追加で学習する。Kaggle の T4 ×2 で、torchrun から動かす(README.md)。

    torchrun --standalone --nproc_per_node=2 train.py config.json

- データは prepare.py の出力(meta.json の format が zenz-train-v1)。入力の下から探す
- 入力の形は zenz v3: `\\uEE02文脈\\uEE00カタカナ\\uEE01表記</s>`。文脈が空なら `\\uEE02` は付けない。
  始まりの印(BOS)は付けない(gguf の add_bos_token が False なので、zenz-form の推論と同じ)。
  損失は、表記と `</s>` だけで数える
- チェックポイント: `out_dir/ckpt/step-NNNNNNN/state.pt`。決めた時間ごとと、終わる前に書き、直近の 2 つだけ残す。
  始めるときは、`resume_globs` の中で一番進んだものから続ける(前の回の出力を入力に足せば、そこから続く)
- 時間の上限(`time_limit_hours`)に達したら、保存して、正常に終わる
- 書き出し: `out_dir/export/step-NNNNNNN/`(transformers の形。VM で gguf に直す)
"""

import glob
import gzip
import json
import math
import os
import random
import shutil
import sys
import time
from pathlib import Path

import torch
import torch.distributed as dist
from torch.nn.parallel import DistributedDataParallel as DDP

DEFAULTS = {
    "model_dir": "/tmp/zenz-base",  # ノートブックが Hugging Face から取って置く
    "data_globs": ["/kaggle/input/**/meta.json"],
    "out_dir": "/kaggle/working",
    "resume_globs": ["/kaggle/input/**/ckpt/step-*/state.pt", "/kaggle/working/ckpt/step-*/state.pt"],
    "work_dir": "/tmp/zenz-train",  # トークンにしたデータ(出力には残さない)
    "smoke": False,
    "smoke_train": 200_000,
    "train_limit": 0,  # 0 なら全部。正の数なら、先頭からその件数だけ使う
    # 蒸留: 元のモデルを固定した「先生」にして、出力の位置で KL を足す。0 なら使わない
    "distill_alpha": 0.0,  # loss = (1 - α)·CE + α·KL(先生 ‖ 生徒)
    "distill_temp": 1.0,
    "export_every_steps": 0,  # 0 なら使わない。正の数なら、その step ごとにも書き出す
    "eval_at_start": False,  # 学習の前に val を測る
    "time_limit_hours": 11.0,
    "save_every_min": 30,
    "export_every_min": 120,
    "keep_ckpt": 2,
    "epochs": 1,
    "batch_size": 128,  # GPU 1 枚あたり
    "max_len": 256,
    "lr": 1e-4,
    "min_lr_ratio": 0.1,
    "warmup_steps": 300,
    "weight_decay": 0.01,
    "grad_clip": 1.0,
    # 元のモデルは、dropout 0.1 の学習モードにすると loss が 0.15 → 4.2 に上がる(dropout なしで学習されたらしい)。
    # 追加学習でも 0 にする
    "dropout": 0.0,
    "eval_every": 1000,
    "val_loss_samples": 5000,
    "val_exact_samples": 300,
    "seed": 1234,
    "log_every": 50,
}

TAG_CONTEXT, TAG_INPUT, TAG_OUTPUT = "\uee02", "\uee00", "\uee01"
PAD_ID = 1
CUDA = torch.cuda.is_available()  # GPU がなければ CPU で動く(VM で小さく試すため)


def amp():
    return torch.autocast("cuda", dtype=torch.float16) if CUDA else torch.autocast("cpu", enabled=False)


def prompt_of(row):
    c = row["c"].replace(" ", "\u3000")
    k = row["k"].replace(" ", "\u3000")
    return (TAG_CONTEXT + c if c else "") + TAG_INPUT + k + TAG_OUTPUT


class Run:
    def __init__(self, cfg):
        self.cfg = cfg
        self.rank = int(os.environ.get("RANK", 0))
        self.world = int(os.environ.get("WORLD_SIZE", 1))
        self.local = int(os.environ.get("LOCAL_RANK", 0))
        self.main = self.rank == 0
        self.start = time.time()
        self.out = Path(cfg["out_dir"])
        self.logf = None
        if self.main:
            self.out.mkdir(parents=True, exist_ok=True)
            self.logf = open(self.out / "log.jsonl", "a", encoding="utf-8")

    def log(self, msg, **rec):
        if not self.main:
            return
        print(msg, flush=True)
        if rec:
            rec["time"] = round(time.time() - self.start, 1)
            self.logf.write(json.dumps(rec, ensure_ascii=False) + "\n")
            self.logf.flush()

    def hours(self):
        return (time.time() - self.start) / 3600


def find_data(cfg):
    for pattern in cfg["data_globs"]:
        for meta in sorted(glob.glob(pattern, recursive=True)):
            try:
                m = json.loads(Path(meta).read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if m.get("format") == "zenz-train-v1":
                return Path(meta).parent, m
    sys.exit("学習のデータ(meta.json の format が zenz-train-v1)が、入力に見つかりません")


def read_jsonl(path):
    path = Path(path)
    if not path.exists() and path.with_suffix("").exists():  # 上げたときに展開された .jsonl
        path = path.with_suffix("")
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as f:
        return [json.loads(line) for line in f]


def check_tokenizers(run, model_dir, rows):
    """速いトークナイザーが、元の(遅い)ものと同じ ID を出すか確かめる。違えば遅いほうを使う。"""
    from transformers import AutoTokenizer, GPT2Tokenizer

    slow = GPT2Tokenizer.from_pretrained(model_dir)
    try:
        fast = AutoTokenizer.from_pretrained(model_dir, use_fast=True)
    except Exception as e:  # noqa: BLE001
        run.log(f"速いトークナイザーが使えない({e})。遅いほうを使う")
        return slow
    bad = 0
    for r in rows[:2000]:
        for text in (prompt_of(r), r["o"]):
            if slow(text, add_special_tokens=False).input_ids != fast(text, add_special_tokens=False).input_ids:
                bad += 1
    run.log(f"トークナイザーの確かめ: 違い {bad} 件 / {min(2000, len(rows)) * 2}", tokenizer_mismatch=bad)
    return fast if bad == 0 else slow


def tokenize(run, tok, rows, max_len, eos):
    prompts = tok([prompt_of(r) for r in rows], add_special_tokens=False).input_ids
    outs = tok([r["o"] for r in rows], add_special_tokens=False).input_ids
    seqs, plens, dropped = [], [], 0
    for p, o in zip(prompts, outs):
        ids = p + o + [eos]
        if len(ids) > max_len:
            dropped += 1
            continue
        seqs.append(torch.tensor(ids, dtype=torch.int16))
        plens.append(len(p))
    return seqs, plens, dropped


def load_data(run, cfg):
    """rank 0 がトークンにして work_dir に置き、ほかの rank はそれを読む。"""
    work = Path(cfg["work_dir"])
    limit = cfg["smoke_train"] if cfg["smoke"] else cfg["train_limit"]
    cache = work / (f"tokens-{limit}.pt" if limit else "tokens.pt")
    if run.main and not cache.exists():
        data_dir, meta = find_data(cfg)
        run.log(f"データ: {data_dir}(train {meta['train']}、val {meta['val']})")
        train_rows = []
        for name in meta["train_files"]:
            train_rows += read_jsonl(data_dir / name)
            if limit and len(train_rows) >= limit:
                break
        if limit:
            train_rows = train_rows[:limit]
        val_rows = read_jsonl(data_dir / "val.jsonl.gz")
        tok = check_tokenizers(run, cfg["model_dir"], train_rows)
        eos = tok.convert_tokens_to_ids("</s>")
        t0 = time.time()
        tr = tokenize(run, tok, train_rows, cfg["max_len"], eos)
        va = tokenize(run, tok, val_rows, cfg["max_len"], eos)
        run.log(
            f"トークンにした: train {len(tr[0])}(長すぎて除いた {tr[2]})、val {len(va[0])}、{time.time() - t0:.0f} 秒",
            train=len(tr[0]),
            train_dropped=tr[2],
            val=len(va[0]),
        )
        work.mkdir(parents=True, exist_ok=True)
        tmp = cache.with_suffix(".tmp")
        torch.save(
            {
                "train": tr[:2],
                "val": va[:2],
                "val_rows": val_rows[: cfg["val_exact_samples"]],
                "eos": eos,
                "data_meta": meta,
            },
            tmp,
        )
        tmp.rename(cache)
    if run.world > 1:
        dist.barrier()
    return torch.load(cache, weights_only=False)


def batches_for_epoch(lengths, epoch, cfg, world):
    """長さの近いものをまとめて、詰め物を減らす。並びは seed と epoch で決まる。"""
    rng = random.Random(f"{cfg['seed']}:{epoch}")
    idx = list(range(len(lengths)))
    rng.shuffle(idx)
    gb = cfg["batch_size"] * world
    chunk = gb * 50
    out = []
    for k in range(0, len(idx), chunk):
        part = sorted(idx[k : k + chunk], key=lambda i: lengths[i])
        out += [part[j : j + gb] for j in range(0, len(part) - gb + 1, gb)]
    rng.shuffle(out)
    return out


def collate(seqs, plens, ids, device):
    n = max(len(seqs[i]) for i in ids)
    x = torch.full((len(ids), n), PAD_ID, dtype=torch.long)
    y = torch.full((len(ids), n), -100, dtype=torch.long)
    mask = torch.zeros((len(ids), n), dtype=torch.long)
    for row, i in enumerate(ids):
        s = seqs[i].long()
        x[row, : len(s)] = s
        y[row, plens[i] : len(s)] = s[plens[i] :]
        mask[row, : len(s)] = 1
    return x.to(device, non_blocking=True), y.to(device, non_blocking=True), mask.to(device, non_blocking=True)


def lr_at(step, total, cfg):
    if step < cfg["warmup_steps"]:
        return cfg["lr"] * (step + 1) / cfg["warmup_steps"]
    p = min(1.0, (step - cfg["warmup_steps"]) / max(1, total - cfg["warmup_steps"]))
    lo = cfg["lr"] * cfg["min_lr_ratio"]
    return lo + (cfg["lr"] - lo) * 0.5 * (1 + math.cos(math.pi * p))


def latest_checkpoint(cfg):
    found = []
    for pattern in cfg["resume_globs"]:
        for p in glob.glob(pattern, recursive=True):
            try:
                step = int(Path(p).parent.name.split("-")[1])
            except (IndexError, ValueError):
                continue
            found.append((step, p))
    return max(found) if found else None


@torch.no_grad()
def val_loss(run, model, data, cfg, device):
    seqs, plens = data["val"]
    n = min(cfg["val_loss_samples"], len(seqs))
    ids = list(range(run.rank, n, run.world))
    total = torch.zeros(2, device=device)
    model.eval()
    for k in range(0, len(ids), cfg["batch_size"]):
        x, y, m = collate(seqs, plens, ids[k : k + cfg["batch_size"]], device)
        with amp():
            logits = model(input_ids=x, attention_mask=m).logits
        lf = torch.nn.functional.cross_entropy(
            logits[:, :-1].float().reshape(-1, logits.size(-1)), y[:, 1:].reshape(-1), ignore_index=-100, reduction="sum"
        )
        total[0] += lf
        total[1] += (y[:, 1:] != -100).sum()
    if run.world > 1:
        dist.all_reduce(total)
    model.train()
    return (total[0] / total[1].clamp(min=1)).item()


@torch.no_grad()
def val_exact(run, model, data, tok_dir, device):
    """検証用の文の一部を、貪欲法で変換して、完全に一致した割合を見る(rank 0 だけ)。"""
    from transformers import AutoTokenizer

    tok = AutoTokenizer.from_pretrained(tok_dir)
    eos = data["eos"]
    model.eval()
    hit = {"all": [0, 0], "ctx": [0, 0], "noctx": [0, 0], "frag": [0, 0]}
    for r in data["val_rows"]:
        ids = tok(prompt_of(r), add_special_tokens=False, return_tensors="pt").input_ids.to(device)
        out = model.generate(
            ids,
            attention_mask=torch.ones_like(ids),
            max_new_tokens=len(r["o"]) * 2 + 10,
            do_sample=False,
            eos_token_id=eos,
            pad_token_id=PAD_ID,
        )
        text = tok.decode(out[0, ids.shape[1] :].tolist(), skip_special_tokens=False)
        text = text.split("</s>")[0].replace("\u3000", " ")
        ok = int(text == r["o"])
        for key in ["all", "ctx" if r["c"] else "noctx"] + (["frag"] if r["f"] else []):
            hit[key][0] += ok
            hit[key][1] += 1
    model.train()
    return {k: round(a / b, 4) if b else None for k, (a, b) in hit.items()}


def train_loss(model, teacher, x, y, m, cfg):
    """CE と、蒸留の KL を混ぜた loss。返すのは (loss, ce, kl)。"""
    if teacher is None:
        return model(input_ids=x, attention_mask=m, labels=y).loss, None, None
    logits = model(input_ids=x, attention_mask=m).logits[:, :-1]
    with torch.no_grad():
        t_logits = teacher(input_ids=x, attention_mask=m).logits[:, :-1]
    tgt = y[:, 1:]
    sel = tgt != -100
    s = logits[sel].float()
    t = t_logits[sel].float()
    ce = torch.nn.functional.cross_entropy(s, tgt[sel])
    T = cfg["distill_temp"]
    kl = torch.nn.functional.kl_div(
        torch.log_softmax(s / T, -1), torch.log_softmax(t / T, -1), log_target=True, reduction="batchmean"
    ) * (T * T)
    a = cfg["distill_alpha"]
    return (1 - a) * ce + a * kl, ce.detach(), kl.detach()


def save_checkpoint(run, model, opt, scaler, state, cfg):
    d = run.out / "ckpt" / f"step-{state['step']:07d}"
    tmp = d.with_name(d.name + ".tmp")
    shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir(parents=True)
    torch.save(
        {
            "model": model.state_dict(),
            "opt": opt.state_dict(),
            "scaler": scaler.state_dict(),
            "state": state,
            "cfg": cfg,
            "rng": {"python": random.getstate(), "torch": torch.get_rng_state()},
        },
        tmp / "state.pt",
    )
    shutil.rmtree(d, ignore_errors=True)
    tmp.rename(d)
    olds = sorted((run.out / "ckpt").glob("step-???????"))
    for old in olds[: -cfg["keep_ckpt"]]:
        shutil.rmtree(old, ignore_errors=True)
    run.log(f"保存した: {d}", event="ckpt", step=state["step"])


def export(run, model, cfg, state, info):
    d = run.out / "export" / f"step-{state['step']:07d}"
    model.save_pretrained(d, safe_serialization=True)
    for name in ("vocab.json", "merges.txt", "tokenizer_config.json", "special_tokens_map.json", "generation_config.json"):
        src = Path(cfg["model_dir"]) / name
        if src.exists():
            shutil.copy(src, d / name)
    (d / "train-info.json").write_text(json.dumps(info | {"state": state}, ensure_ascii=False, indent=2), encoding="utf-8")
    (d / "README.md").write_text(
        "# zenz-v3.2-xsmall の追加学習(KinaMoci の実験)\n\n"
        f"- 元のモデル: {info['base_repo']}(revision {info['base_revision']})、CC BY-SA 4.0\n"
        "- 追加の学習のデータ: Wikipedia 日本語版の文から作った(CC BY-SA 4.0)\n"
        "- このモデルのライセンス: **CC BY-SA 4.0**(元のモデルの改変物)\n"
        "- 実験のためのもので、製品には入っていない\n",
        encoding="utf-8",
    )
    run.log(f"書き出した: {d}", event="export", step=state["step"])


def main():
    cfg = dict(DEFAULTS)
    if len(sys.argv) > 1:
        cfg |= json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    run = Run(cfg)
    if run.world > 1:
        dist.init_process_group("nccl" if CUDA else "gloo")
    if CUDA:
        torch.cuda.set_device(run.local)
    device = torch.device("cuda", run.local) if CUDA else torch.device("cpu")
    torch.manual_seed(cfg["seed"] + run.rank)
    random.seed(cfg["seed"] + run.rank)

    import transformers
    from transformers import GPT2LMHeadModel

    run.log(
        f"torch {torch.__version__}、transformers {transformers.__version__}、{torch.cuda.get_device_name(device) if CUDA else "CPU"} ×{run.world}",
        event="start",
        torch=torch.__version__,
        transformers=transformers.__version__,
        world=run.world,
        cfg=cfg,
    )
    data = load_data(run, cfg)
    seqs, plens = data["train"]
    lengths = [len(s) for s in seqs]
    steps_per_epoch = len(lengths) // (cfg["batch_size"] * run.world)
    total = steps_per_epoch * cfg["epochs"]

    p = cfg["dropout"]
    model = GPT2LMHeadModel.from_pretrained(
        cfg["model_dir"], dtype=torch.float32, attn_pdrop=p, resid_pdrop=p, embd_pdrop=p
    ).to(device)
    decay = [p for n, p in model.named_parameters() if p.dim() >= 2]
    no_decay = [p for n, p in model.named_parameters() if p.dim() < 2]
    opt = torch.optim.AdamW(
        [{"params": decay, "weight_decay": cfg["weight_decay"]}, {"params": no_decay, "weight_decay": 0.0}],
        lr=cfg["lr"],
        betas=(0.9, 0.98),
        fused=CUDA,
    )
    scaler = torch.amp.GradScaler("cuda", enabled=CUDA)
    state = {"step": 0, "epoch": 0, "pos": 0, "tokens": 0, "total": total}

    ck = latest_checkpoint(cfg)
    if ck:
        blob = torch.load(ck[1], map_location=device, weights_only=False)
        model.load_state_dict(blob["model"])
        opt.load_state_dict(blob["opt"])
        scaler.load_state_dict(blob["scaler"])
        state = blob["state"]
        if state["total"] != total:
            run.log(f"注意: 全体の step の数が前の回({state['total']})と違う({total})。前の回の値で続ける")
            total = state["total"]
        random.setstate(blob["rng"]["python"])
        torch.set_rng_state(blob["rng"]["torch"])
        run.log(f"続きから始める: {ck[1]}(step {state['step']})", event="resume", step=state["step"], path=ck[1])
        del blob
    else:
        run.log("最初から始める", event="fresh")
    run.log(f"1 周 {steps_per_epoch} step、全体 {total} step", steps_per_epoch=steps_per_epoch, total=total)

    teacher = None
    if cfg["distill_alpha"] > 0:
        teacher = GPT2LMHeadModel.from_pretrained(cfg["model_dir"], dtype=torch.float32).to(device).eval()
        for q in teacher.parameters():
            q.requires_grad_(False)
        run.log(f"蒸留を使う: α {cfg['distill_alpha']}、温度 {cfg['distill_temp']}", event="distill")

    raw = model
    if run.world > 1:
        model = DDP(model, device_ids=[run.local] if CUDA else None)
    model.train()

    info = {
        "base_repo": cfg.get("base_repo", ""),
        "base_revision": cfg.get("base_revision", ""),
        "data_seed": data["data_meta"].get("seed"),
        "data_train": data["data_meta"].get("train"),
    }
    last_save = last_export = time.time()
    t_log, tok_log = time.time(), 0
    stop = False
    if cfg["eval_at_start"] and state["step"] == 0:
        vl = val_loss(run, model, data, cfg, device)
        ex = val_exact(run, raw, data, cfg["model_dir"], device) if run.main else None
        run.log(f"  学習の前: val loss {vl:.4f} 一致 {ex}", event="val", step=0, val_loss=round(vl, 5), exact=ex)
        if run.world > 1:
            dist.barrier()
    while state["epoch"] < cfg["epochs"] and not stop:
        plan = batches_for_epoch(lengths, state["epoch"], cfg, run.world)[:steps_per_epoch]
        while state["pos"] < len(plan):
            gbatch = plan[state["pos"]]
            mine = gbatch[run.rank :: run.world]
            x, y, m = collate(seqs, plens, mine, device)
            for g in opt.param_groups:
                g["lr"] = lr_at(state["step"], total, cfg)
            with amp():
                loss, ce, kl = train_loss(model, teacher, x, y, m, cfg)
            opt.zero_grad(set_to_none=True)
            scaler.scale(loss).backward()
            scaler.unscale_(opt)
            torch.nn.utils.clip_grad_norm_(model.parameters(), cfg["grad_clip"])
            scaler.step(opt)
            scaler.update()
            state["step"] += 1
            state["pos"] += 1
            n_tok = int(m.sum()) * run.world
            state["tokens"] += n_tok
            tok_log += n_tok

            if state["step"] % cfg["log_every"] == 0:
                dt = time.time() - t_log
                extra = f" (ce {ce.item():.4f} kl {kl.item():.4f})" if teacher is not None else ""
                run.log(
                    f"step {state['step']}/{total} loss {loss.item():.4f}{extra} lr {opt.param_groups[0]['lr']:.2e} "
                    f"{tok_log / dt:.0f} tok/s {run.hours():.2f} h",
                    step=state["step"],
                    loss=round(loss.item(), 5),
                    **({"ce": round(ce.item(), 5), "kl": round(kl.item(), 6)} if teacher is not None else {}),
                    lr=opt.param_groups[0]["lr"],
                    tok_s=round(tok_log / dt),
                    hours=round(run.hours(), 3),
                )
                t_log, tok_log = time.time(), 0

            if state["step"] % cfg["eval_every"] == 0:
                vl = val_loss(run, model, data, cfg, device)
                ex = val_exact(run, raw, data, cfg["model_dir"], device) if run.main else None
                run.log(f"  val loss {vl:.4f} 一致 {ex}", event="val", step=state["step"], val_loss=round(vl, 5), exact=ex)
                if run.world > 1:
                    dist.barrier()

            # 時間の上限と、保存の時を、全部の rank でそろえる
            flags = torch.tensor(
                [
                    run.hours() >= cfg["time_limit_hours"],
                    time.time() - last_save >= cfg["save_every_min"] * 60,
                    time.time() - last_export >= cfg["export_every_min"] * 60
                    or (cfg["export_every_steps"] > 0 and state["step"] % cfg["export_every_steps"] == 0),
                ],
                device=device,
                dtype=torch.int32,
            )
            if run.world > 1:
                dist.broadcast(flags, 0)
            if flags[0]:
                run.log(f"時間の上限({cfg['time_limit_hours']} h)に達した", event="time_limit", step=state["step"])
                stop = True
                break
            if flags[1] and run.main:
                save_checkpoint(run, raw, opt, scaler, state, cfg)
            if flags[2] and run.main:
                export(run, raw, cfg, state, info)
            if flags[1]:
                last_save = time.time()
            if flags[2]:
                last_export = time.time()
        if not stop:
            state["epoch"] += 1
            state["pos"] = 0

    vl = val_loss(run, model, data, cfg, device)
    ex = val_exact(run, raw, data, cfg["model_dir"], device) if run.main else None
    run.log(f"終わり: val loss {vl:.4f} 一致 {ex}", event="end", step=state["step"], val_loss=round(vl, 5), exact=ex)
    if run.main:
        save_checkpoint(run, raw, opt, scaler, state, cfg)
        export(run, raw, cfg, state, info)
        (run.out / "export" / "LATEST").write_text(f"step-{state['step']:07d}\n", encoding="utf-8")
    if run.world > 1:
        dist.barrier()
        dist.destroy_process_group()


if __name__ == "__main__":
    main()
