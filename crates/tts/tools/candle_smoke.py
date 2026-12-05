#!/usr/bin/env python3
"""The candle smoke run: every model on candle speaks, hears, sees or plays one fixed input, so two
builds (a candle upgrade) can be compared output by output and timed. Measurement only; Python's
standard library, no packages.

  # build each side's examples into a folder of its own (a fast release profile is fine: both
  # sides use the same one)
  CARGO_TARGET_DIR=target/smoke-base cargo build --release \\
    -p filmcraft-tts -p filmcraft-speech -p filmcraft-scenes -p filmcraft-vision -p filmcraft-acestep \\
    --features filmcraft-tts/indicf5,filmcraft-speech/whisper,filmcraft-scenes/model,filmcraft-vision/model,filmcraft-acestep/model \\
    --example smoke_tts --example smoke_speech --example smoke_scenes --example smoke_vision --example acestep_generate
  candle_smoke.py run target/smoke-base/release/examples target/smoke/base [step ...]
  # ... the same for the other build, then
  candle_smoke.py compare target/smoke/base target/smoke/after

`run` holds the machine's GPU lock (as `filmcraft-cli locks` shows it) for the whole run, giving
the models their own lock folder so their own lock calls do not wait on it. Models are read from
`--models` (default: the app's models folder); point it at a folder of symlinks to keep a data
folder of your own. Optional: `FILMCRAFT_BIGVGAN_DIR` (BigVGAN's release) and
`FILMCRAFT_INDICXLIT_DIR` (IndicXlit unpacked; its archive beside it is unpacked again into the
output). The fixtures (a speech clip made by Kokoro, a second voice made by VoxCPM, a clip of four
generated test patterns made with ffmpeg) are made by the first run into
`target/fixtures/candle-smoke/` and reused, so both sides read the same input. Steps: kokoro speech
voxcpm f5 bigvgan xlit openvoice scenes vision acestep.
"""
import argparse, array, fcntl, json, math, os, shutil, struct, subprocess, sys, time

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
FIX = os.path.join(REPO, "target", "fixtures", "candle-smoke")
LINE = "The quick brown fox jumps over the lazy dog, and then it rests beside the river."
STEPS = ["kokoro", "speech", "voxcpm", "f5", "bigvgan", "xlit", "openvoice", "scenes", "vision", "acestep"]
TICKS = 254016000000


def lock_dir():
    d = os.environ.get("FILMCRAFT_LOCK_DIR")
    return d or os.path.expanduser("~/Library/Application Support/FilmCraft/locks")


def hold_gpu(what):
    os.makedirs(lock_dir(), exist_ok=True)
    f = open(os.path.join(lock_dir(), "gpu.lock"), "a+")
    told = False
    while True:
        try:
            fcntl.flock(f.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            break
        except BlockingIOError:
            if not told:
                f.seek(0)
                print("waiting for the GPU:", f.read().strip(), flush=True)
                told = True
            time.sleep(2)
    f.seek(0)
    f.truncate()
    f.write(f"{os.getpid()}\t{int(time.time())}\t{what}\n")
    f.flush()
    return f


def scene_fixture():
    """Four generated patterns, 2 s each at 25 fps (cuts at frames 50, 100, 150): every frame at
    48×27 RGB for TransNetV2 and four keyframes."""
    clip = os.path.join(FIX, "scenes.mp4")
    if not os.path.exists(clip):
        ff = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y"]
        src = ["testsrc2=s=640x360:r=25:d=2", "smptehdbars=s=640x360:r=25:d=2", "mandelbrot=s=640x360:r=25",
               "life=s=640x360:r=25:mold=10:ratio=0.1:death_color=#C83232:life_color=#00ff00"]
        inputs = sum((["-f", "lavfi", "-i", s] for s in src), [])
        graph = ("[2:v]trim=duration=2,setpts=PTS-STARTPTS[m];[3:v]trim=duration=2,setpts=PTS-STARTPTS,format=yuv420p[l];"
                 "[0:v]format=yuv420p[a];[1:v]format=yuv420p[b];[m]format=yuv420p[c];[a][b][c][l]concat=n=4:v=1:a=0[v]")
        subprocess.run(ff + inputs + ["-filter_complex", graph, "-map", "[v]", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", clip], check=True)
        subprocess.run(ff + ["-i", clip, "-vf", "scale=48:27:flags=bilinear", "-f", "rawvideo", "-pix_fmt", "rgb24", os.path.join(FIX, "frames48.rgb")], check=True)
        for s in (1, 3, 5, 7):
            subprocess.run(ff + ["-ss", str(s), "-i", clip, "-frames:v", "1", os.path.join(FIX, f"key{s}.png")], check=True)


def run(a):
    os.makedirs(FIX, exist_ok=True)
    os.makedirs(a.out, exist_ok=True)
    own_locks = os.path.join(a.out, "locks")
    env = dict(os.environ, FILMCRAFT_LOCK_DIR=own_locks)
    ex = lambda n: os.path.join(a.bin, n)
    ref, other = os.path.join(FIX, "speech_en.wav"), os.path.join(FIX, "voice_b.wav")
    walls = {}

    def step(name, args):
        t = time.time()
        with open(os.path.join(a.out, f"{name}.log"), "w") as log:
            r = subprocess.run(args, env=env, stdout=log, stderr=subprocess.STDOUT)
        walls[name] = {"exit": r.returncode, "wall_s": time.time() - t}
        print(f"{name}: exit {r.returncode} in {walls[name]['wall_s']:.1f} s", flush=True)
        return r.returncode == 0

    lock = hold_gpu("candle smoke run")
    try:
        tts = os.path.join(a.out, "tts")
        for s in a.steps or STEPS:
            if s == "kokoro":
                if step(s, [ex("smoke_tts"), a.models, tts, "kokoro"]) and not os.path.exists(ref):
                    shutil.copy(os.path.join(tts, "kokoro.wav"), ref)
                    shutil.copy(os.path.join(tts, "kokoro_16k.f32"), os.path.join(FIX, "speech_en_16k.f32"))
            elif s == "speech":
                step(s, [ex("smoke_speech"), a.models, os.path.join(a.out, "speech"), os.path.join(FIX, "speech_en_16k.f32")])
            elif s == "voxcpm":
                if step(s, [ex("smoke_tts"), a.models, tts, "voxcpm", ref, LINE]) and not os.path.exists(other):
                    shutil.copy(os.path.join(tts, "voxcpm.wav"), other)
            elif s == "f5":
                step(s, [ex("smoke_tts"), a.models, tts, "f5", ref, LINE])
            elif s == "bigvgan" and os.environ.get("FILMCRAFT_BIGVGAN_DIR"):
                step(s, [ex("smoke_tts"), a.models, tts, "bigvgan", ref])
            elif s == "xlit" and os.environ.get("FILMCRAFT_INDICXLIT_DIR"):
                step(s, [ex("smoke_tts"), a.models, tts, "xlit"])
            elif s == "openvoice":
                step(s, [ex("smoke_tts"), a.models, tts, "openvoice", ref, other])
            elif s == "scenes":
                scene_fixture()
                keys = [os.path.join(FIX, f"key{k}.png") for k in (1, 3, 5, 7)]
                step(s, [ex("smoke_scenes"), a.models, os.path.join(a.out, "scenes"), os.path.join(FIX, "frames48.rgb")] + keys)
            elif s == "vision":
                step(s, [ex("smoke_vision"), a.models, os.path.join(a.out, "vision")])
            elif s == "acestep":
                for i in (1, 2):
                    step(f"acestep{i}", [ex("acestep_generate"), os.path.join(a.models, "acestep-v15-turbo"), os.path.join(a.out, f"acestep{i}.wav"),
                                         "5", "7", "calm acoustic guitar with soft piano, warm and bright", "96", "C major"])
    finally:
        lock.close()
        wf = os.path.join(a.out, "walls.json")
        prev = json.load(open(wf)) if os.path.exists(wf) else {}
        prev.update(walls)
        json.dump(prev, open(wf, "w"), indent=1)


# comparing two runs


def wav(p):
    b = open(p, "rb").read()
    i, fmt, data = 12, None, b""
    while i + 8 <= len(b):
        n = struct.unpack_from("<I", b, i + 4)[0]
        if b[i:i + 4] == b"fmt ":
            fmt = struct.unpack_from("<HHIIHH", b, i + 8)
        elif b[i:i + 4] == b"data":
            data = b[i + 8:i + 8 + n]
        i += 8 + n + (n & 1)
    if fmt and fmt[0] == 3:
        return array.array("f", data[: len(data) // 4 * 4])
    return array.array("f", (v / 32767.0 for v in array.array("h", data[: len(data) // 2 * 2])))


def f32(p):
    b = open(p, "rb").read()
    return array.array("f", b[: len(b) // 4 * 4])


def diff(a, b):
    n = min(len(a), len(b))
    if n == 0:
        return {"len": [len(a), len(b)]}
    se = sum((a[i] - b[i]) ** 2 for i in range(n)) / n
    sa = sum(a[i] ** 2 for i in range(n)) / n
    return {"len": [len(a), len(b)], "max_abs": max(abs(a[i] - b[i]) for i in range(n)), "snr_db": round(10 * math.log10(sa / se), 1) if se > 0 else "exact"}


def cos(a, b):
    na, nb = math.sqrt(sum(x * x for x in a)), math.sqrt(sum(x * x for x in b))
    return sum(x * y for x, y in zip(a, b)) / (na * nb) if na and nb else float("nan")


def compare(a):
    A, B = a.before, a.after
    j = lambda root, *p: json.load(open(os.path.join(root, *p))) if os.path.exists(os.path.join(root, *p)) else None
    both = lambda *p: os.path.exists(os.path.join(A, *p)) and os.path.exists(os.path.join(B, *p))
    P = lambda root, *p: os.path.join(root, *p)
    out = {}
    for name in ["kokoro", "voxcpm", "f5", "bigvgan", "vocos", "openvoice"]:
        if both("tts", f"{name}.wav"):
            out[f"{name}.wav"] = diff(wav(P(A, "tts", f"{name}.wav")), wav(P(B, "tts", f"{name}.wav")))
    for i in (1, 2):
        if both(f"acestep{i}.wav"):
            out[f"acestep{i}.wav"] = diff(wav(P(A, f"acestep{i}.wav")), wav(P(B, f"acestep{i}.wav")))
    x, y = j(A, "tts", "f5.json"), j(B, "tts", "f5.json")
    if x and y:
        out["f5 heard"] = {"before": x["heard"], "after": y["heard"], "cer": [x["cer"], y["cer"]], "startCer": [x["startCer"], y["startCer"]]}
    x, y = j(A, "tts", "xlit.json"), j(B, "tts", "xlit.json")
    if x and y:
        out["xlit"] = {"words changed": [w["word"] for w, v in zip(x["words"], y["words"]) if [c["text"] for c in w["candidates"]] != [c["text"] for c in v["candidates"]]],
                       "max score diff": max(abs(c["score"] - d["score"]) for w, v in zip(x["words"], y["words"]) for c, d in zip(w["candidates"], v["candidates"]))}
    x, y = j(A, "speech", "speech.json"), j(B, "speech", "speech.json")
    for id in ["whisper-base", "whisper-large-v3-turbo"]:
        if x and y and id in x and id in y:
            wa, wb = x[id]["transcript"]["words"], y[id]["transcript"]["words"]
            out[id] = {"same text": x[id]["text"] == y[id]["text"], "same heard": x[id]["heard"] == y[id]["heard"], "words": [len(wa), len(wb)],
                       "max word time diff s": max((max(abs(p["start"] - q["start"]), abs(p["end"] - q["end"])) for p, q in zip(wa, wb)), default=0) / TICKS}
    for d in ["gpu", "cpu"]:
        if both("speech", f"ecapa_{d}.f32"):
            out[f"ecapa {d} cos"] = cos(f32(P(A, "speech", f"ecapa_{d}.f32")), f32(P(B, "speech", f"ecapa_{d}.f32")))
    x, y = j(A, "scenes", "scenes.json"), j(B, "scenes", "scenes.json")
    if x and y:
        out["transnet"] = {"cuts": [x["transnet"]["cuts"], y["transnet"]["cuts"]], **diff(f32(P(A, "scenes", "transnet.f32")), f32(P(B, "scenes", "transnet.f32")))}
        sa, sb, dim = f32(P(A, "scenes", "siglip.f32")), f32(P(B, "scenes", "siglip.f32")), x["siglip"]["dim"]
        out["siglip cos"] = [round(cos(sa[k:k + dim], sb[k:k + dim]), 6) for k in range(0, len(sa), dim)]
        out["aesthetic"] = [x["aesthetic"]["scores"], y["aesthetic"]["scores"]]
        if "qwen3vl" in x and "qwen3vl" in y:
            out["qwen3vl same answer"] = x["qwen3vl"]["answer"] == y["qwen3vl"]["answer"]
    x, y = j(A, "vision", "vision.json"), j(B, "vision", "vision.json")
    if x and y:
        for d in ["gpu", "cpu"]:
            if both("vision", f"sam_{d}.u8"):
                ma, mb = open(P(A, "vision", f"sam_{d}.u8"), "rb").read(), open(P(B, "vision", f"sam_{d}.u8"), "rb").read()
                inter = sum(1 for p, q in zip(ma, mb) if p > 127 and q > 127)
                union = sum(1 for p, q in zip(ma, mb) if p > 127 or q > 127)
                out[f"sam {d} iou"] = inter / union if union else 1.0
            if both("vision", f"depth_{d}.f32"):
                out[f"depth {d}"] = diff(f32(P(A, "vision", f"depth_{d}.f32")), f32(P(B, "vision", f"depth_{d}.f32")))
            for m in ["upscale", "interp", "inpaint"]:
                if both("vision", f"{m}_{d}.u8"):
                    pa, pb = open(P(A, "vision", f"{m}_{d}.u8"), "rb").read(), open(P(B, "vision", f"{m}_{d}.u8"), "rb").read()
                    out[f"{m} {d} max pixel diff"] = max((abs(p - q) for p, q in zip(pa, pb)), default=0)
            if both("vision", f"faceid_{d}.f32"):
                out[f"faceid {d} cos"] = cos(f32(P(A, "vision", f"faceid_{d}.f32")), f32(P(B, "vision", f"faceid_{d}.f32")))
            for k in [f"detect_{d}", f"people_{d}"]:
                if k in x and k in y:
                    fa, fb = x[k].get("found", x[k].get("people", [])), y[k].get("found", y[k].get("people", []))
                    out[k] = {"count": [len(fa), len(fb)], "max box diff": max((abs(p - q) for s, t in zip(fa, fb) for p, q in zip(s["bbox"], t["bbox"])), default=0)}
    print(json.dumps(out, indent=1, ensure_ascii=False))
    # times: the fastest run after the first (which compiles the GPU's kernels)
    print("\ntimes (s): before, after")
    for f in ["tts/kokoro.json", "tts/voxcpm.json", "tts/f5.json", "tts/bigvgan.json", "tts/xlit.json", "tts/openvoice.json", "speech/speech.json", "scenes/scenes.json", "vision/vision.json"]:
        x, y = j(A, f), j(B, f)
        if not (x and y):
            continue

        def walk(u, v, path):
            if isinstance(u, dict) and isinstance(v, dict):
                for k in u:
                    if k in v:
                        walk(u[k], v[k], path + [k])
            elif path and path[-1].endswith("_s") and path[-1] != "audio_s" and isinstance(u, (int, float, list)):
                t = lambda r: min(r[1:] or r) if isinstance(r, list) else r
                p, q = t(u), t(v)
                print(f"  {f.split('/')[-1][:-5]} {' '.join(path):45s} {p:9.3f} {q:9.3f} {(q / p - 1) * 100 if p else 0:+6.0f}%")

        walk(x, y, [])


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="what", required=True)
    r = sub.add_parser("run")
    r.add_argument("bin", help="the build's examples folder (…/release/examples)")
    r.add_argument("out")
    r.add_argument("steps", nargs="*")
    r.add_argument("--models", default=os.path.expanduser("~/Library/Application Support/FilmCraft/models"))
    c = sub.add_parser("compare")
    c.add_argument("before")
    c.add_argument("after")
    a = p.parse_args()
    run(a) if a.what == "run" else compare(a)


if __name__ == "__main__":
    sys.exit(main())
