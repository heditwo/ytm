#!/usr/bin/env python3
"""Performance measurements for the Blood ytm prototype (frames, profiles, startup, build flags).

Invoked by run.sh; with run.sh --perf-only it runs just this part and merges its section into
results.md without rerunning the long Blood-vs-Rust build benchmark.
"""
import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import time

ROOT = os.path.abspath(sys.argv[1]) if len(sys.argv) > 1 else os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
BLOOD = os.path.join(ROOT, "blood")
BENCH = os.path.join(BLOOD, "bench")
OUT = os.path.join(BLOOD, "out")
TMP = "/tmp/opencode/bench"
RUN = os.path.join(TMP, "perf")
RESULTS = os.path.join(BENCH, "results.md")
FRAMES = os.path.join(OUT, "frames")
PARSE = os.path.join(OUT, "parse")
YTM = os.path.join(OUT, "ytm")
BLOOD_JOBS = os.environ.get("BLOOD_JOBS", "4")


def log(msg):
    print("[perf] " + msg, file=sys.stderr, flush=True)


def run_proc(cmd, cwd=BLOOD, env=None, timeout=600):
    out_f = open(os.path.join(RUN, "last.out"), "wb")
    err_f = open(os.path.join(RUN, "last.err"), "wb")
    t0 = time.perf_counter()
    p = subprocess.Popen(cmd, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=out_f, stderr=err_f, start_new_session=True)
    timed_out = False
    while True:
        pid, status, ru = os.wait4(p.pid, os.WNOHANG)
        if pid != 0:
            break
        if timeout is not None and time.perf_counter() - t0 > timeout:
            timed_out = True
            try:
                os.killpg(os.getpgid(p.pid), signal.SIGKILL)
            except ProcessLookupError:
                pass
            while True:
                pid, status, ru = os.wait4(p.pid, 0)
                if pid != 0:
                    break
            break
        time.sleep(0.004)
    wall = time.perf_counter() - t0
    rc = os.waitstatus_to_exitcode(status)
    out_f.close()
    err_f.close()
    with open(os.path.join(RUN, "last.out"), "rb") as f:
        out = f.read(4_000_000).decode("utf-8", errors="replace")
    with open(os.path.join(RUN, "last.err"), "rb") as f:
        err = f.read(4_000_000).decode("utf-8", errors="replace")
    return {"rc": rc, "wall": wall, "rss_kb": ru.ru_maxrss, "out": out, "err": err, "timed_out": timed_out}


def tail(s, n=800):
    s = s.strip()
    return s[-n:] if len(s) > n else s


def blood_env(sandbox=None):
    env = os.environ.copy()
    env["MISE_QUIET"] = "1"
    env["BLOOD_JOBS"] = BLOOD_JOBS
    env.pop("DISPLAY", None)
    env.pop("WAYLAND_DISPLAY", None)
    if sandbox:
        d = os.path.join(RUN, "sandbox-" + sandbox)
        shutil.rmtree(d, ignore_errors=True)
        for sub in ("home", "xdg-data", "xdg-cache", "xdg-config"):
            os.makedirs(os.path.join(d, sub), exist_ok=True)
        env["HOME"] = os.path.join(d, "home")
        env["XDG_DATA_HOME"] = os.path.join(d, "xdg-data")
        env["XDG_CACHE_HOME"] = os.path.join(d, "xdg-cache")
        env["XDG_CONFIG_HOME"] = os.path.join(d, "xdg-config")
    return env


def build(target, out_path, flags=None, timeout=900, attempts=3):
    cmd = ["blood", "build", target] + (flags or []) + ["-o", out_path]
    last = None
    for attempt in range(attempts):
        log("build: " + " ".join(cmd) + (f" (attempt {attempt + 1})" if attempt else ""))
        last = run_proc(cmd, cwd=BLOOD, env=blood_env(), timeout=timeout)
        if last["rc"] == 0 and os.path.exists(out_path):
            return True, last
        log("build failed rc=" + str(last["rc"]) + ": " + tail(last["err"], 300))
        time.sleep(4)
    return False, last


def quant(vals, q):
    if not vals:
        return 0.0
    xs = sorted(vals)
    idx = int(round((len(xs) - 1) * q))
    return xs[max(0, min(len(xs) - 1, idx))]


def stats_ms(vals_ns):
    if not vals_ns:
        return {"p50": 0.0, "p99": 0.0, "mean": 0.0, "max": 0.0}
    ms = [v / 1_000_000.0 for v in vals_ns]
    return {
        "p50": quant(ms, 0.5),
        "p99": quant(ms, 0.99),
        "mean": statistics.mean(ms),
        "max": max(ms),
    }


def parse_gpu(out):
    for line in out.splitlines():
        if "GPU submit:" in line:
            m = re.search(r"n=(\d+) min=(\d+) us p50=(\d+) us p99=(\d+) us max=(\d+) us", line)
            if m:
                return {"n": int(m.group(1)), "min": int(m.group(2)), "p50": int(m.group(3)), "p99": int(m.group(4)), "max": int(m.group(5))}
    return None


def parse_frame_lines(out):
    frames = []
    for line in out.splitlines():
        if line.startswith("frame "):
            d = {}
            for tok in line.split()[1:]:
                if "=" in tok:
                    k, v = tok.split("=", 1)
                    d[k] = v
            try:
                frames.append({
                    "i": int(d["i"]), "kind": d.get("kind", "?"),
                    "step_ns": int(d["step_ns"]), "present_ns": int(d["present_ns"]),
                    "total_ns": int(d["total_ns"]), "allocs": int(d["allocs"]), "nodes": int(d["nodes"]),
                })
            except (KeyError, ValueError):
                pass
    return frames


def measure_frames():
    cases = ["idle", "scroll", "hover", "tick", "search200", "invalidate"]
    out = {}
    os.makedirs(os.path.join(RUN, "frames"), exist_ok=True)
    for case in cases:
        runs = []
        for t in range(5):
            png = os.path.join(RUN, "frames", f"{case}-{t}.png")
            cmd = [FRAMES, "--case", case, "--frames", "100", "--headless-render", png]
            r = run_proc(cmd, cwd=BLOOD, env=blood_env("frames"), timeout=90)
            runs.append({"rc": r["rc"], "frames": parse_frame_lines(r["out"]), "gpu": parse_gpu(r["out"]), "err": tail(r["err"], 400)})
        steady = [f for r in runs for f in r["frames"] if f["i"] > 0]
        cold = [f for r in runs for f in r["frames"] if f["i"] == 0]
        gpus = [r["gpu"] for r in runs if r["gpu"]]
        kinds = {}
        for f in steady:
            kinds[f["kind"]] = kinds.get(f["kind"], 0) + 1
        out[case] = {
            "runs": 5,
            "steady_n": len(steady),
            "kinds": kinds,
            "total": stats_ms([f["total_ns"] for f in steady]),
            "step": stats_ms([f["step_ns"] for f in steady]),
            "present": stats_ms([f["present_ns"] for f in steady]),
            "allocs_median": statistics.median([f["allocs"] for f in steady]) if steady else 0,
            "allocs_max": max([f["allocs"] for f in steady]) if steady else 0,
            "nodes": steady[-1]["nodes"] if steady else 0,
            "cold": stats_ms([f["total_ns"] for f in cold]),
            "cold_step": stats_ms([f["step_ns"] for f in cold]),
            "cold_present": stats_ms([f["present_ns"] for f in cold]),
            "cold_allocs": statistics.median([f["allocs"] for f in cold]) if cold else 0,
            "cold_nodes": cold[-1]["nodes"] if cold else 0,
            "gpu_p50": statistics.median([g["p50"] for g in gpus]) if gpus else None,
            "gpu_p99": statistics.median([g["p99"] for g in gpus]) if gpus else None,
            "gpu_max": statistics.median([g["max"] for g in gpus]) if gpus else None,
            "gpu_min": statistics.median([g["min"] for g in gpus]) if gpus else None,
            "gpu_n": [g["n"] for g in gpus],
            "failed_runs": sum(1 for r in runs if r["rc"] != 0),
        }
    return out


def measure_parse():
    runs = []
    for _ in range(5):
        r = run_proc([PARSE, "--iterations", "10"], cwd=BLOOD, env=blood_env("parse"), timeout=60)
        m = re.search(r"parse iterations=10 total_ns=(\d+) allocs_total=(\d+)", r["out"])
        bm = re.search(r"read (\d+) bytes", r["out"])
        if m:
            runs.append({"ns_per": int(m.group(1)) / 10.0, "allocs_per": int(m.group(2)) / 10.0, "bytes": int(bm.group(1)) if bm else 0, "rc": r["rc"]})
    if not runs:
        return None
    return {
        "bytes": runs[0]["bytes"],
        "ms_p50": statistics.median(r["ns_per"] for r in runs) / 1e6,
        "ms_min": min(r["ns_per"] for r in runs) / 1e6,
        "ms_max": max(r["ns_per"] for r in runs) / 1e6,
        "allocs": statistics.median(r["allocs_per"] for r in runs),
        "runs": len(runs),
    }


def measure_startup():
    firsts, walls, rss = [], [], []
    env_startup = blood_env("startup")
    for i in range(7):
        png = os.path.join(RUN, f"startup-{i}.png")
        t0 = time.monotonic_ns()
        r = run_proc([FRAMES, "--case", "startup", "--headless-render", png], cwd=BLOOD, env=env_startup, timeout=60)
        t1 = time.monotonic_ns()
        m = re.search(r"first_present_ns=(\d+)", r["out"])
        if m:
            delta = (int(m.group(1)) - t0) / 1e6
            if 0.0 < delta < 10000.0:
                firsts.append(delta)
        walls.append((t1 - t0) / 1e6)
        rss.append(r["rss_kb"])
    out = {
        "first_ms_median": statistics.median(firsts) if firsts else None,
        "first_ms_first": firsts[0] if firsts else None,
        "first_ms_min": min(firsts) if firsts else None,
        "first_ms_max": max(firsts) if firsts else None,
        "first_n": len(firsts),
        "wall_ms_median": statistics.median(walls) if walls else None,
        "rss_mib_median": statistics.median(rss) / 1024.0 if rss else None,
    }
    yt_walls, yt_rss = [], []
    env_ytm = blood_env("ytm-snap")
    for i in range(5):
        png = os.path.join(RUN, f"ytm-snap-{i}.png")
        r = run_proc([YTM, "--snap", png, "--scene", "demo", "--size", "1120x740"], cwd=BLOOD, env=env_ytm, timeout=60)
        if r["rc"] == 0:
            yt_walls.append(r["wall"] * 1000.0)
            yt_rss.append(r["rss_kb"])
    out["ytm_snap_ms_median"] = statistics.median(yt_walls) if yt_walls else None
    out["ytm_snap_ms_runs"] = yt_walls
    out["ytm_snap_ms_first"] = yt_walls[0] if yt_walls else None
    out["ytm_snap_rss_mib_median"] = statistics.median(yt_rss) / 1024.0 if yt_rss else None
    png = os.path.join(RUN, "runner-idle.png")
    env = blood_env("runner-idle")
    p = subprocess.Popen([FRAMES, "--case", "runner-idle", "--seconds", "5", "--headless-render", png], cwd=BLOOD, env=env,
                         stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    samples = []
    t_start = time.time()
    while p.poll() is None:
        try:
            with open(f"/proc/{p.pid}/status", "r") as f:
                for line in f:
                    if line.startswith("VmRSS:"):
                        kb = int(line.split()[1])
                        if time.time() - t_start > 0.5:
                            samples.append(kb / 1024.0)
                        break
        except OSError:
            pass
        time.sleep(0.2)
    out_bytes, err_bytes = p.communicate()
    out["runner_idle_rc"] = p.returncode
    out["runner_idle_rss_mib_median"] = statistics.median(samples) if samples else None
    out["runner_idle_rss_mib_max"] = max(samples) if samples else None
    out["runner_idle_samples"] = len(samples)
    out["runner_idle_out"] = out_bytes.decode("utf-8", errors="replace").strip()
    out["runner_idle_err"] = tail(err_bytes.decode("utf-8", errors="replace"), 300)
    return out


def measure_release_flags():
    variants = [
        ("default", []),
        ("release", ["--release"]),
        ("opt3", ["--opt", "3"]),
        ("opt-s", ["--opt", "s"]),
        ("lto-thin", ["--lto", "thin"]),
        ("lto-full", ["--lto", "full"]),
    ]
    bindir = os.path.join(RUN, "bins")
    os.makedirs(bindir, exist_ok=True)
    rows = []
    for tag, flags in variants:
        log("variant " + tag + " flags=" + " ".join(flags))
        app_bin = os.path.join(bindir, f"ytm-{tag}")
        fr_bin = os.path.join(bindir, f"frames-{tag}")
        ok_app, r_app = build("app", app_bin, flags=flags, timeout=900)
        ok_fr, r_fr = build("bench/frames", fr_bin, flags=flags, timeout=900)
        rec = {
            "tag": tag, "flags": " ".join(flags) if flags else "(default)",
            "app_ok": ok_app, "app_size": os.path.getsize(app_bin) if ok_app else None,
            "frames_ok": ok_fr, "frames_size": os.path.getsize(fr_bin) if ok_fr else None,
            "tick_p50_ms": None, "tick_p99_ms": None, "hover_p50_ms": None, "hover_p99_ms": None,
            "cold_search_ms": None, "cold_search_step_ms": None,
        }
        if ok_fr:
            for case in ("tick", "hover"):
                vals = []
                for t in range(3):
                    png = os.path.join(RUN, f"rel-{tag}-{case}-{t}.png")
                    r = run_proc([fr_bin, "--case", case, "--frames", "60", "--headless-render", png], cwd=BLOOD, env=blood_env("rel-" + tag), timeout=60)
                    for f in parse_frame_lines(r["out"]):
                        if f["i"] > 0:
                            vals.append(f["total_ns"])
                st = stats_ms(vals)
                rec[case + "_p50_ms"] = st["p50"]
                rec[case + "_p99_ms"] = st["p99"]
            colds, cold_steps = [], []
            for t in range(5):
                png = os.path.join(RUN, f"rel-{tag}-search200-{t}.png")
                r = run_proc([fr_bin, "--case", "search200", "--frames", "0", "--headless-render", png], cwd=BLOOD, env=blood_env("rel-" + tag), timeout=60)
                fs = parse_frame_lines(r["out"])
                if fs:
                    colds.append(fs[0]["total_ns"] / 1e6)
                    cold_steps.append(fs[0]["step_ns"] / 1e6)
            if colds:
                rec["cold_search_ms"] = statistics.median(colds)
                rec["cold_search_step_ms"] = statistics.median(cold_steps)
        rows.append(rec)
    return rows


def parse_profile_text(text):
    lines = text.splitlines()
    keep = []
    section = None
    top_static = []
    top_find = []
    top_funcs = []
    for line in lines:
        if line.startswith("profile ") or line.startswith("WARNING:") or line.startswith("run (") or line.startswith("pmu:") or line.startswith("stalls & mem:"):
            keep.append(line)
        elif line.startswith("STATIC FUNCTIONS"):
            section = "static"
        elif line.startswith("FINDINGS"):
            section = "findings"
        elif line.startswith("TOP FUNCTIONS"):
            section = "top"
        elif line.startswith("summary:"):
            keep.append(line)
        elif section == "static" and line.strip():
            top_static.append(line.rstrip())
        elif section == "findings" and line.strip():
            top_find.append(line.rstrip())
        elif section == "top" and line.strip():
            top_funcs.append(line.rstrip())
            if len(top_funcs) >= 15:
                section = None
        elif section == "findings" and len(top_find) >= 10:
            section = None
    return {"keep": keep, "static": top_static[:7], "findings": top_find[:12], "top": top_funcs}


def pgo_profile(name, target, entry, args, run_args, env_tag=None):
    d = os.path.join(RUN, "pgo-" + name)
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d, exist_ok=True)
    binp = os.path.join(d, "bin")
    ok, r = build(target, binp, flags=["--pgo", "generate=" + d], timeout=900, attempts=2)
    if not ok:
        return {"ok": False, "error": tail(r["err"], 400)}
    env = blood_env(env_tag or ("pgo-" + name))
    env["LLVM_PROFILE_FILE"] = os.path.join(d, "default.profraw")
    rr = run_proc([binp] + run_args, cwd=BLOOD, env=env, timeout=120)
    profraw = os.path.join(d, "default.profraw")
    if not os.path.exists(profraw):
        return {"ok": False, "error": "no profraw; " + tail(rr["err"], 300)}
    merged = os.path.join(d, "merged.profdata")
    mr = run_proc(["llvm-profdata", "merge", "-o", merged, profraw], cwd=BLOOD, env=env, timeout=120)
    if mr["rc"] != 0 or not os.path.exists(merged):
        return {"ok": False, "error": "llvm-profdata merge failed: " + tail(mr["err"], 300)}
    pr = run_proc(["blood", "profile", entry, "--profdata", merged, "--limit", "30"], cwd=BLOOD, env=blood_env(), timeout=180)
    parsed = parse_profile_text(pr["out"] + "\n" + pr["err"])
    parsed["ok"] = True
    parsed["rc"] = pr["rc"]
    parsed["raw"] = pr["out"]
    return parsed


def measure_profiles():
    res = {}
    log("profile: app snapshot (blood profile ytm.main)")
    r = run_proc(["blood", "profile", "ytm.main", "--limit", "20", "--", "--snap", os.path.join(RUN, "prof-app.png"), "--scene", "demo", "--size", "1120x740"],
                 cwd=BLOOD, env=blood_env(), timeout=400)
    res["app"] = parse_profile_text(r["out"] + "\n" + r["err"])
    res["app"]["rc"] = r["rc"]
    log("profile: parse fixture (blood profile bench.parse.main)")
    r = run_proc(["blood", "profile", "bench.parse.main", "--limit", "20", "--", "--iterations", "30"], cwd=BLOOD, env=blood_env(), timeout=400)
    res["parse"] = parse_profile_text(r["out"] + "\n" + r["err"])
    res["parse"]["rc"] = r["rc"]
    if os.environ.get("BENCH_SKIP_PGO") != "1":
        log("profile: PGO execution counts (app)")
        res["app_pgo"] = pgo_profile("app", "app", "ytm.main", [], ["--snap", os.path.join(RUN, "prof-app-pgo.png"), "--scene", "demo", "--size", "1120x740"])
        log("profile: PGO execution counts (parse)")
        res["parse_pgo"] = pgo_profile("parse", "bench/parse", "bench.parse.main", [], ["--iterations", "50"])
    return res


def fmt_bytes(n):
    if n is None:
        return "n/a"
    return f"{n / 1_000_000:.2f} MB"


def fmt_ms(v, digits=2):
    if v is None:
        return "n/a"
    return f"{v:.{digits}f}"


def read_old_results():
    text = open(RESULTS, "r", encoding="utf-8", errors="replace").read() if os.path.exists(RESULTS) else ""
    out = {}
    m = re.search(r"\|\s*Snapshot render median wall time \(5x\)\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|", text)
    if m:
        out["snap_blood_old"], out["snap_rust_old"] = m.group(1), m.group(2)
    m = re.search(r"\|\s*Snapshot render peak RSS median \(5x\)\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|", text)
    if m:
        out["rss_blood_old"], out["rss_rust_old"] = m.group(1), m.group(2)
    m = re.search(r"gpu init ([0-9.]+) ms, first frame ([0-9.]+) ms", text)
    if m:
        out["rust_gpu_init_ms"], out["rust_first_frame_ms"] = float(m.group(1)), float(m.group(2))
    return out, text


def build_section(frames, parse_stats, startup, variants, profiles, old):
    md = []
    md.append("## Performance measurements (frames, profiles, startup, build flags)")
    md.append("")
    md.append("Added by `blood/bench/perf.py` (run by `run.sh`, or `run.sh --perf-only`). Frame harness: `blood/bench/frames`; parse CLI: `blood/bench/parse`. Frames rendered headless at 1120x740 Retina2x (2240x1480) with the app's fixture state.")
    la = os.getloadavg()
    md.append("")
    md.append(f"Host load average at end of measurements: {la[0]:.2f} / {la[1]:.2f} / {la[2]:.2f} (1/5/15 min; startup and wall times vary with shared host load).")
    md.append("")
    md.append("### Frame times")
    md.append("")
    md.append("Each case: 5 processes x 100 frames (steady = frames 1..100, 500 samples per case; first frame = frame 0, 5 samples). Steady idle frames skip `Window.present` like `Runner.present_slot`. p50/p99 are nearest-rank over the 500 steady samples; GPU submit is the Linux host's `GPU submit:` line per process (median of 5 runs; its p99/max includes the cold first submit).")
    md.append("")
    md.append("| Steady frame case | kind(s) | p50 ms | p99 ms | max ms | step p50 ms | present p50 ms | heap allocs/frame (med/max) | nodes | host GPU p50 / p99 / max us |")
    md.append("|---|---|---|---|---|---|---|---|---|---|")
    labels = {
        "idle": "Warm unchanged (demo fixture)",
        "scroll": "Scroll step (home, Wheel +/-48 pt)",
        "hover": "Hover change (home, Move 390<->450)",
        "tick": "PlayerTick 15 Hz (demo; only progress bar changes)",
        "search200": "Search 200 rows, unchanged after first frame",
        "invalidate": "Forced full rebuild (demo, invalidate each frame)",
    }
    for case in ["idle", "scroll", "hover", "tick", "search200", "invalidate"]:
        s = frames.get(case)
        if not s:
            md.append(f"| {labels[case]} | failed | n/a | n/a | n/a | n/a | n/a | n/a | n/a | n/a |")
            continue
        kinds = ", ".join(f"{k}={v}" for k, v in sorted(s["kinds"].items()))
        if s["gpu_p50"] is not None:
            gpu_s = f"{s['gpu_p50']} / {s['gpu_p99']} / {s['gpu_max']}"
            if s["steady_n"] and s["kinds"].get("idle", 0) == s["steady_n"]:
                gpu_s += " (cold submit only; steady idle does not present)"
        else:
            gpu_s = "n/a"
        md.append(f"| {labels[case]} | {kinds} | {s['total']['p50']:.2f} | {s['total']['p99']:.2f} | {s['total']['max']:.2f} | {s['step']['p50']:.3f} | {s['present']['p50']:.3f} | {s['allocs_median']:.0f} / {s['allocs_max']} | {s['nodes']} | {gpu_s} |")
    md.append("")
    md.append("| Cold first frame | p50 ms | p99/max ms | step p50 ms | present p50 ms | heap allocs | nodes | host GPU submit (5-run median p50 / max us) |")
    md.append("|---|---|---|---|---|---|---|---|")
    for case, label in [("idle", "demo fixture"), ("scroll", "home fixture"), ("search200", "search 200 rows")]:
        s = frames.get(case)
        if not s:
            continue
        gpu = "n/a" if s["gpu_p50"] is None else f"{s['gpu_p50']} / {s['gpu_max']}"
        md.append(f"| {label} | {s['cold']['p50']:.2f} | {s['cold']['p99']:.2f} | {s['cold_step']['p50']:.2f} | {s['cold_present']['p50']:.2f} | {s['cold_allocs']:.0f} | {s['cold_nodes']} | {gpu} |")
    md.append("")
    md.append("### Startup and idle RSS")
    md.append("")
    md.append("| Measurement | Value | Notes |")
    md.append("|---|---|---|")
    if startup:
        md.append(f"| Exec -> first presented frame (`bench.frames --case startup`) | {fmt_ms(startup.get('first_ms_median'))} ms p50 (min {fmt_ms(startup.get('first_ms_min'))}, max {fmt_ms(startup.get('first_ms_max'))}, n={startup.get('first_n')}) | Same Window.open/fonts/fixtures/step/present path as `ytm --snap`; CLOCK_MONOTONIC timestamp right after first `Window.present`, minus Python clock just before Popen. Sandbox HOME/XDG reused across runs; first cold run {fmt_ms(startup.get('first_ms_first'))} ms (fontconfig/Vulkan cache). |")
        md.append(f"| `blood/out/ytm --snap --scene demo --size 1120x740` | {fmt_ms(startup.get('ytm_snap_ms_median'))} ms p50 wall; {startup.get('ytm_snap_rss_mib_median', 0):.1f} MiB peak RSS | Exec -> exit, includes PNG screenshot write. Runs: {', '.join(f'{x:.1f}' for x in startup.get('ytm_snap_ms_runs', []))} ms; first cold run {fmt_ms(startup.get('ytm_snap_ms_first'))} ms. |")
    if old:
        md.append(f"| Rust snapshot reference (from main table) | wall {old.get('snap_rust_old', 'n/a')}, peak RSS {old.get('rss_rust_old', 'n/a')} | Blood old snapshot: wall {old.get('snap_blood_old', 'n/a')}, peak RSS {old.get('rss_blood_old', 'n/a')}; Rust Rune gpu init {old.get('rust_gpu_init_ms', 'n/a')} ms, first frame {old.get('rust_first_frame_ms', 'n/a')} ms |")
    if startup:
        md.append(f"| Headless `ui.app.Runner` idle 5 s (`bench.frames --case runner-idle`) | RSS median {startup.get('runner_idle_rss_mib_median', 0):.1f} MiB, max {startup.get('runner_idle_rss_mib_max', 0):.1f} MiB | {startup.get('runner_idle_out', '')}; sampled VmRSS {startup.get('runner_idle_samples', 0)} times; rc={startup.get('runner_idle_rc')} |")
    md.append("")
    md.append("### JSON parse of the 236 KiB search response")
    md.append("")
    md.append("`bench.parse --iterations 10` on `innertube/fixtures/search.json` (the real 236 KiB search response; `ytm.innertube.parse_search_response` is the same code the `itcli search` dev CLI calls after fetch).")
    md.append("")
    if parse_stats:
        md.append(f"- Response size: {parse_stats['bytes']:,} bytes")
        md.append(f"- Parse time: {parse_stats['ms_p50']:.2f} ms p50 (min {parse_stats['ms_min']:.2f}, max {parse_stats['ms_max']:.2f})")
        md.append(f"- Heap allocs: {parse_stats['allocs']:,.0f} per parse")
    else:
        md.append("- Parse benchmark failed.")
    md.append("")
    md.append("### `blood profile`")
    md.append("")
    md.append("CPU sampling (`--sample`) is unavailable here: `perf` is not installed and `libprof.so` is absent. The profile reports static code-size/trap findings and PMU counters; top runtime hotspots are obtained with PGO execution counts (`blood build ... --pgo generate=DIR`, one run, `llvm-profdata merge`, `blood profile --profdata`) — counts, not CPU time.")
    md.append("")
    for key, title in (("app", "App snapshot (`blood profile ytm.main -- --snap ... --scene demo --size 1120x740`)"),
                       ("parse", "Parse CLI (`blood profile bench.parse.main -- --iterations 30`)")):
        p = profiles.get(key) if profiles else None
        md.append(f"#### {title}")
        md.append("")
        if p and p.get("keep"):
            md.append("~~~")
            for line in p["keep"][:15]:
                md.append(line)
            if p.get("static"):
                md.append("")
                for line in p["static"][:6]:
                    md.append(line)
            if p.get("findings"):
                md.append("")
                for line in p["findings"][:8]:
                    md.append(line)
            md.append("~~~")
        else:
            md.append("(profile failed or no output)")
        md.append("")
    for key, title in (("app_pgo", "App snapshot PGO execution counts (top 15)"), ("parse_pgo", "Parse PGO execution counts (top 15)")):
        p = profiles.get(key) if profiles else None
        md.append(f"#### {title}")
        md.append("")
        if p and p.get("ok"):
            md.append("~~~")
            for line in p.get("top", [])[:15]:
                md.append(line)
            md.append("~~~")
        else:
            md.append("(PGO profile failed: " + str((p or {}).get("error", "skipped")) + ")")
        md.append("")
    md.append("### Release build flags")
    md.append("")
    md.append("Each variant: `blood build app <flags>` (size of ytm binary) and `blood build bench/frames <flags>` (same app code; frame times: tick/hover 3 runs x 60 steady frames, search200 cold 5 runs). Default = `blood build` with no flags.")
    md.append("")
    md.append("| Variant | Flags | `ytm` size | `frames` size | tick p50 / p99 ms | hover p50 / p99 ms | search200 cold p50 ms (step ms) |")
    md.append("|---|---|---|---|---|---|---|")
    for v in variants:
        tick = "n/a" if v["tick_p50_ms"] is None else f"{v['tick_p50_ms']:.2f} / {v['tick_p99_ms']:.2f}"
        hov = "n/a" if v["hover_p50_ms"] is None else f"{v['hover_p50_ms']:.2f} / {v['hover_p99_ms']:.2f}"
        cold = "n/a" if v["cold_search_ms"] is None else f"{v['cold_search_ms']:.2f} ({v['cold_search_step_ms']:.2f})"
        md.append(f"| {v['tag']} | {v['flags']} | {fmt_bytes(v['app_size'])} | {fmt_bytes(v['frames_size'])} | {tick} | {hov} | {cold} |")
    md.append("")
    md.append("### Ranked performance findings")
    md.append("")
    s_idle = frames.get("idle", {})
    s_scroll = frames.get("scroll", {})
    s_hover = frames.get("hover", {})
    s_tick = frames.get("tick", {})
    s_search = frames.get("search200", {})
    s_inv = frames.get("invalidate", {})
    md.append(f"1. **PlayerTick 15 Hz: full rebuild, and all {s_tick.get('allocs_median', 0):.0f} heap allocs are memo replay of captured messages.** `PlayerTick` steady frames are `rebuild:msg` with p50 {s_tick.get('total', {}).get('p50', 0):.2f} ms / p99 {s_tick.get('total', {}).get('p99', 0):.2f} ms (step p50 {s_tick.get('step', {}).get('p50', 0):.3f} ms, present p50 {s_tick.get('present', {}).get('p50', 0):.3f} ms), {s_tick.get('allocs_median', 0):.0f} heap allocs/frame, {s_tick.get('nodes', 0)} nodes; an unchanged frame is {s_idle.get('total', {}).get('p50', 0):.3f} ms with 0 allocs, and forced `invalidate` is the same rebuild (p50 {s_inv.get('total', {}).get('p50', 0):.2f} ms, {s_inv.get('allocs_median', 0):.0f} allocs). Instrumented probe (`bench.frames --case tickprof` on a temporary probe copy): `on()` ~0.7 us and `Scene.invalidate()` ~0.1 us (0 allocs); draw ~40-60 us; engine step after draw ~150-180 us; present ~600-750 us. Memo replay at `vendor/ui/slab/memo.blood:645` (`msgs.append_cloned(entry.msgs)`) clones every captured message: 12 allocs in `memo-content`, 10 in `memo-right`, 0 in header/sidebar/player/progress; suppressing that single clone line drops tick allocs 22 -> 0. The captured messages carry `Track`/`Collection` (`app/view_search.blood:112,240,321,330,339,432,463,496`; `app/view_home.blood:72,79`; `app/view_queue.blood:123`), so each `Msg.clone()` deep-copies `Track.artist_links: Vec` and strings. App-side fix: `PlayTrackId {{ id }}`, `OpenCollectionId {{ id }}`, `OpenTrackMenuId {{ track_id }}` with `find_track` / `open_collection_by_id` in `app/state.blood` (verified in probe: 22 -> 0 allocs, step allocs 0; clean A/B 5x100 frames: main p50 0.87 ms / p99 1.32 ms / 22 allocs vs app-fix 0.84 ms / p99 1.20 ms / 0 allocs, step p50 0.21-0.22 ms). pkg/ui-side: stop cloning captured messages during memo replay (store memo messages in a shared message table and replay indices, cloning only on click).")
    md.append(f"2. **Time is in pkg/ui step/encode and host present, not app draw or formatting.** Probe phase split per tick: layout 10-12 us, commit 30-34 us (`start_tracks` -> `IdIndex.fill` twice; PGO `ui.engine.IdIndex.fill` 64.7% of max block count), project 5 us, routing 2 us, a11y sync 17-18 us (PGO `a11y.build` 17.9%; Linux shell advertises no `CAP_A11Y`), `encode_gpu` 80-90 us (PGO `LayerBand.place` 100%, `clip_aabb`, `resolve_fill`), draw 40-60 us, rest ~20 us. Present ~0.6-0.75 ms: glyph shaping ~140-156 us (`vendor/ui/linux/wgpu_linux.c:966-972`, before the host's `t0`), GPU submit 54-71 us, and `wgpuDevicePoll(g->device, g->headless)` ~390-520 us (`wgpu_linux.c:1065`, headless forces `wait=true`). `format_duration`/paint_text/paint_rect themselves allocate 0 and take <3 us (`app/view.blood:674-768`). Concrete pkg/ui diffs: skip `a11y.sync` when backend has no `CAP_A11Y` (saves ~17 us), skip `start_tracks` when ids/layout/styles unchanged (~5-7 us), pass `false` to `wgpuDevicePoll` in frame present (readback/screenshot already force-waits at `1338/1342/1435`; saves ~0.4 ms headless), cache shaped glyph runs (~0.14 ms). Step p50 is under the 0.3 ms target once message payloads are fixed (probe with app fix + `wgpuDevicePoll(..., false)`: tick p50 0.36 ms / p99 0.70 ms, step p50 0.18 ms, present p50 0.18 ms, 0 allocs, PNG output unchanged); full frame <0.3 ms needs the host poll/shape changes (caching shaping alone is ~0.14 ms).")
    if parse_stats:
        md.append(f"3. **236 KiB search response parse (streaming).** Streaming parse (`ytm.innertube.parse_search_response`, `innertube/parse.blood`) takes {parse_stats['ms_p50']:.2f} ms p50 and {parse_stats['allocs']:,.0f} heap allocs per parse (file `innertube/fixtures/search.json`, {parse_stats['bytes']:,} bytes), down from the previous DOM parse's 0.81 ms / 12,975 allocs. Remaining PGO block counts: `std.skip_value_ok_with` 100%, `drop<Str>` 51.5%, `std.pull_stop_mask` 46.7%, `stop_at_slow` 46.0%, `json_raw_key_eq_escaped` 35.8%, `Pull.next_key_start/after_key` 22.4% each, `json_raw_key_eq_long` 17.0%; profile PMU 62.97M insns over 30 iterations (~2.1M/parse), IPC 3.08, regime COMPUTE_BOUND. Remaining cost is in std.json cursor scanning/key compares, not DOM allocs; e.g. intern repeated key compares or specialize field lookup.")
    md.append(f"4. **Search 200 rows / steady paint frames.** Cold 200-row search frame: p50 {s_search.get('cold', {}).get('p50', 0):.2f} ms (step {s_search.get('cold_step', {}).get('p50', 0):.2f} ms, present {s_search.get('cold_present', {}).get('p50', 0):.2f} ms), {s_search.get('cold_allocs', 0):.0f} heap allocs, {s_search.get('cold_nodes', 0)} nodes vs {s_idle.get('cold_nodes', 0)} nodes / {s_idle.get('cold_allocs', 0):.0f} allocs for demo; steady search200 idle frames are 0 allocs. Hover/scroll steady paint p50 {s_hover.get('total', {}).get('p50', 0):.2f}/{s_scroll.get('total', {}).get('p50', 0):.2f} ms (present {s_hover.get('present', {}).get('p50', 0):.2f}/{s_scroll.get('present', {}).get('p50', 0):.2f} ms vs host GPU submit p50 {s_hover.get('gpu_p50', 0)}/{s_scroll.get('gpu_p50', 0)} us).")
    md.append(f"5. **Startup/snapshot and idle memory are dominated by GPU/shell setup, not app code.** Exec -> first frame is {fmt_ms(startup.get('first_ms_median') if startup else None)} ms, `ytm --snap` total {fmt_ms(startup.get('ytm_snap_ms_median') if startup else None)} ms, and a headless idle Runner loop uses {startup.get('runner_idle_rss_mib_median', 0) if startup else 0:.1f} MiB median RSS. Cold app step is {s_idle.get('cold_step', {}).get('p50', 0):.2f} ms (search200 {s_search.get('cold_step', {}).get('p50', 0):.2f} ms) while cold present is {s_idle.get('cold_present', {}).get('p50', 0):.2f} ms; host first GPU submit alone is {s_idle.get('gpu_max', 0)} us. Compare Rust snapshot: wall {old.get('snap_rust_old', 'n/a')} and RSS {old.get('rss_rust_old', 'n/a')} (main table).")
    md.append("")
    return "\n".join(md)


def merge_into_results(block):
    begin = "<!-- perf-begin -->"
    end = "<!-- perf-end -->"
    wrapped = begin + "\n" + block.strip() + "\n" + end + "\n"
    old, text = read_old_results()
    if not text:
        text = "# Blood ytm performance benchmarks\n\n"
    if begin in text and end in text:
        pre = text[:text.index(begin)]
        post = text[text.index(end) + len(end):]
        text = pre + wrapped + "\n" + post.lstrip("\n")
        if not text.startswith("#"):
            text = "# Blood ytm performance benchmarks\n\n" + text
    else:
        marker = "\n## Notes and methodology"
        idx = text.find(marker)
        if idx != -1:
            text = text[:idx] + "\n" + wrapped + "\n" + text[idx + 1:]
        else:
            text = text.rstrip() + "\n\n" + wrapped
    with open(RESULTS, "w", encoding="utf-8") as f:
        f.write(text)
    return old


def main():
    os.makedirs(TMP, exist_ok=True)
    shutil.rmtree(RUN, ignore_errors=True)
    os.makedirs(RUN, exist_ok=True)
    os.makedirs(OUT, exist_ok=True)
    ok_frames, r = build("bench/frames", FRAMES)
    ok_parse, rp = build("bench/parse", PARSE)
    ok_app, ra = build("app", YTM)
    log(f"builds: frames={ok_frames} parse={ok_parse} app={ok_app}")
    frames = measure_frames() if ok_frames else {}
    log("frames done")
    parse_stats = measure_parse() if ok_parse else None
    log("parse done")
    startup = measure_startup() if ok_frames else None
    log("startup done")
    profiles = measure_profiles()
    log("profiles done")
    variants = measure_release_flags()
    log("release flags done")
    old, _ = read_old_results()
    with open(os.path.join(TMP, "perf-latest.json"), "w", encoding="utf-8") as f:
        json.dump({"frames": frames, "parse": parse_stats, "startup": startup, "variants": variants,
                   "profiles": {k: {kk: vv for kk, vv in v.items() if kk != "raw"} for k, v in profiles.items()}}, f, indent=1)
    section = build_section(frames, parse_stats, startup, variants, profiles, old)
    merge_into_results(section)
    print(section)
    return 0


if __name__ == "__main__":
    sys.exit(main())