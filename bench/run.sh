#!/usr/bin/env bash
# Benchmarks Blood prototype vs Rust ytm. Prints a Markdown table and writes results.md.
set -u
export MISE_QUIET=1
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BLOOD="$ROOT/blood"
. "$BLOOD/tools/env.sh"
export BLOOD_DB="$BLOOD/.blood/db-bench"
if [ -d /home/hedi/Work/worktrees/ytm/blood-work/bin ]; then
    export PATH="/home/hedi/Work/worktrees/ytm/blood-work/bin:$PATH"
fi
mkdir -p "$BLOOD/bench"
PERF_ONLY=0
case "${1:-}" in
    --perf-only) PERF_ONLY=1 ;;
esac
if [ "$PERF_ONLY" = "0" ]; then
python3 - "$ROOT" <<'PY'
import hashlib
import os
import re
import shutil
import signal
import statistics
import struct
import subprocess
import sys
import tempfile
import time

ROOT = sys.argv[1]
BLOOD = os.path.join(ROOT, "blood")
BENCH = os.path.join(BLOOD, "bench")
TMP = "/tmp/opencode/bench"
RUN = os.path.join(TMP, "run")
RUST_PERSONAL = "/home/hedi/Work/personal/ytm/target/release/ytm"
RUST_TARGET = os.path.join(ROOT, "target")
BLOOD_DB = os.environ["BLOOD_DB"]


def log(msg):
    print(msg, file=sys.stderr, flush=True)


shutil.rmtree(RUN, ignore_errors=True)
os.makedirs(RUN, exist_ok=True)
os.makedirs(os.path.join(TMP, "snap"), exist_ok=True)
os.makedirs(BENCH, exist_ok=True)


def run_proc(cmd, cwd=None, env=None, timeout=None):
    out_f = tempfile.TemporaryFile(dir=RUN)
    err_f = tempfile.TemporaryFile(dir=RUN)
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
        time.sleep(0.002)
    wall = time.perf_counter() - t0
    rc = os.waitstatus_to_exitcode(status)
    p.returncode = rc
    out_f.seek(0)
    out = out_f.read(20_000_000).decode("utf-8", errors="replace")
    out_f.close()
    err_f.seek(0)
    err = err_f.read(20_000_000).decode("utf-8", errors="replace")
    err_f.close()
    return {"rc": rc, "wall": wall, "rss_kb": ru.ru_maxrss, "out": out, "err": err, "timed_out": timed_out}


def tail(text, n=1200):
    text = text.strip()
    if len(text) > n:
        return text[-n:]
    return text


def sanitize_env(base, name):
    env = base.copy()
    env.pop("DISPLAY", None)
    env.pop("WAYLAND_DISPLAY", None)
    d = os.path.join(RUN, "sandbox-" + name)
    shutil.rmtree(d, ignore_errors=True)
    for sub in ("home", "xdg-data", "xdg-cache", "xdg-config"):
        os.makedirs(os.path.join(d, sub), exist_ok=True)
    env["HOME"] = os.path.join(d, "home")
    env["XDG_DATA_HOME"] = os.path.join(d, "xdg-data")
    env["XDG_CACHE_HOME"] = os.path.join(d, "xdg-cache")
    env["XDG_CONFIG_HOME"] = os.path.join(d, "xdg-config")
    return env


def fmt_sec(x):
    return f"{x:.2f} s"


def fmt_ms(x):
    return f"{x:.1f} ms"


def fmt_mib_from_kb(kb):
    return f"{kb / 1024.0:.1f} MiB"


def fmt_bytes_mb(n):
    return f"{n / 1_000_000:.2f} MB ({n:,} bytes)"


def png_dims(path):
    try:
        with open(path, "rb") as f:
            head = f.read(24)
        if head[:8] != b"\x89PNG\r\n\x1a\n":
            return None
        w, h = struct.unpack(">II", head[16:24])
        return (w, h)
    except OSError:
        return None


results = {}
notes = []

# --- LOC ---
log("[bench] LOC")
try:
    blood_pkgs = ["app", "model", "innertube", "auth", "player", "mpris"]
    b_code = b_test = b_c = 0
    b_files = 0
    for pkg in blood_pkgs:
        pdir = os.path.join(BLOOD, pkg)
        if not os.path.isdir(pdir):
            continue
        for dirpath, _dirs, files in os.walk(pdir):
            if "/.blood" in dirpath:
                continue
            for fn in sorted(files):
                p = os.path.join(dirpath, fn)
                if fn.endswith(".blood"):
                    n = len(open(p, "r", encoding="utf-8", errors="replace").read().splitlines())
                    b_files += 1
                    base = fn[:-6]
                    if base == "tests" or base.endswith("_tests") or base.endswith("_test"):
                        b_test += n
                    else:
                        b_code += n
                elif fn.endswith(".c"):
                    n = len(open(p, "r", encoding="utf-8", errors="replace").read().splitlines())
                    b_c += n
    results["blood_loc"] = {"code": b_code, "test": b_test, "c": b_c, "files": b_files}

    rust_files = []
    for crate in ("ytm", "ytm-core"):
        sdir = os.path.join(ROOT, "crates", crate, "src")
        for dirpath, _dirs, files in os.walk(sdir):
            for fn in files:
                if fn.endswith(".rs"):
                    rust_files.append(os.path.join(dirpath, fn))
    rust_files.sort()

    def split_rs(path):
        lines = open(path, "r", encoding="utf-8", errors="replace").read().splitlines()
        idx = None
        for i, line in enumerate(lines):
            if line.startswith("#[cfg(test)]"):
                idx = i
                break
        if idx is None:
            return len(lines), 0
        return idx, len(lines) - idx

    r_code = r_test = 0
    for p in rust_files:
        c, t = split_rs(p)
        r_code += c
        r_test += t
    results["rust_loc"] = {"code": r_code, "test": r_test, "files": len(rust_files)}

    feature_rust = [
        "crates/ytm-core/src/model.rs",
        "crates/ytm-core/src/client.rs",
        "crates/ytm-core/src/catalog.rs",
        "crates/ytm-core/src/error.rs",
        "crates/ytm-core/src/player.rs",
        "crates/ytm-core/src/auth/mod.rs",
        "crates/ytm-core/src/auth/cookies.rs",
        "crates/ytm-core/src/media_controls/mod.rs",
        "crates/ytm-core/src/media_controls/linux.rs",
        "crates/ytm-core/src/media_controls/unsupported.rs",
        "crates/ytm-core/src/stream/mod.rs",
        "crates/ytm-core/src/stream/innertube.rs",
        "crates/ytm-core/src/stream/hedge.rs",
        "crates/ytm-core/src/stream/disk_cache.rs",
        "crates/ytm-core/src/stream/proxy.rs",
        "crates/ytm-core/src/stream/source.rs",
        "crates/ytm-core/src/stream/ytdlp.rs",
        "crates/ytm-core/src/stream/challenge/mod.rs",
        "crates/ytm-core/src/stream/challenge/engine.rs",
        "crates/ytm-core/src/stream/challenge/preprocess.rs",
        "crates/ytm-core/src/stream/challenge/runtimes.rs",
        "crates/ytm/src/main.rs",
        "crates/ytm/src/cli.rs",
        "crates/ytm/src/console.rs",
        "crates/ytm/src/app/mod.rs",
        "crates/ytm/src/app/home.rs",
        "crates/ytm/src/app/search.rs",
        "crates/ytm/src/app/playback.rs",
        "crates/ytm/src/app/volume.rs",
        "crates/ytm/src/app/queue.rs",
        "crates/ytm/src/app/keys.rs",
        "crates/ytm/src/app/media.rs",
        "crates/ytm/src/app/nav.rs",
        "crates/ytm/src/app/artwork.rs",
        "crates/ytm/src/ui/mod.rs",
        "crates/ytm/src/ui/home.rs",
        "crates/ytm/src/ui/search.rs",
        "crates/ytm/src/ui/card.rs",
        "crates/ytm/src/ui/collection.rs",
        "crates/ytm/src/ui/header.rs",
        "crates/ytm/src/ui/player_bar.rs",
        "crates/ytm/src/ui/queue.rs",
        "crates/ytm/src/ui/track.rs",
        "crates/ytm/src/ui/icons.rs",
        "crates/ytm/src/ui/sidebar.rs",
        "crates/ytm/src/ui/right_panel.rs",
    ]
    f_code = f_test = 0
    f_present = []
    for rel in feature_rust:
        p = os.path.join(ROOT, rel)
        if os.path.exists(p):
            c, t = split_rs(p)
            f_code += c
            f_test += t
            f_present.append(rel)
    results["feature_loc"] = {"rust_code": f_code, "rust_test": f_test, "files": len(f_present)}
except Exception as e:
    log(f"[bench] LOC failed: {e}")
    results["loc_error"] = str(e)

# --- Blood builds ---
log("[bench] Blood builds")
blood_binary = os.path.join(BLOOD, "out", "ytm")
os.makedirs(os.path.join(BLOOD, "out"), exist_ok=True)
blood_build_env = os.environ.copy()
blood_build_env["BLOOD_DB"] = BLOOD_DB
app_dir = os.path.join(BLOOD, "app")
blood_clean = None
blood_build_note = ""
try:
    for attempt in range(1, 6):
        shutil.rmtree(BLOOD_DB, ignore_errors=True)
        log(f"[bench] blood clean build attempt {attempt}")
        r = run_proc(["blood", "build", "-o", blood_binary], cwd=app_dir, env=blood_build_env, timeout=1200)
        if r["rc"] == 0:
            blood_clean = r
            break
        log(f"[bench] clean build failed: {tail(r['err'])}")
        blood_build_note = tail(r["err"], 500)
        if attempt < 5:
            time.sleep(25)
    if blood_clean is not None:
        results["blood_clean_build"] = blood_clean["wall"]
        log(f"[bench] blood clean build {blood_clean['wall']:.2f}s")
    else:
        results["blood_clean_build"] = None
        notes.append(f"Blood clean build failed after retries: {blood_build_note or 'unknown error'}")
except Exception as e:
    results["blood_clean_build"] = None
    notes.append(f"Blood clean build error: {e}")

# Clean build with global object cache disabled (fresh BLOOD_DB)
try:
    cold_db = os.path.join(BLOOD, ".blood", "db-bench-cold")
    shutil.rmtree(cold_db, ignore_errors=True)
    cold_env = blood_build_env.copy()
    cold_env["BLOOD_DB"] = cold_db
    cold_env["BLOOD_OBJ_CACHE"] = "0"
    log("[bench] blood clean build with BLOOD_OBJ_CACHE=0")
    rcold = run_proc(["blood", "build", "-o", os.path.join(RUN, "ytm-cold")], cwd=app_dir, env=cold_env, timeout=1800)
    if rcold["rc"] == 0:
        results["blood_clean_build_cold_cache"] = rcold["wall"]
        log(f"[bench] blood BLOOD_OBJ_CACHE=0 clean build {rcold['wall']:.2f}s")
    else:
        results["blood_clean_build_cold_cache"] = None
        notes.append(f"Blood BLOOD_OBJ_CACHE=0 clean build failed: {tail(rcold['err'], 300)}")
    shutil.rmtree(cold_db, ignore_errors=True)
except Exception as e:
    results["blood_clean_build_cold_cache"] = None
    notes.append(f"Blood cold-object-cache build error: {e}")

# No-op rebuild
try:
    if blood_clean is not None:
        log("[bench] blood no-op rebuild")
        rn = run_proc(["blood", "build", "-o", blood_binary], cwd=app_dir, env=blood_build_env, timeout=600)
        results["blood_noop_build"] = rn["wall"] if rn["rc"] == 0 else None
        if rn["rc"] != 0:
            notes.append(f"Blood no-op rebuild failed: {tail(rn['err'], 300)}")
    else:
        results["blood_noop_build"] = None
except Exception as e:
    results["blood_noop_build"] = None
    notes.append(f"Blood no-op build error: {e}")

# Incremental one-line change
try:
    main_blood = os.path.join(BLOOD, "app", "main.blood")
    if blood_clean is not None and os.path.exists(main_blood):
        log("[bench] blood incremental rebuild")
        original = open(main_blood, "rb").read()
        marker = b"// __blood_bench_incremental_probe__\n"
        added = marker
        if not original.endswith(b"\n"):
            added = b"\n" + marker
        sha_orig = hashlib.sha256(original).hexdigest()
        rincremental = None
        try:
            with open(main_blood, "wb") as f:
                f.write(original + added)
            rincremental = run_proc(["blood", "build", "-o", blood_binary], cwd=app_dir, env=blood_build_env, timeout=600)
        finally:
            cur = open(main_blood, "rb").read()
            if cur == original + added:
                with open(main_blood, "wb") as f:
                    f.write(original)
                restored = "exact"
            elif marker in cur and cur.count(marker) == 1:
                with open(main_blood, "wb") as f:
                    f.write(cur.replace(marker, b"", 1))
                restored = "removed_probe_preserved_concurrent_edits"
            elif hashlib.sha256(cur).hexdigest() == sha_orig:
                restored = "already_exact"
            else:
                restored = "not_overwritten_concurrent_edit"
        results["blood_incremental_build"] = rincremental["wall"] if (rincremental and rincremental["rc"] == 0) else None
        if not rincremental or rincremental["rc"] != 0:
            notes.append(f"Blood incremental build failed: {tail(rincremental['err'], 300) if rincremental else 'no result'}")
        final_bytes = open(main_blood, "rb").read()
        results["blood_incremental_restore"] = restored
        results["blood_incremental_exact"] = hashlib.sha256(final_bytes).hexdigest() == sha_orig
        if restored != "exact":
            notes.append(f"Blood main.blood restore: {restored}; exact sha match: {results['blood_incremental_exact']}")
        log(f"[bench] blood incremental done: {results['blood_incremental_build']}, restore={restored}")
    else:
        results["blood_incremental_build"] = None
except Exception as e:
    results["blood_incremental_build"] = None
    notes.append(f"Blood incremental build error: {e}")

# Git diff check
try:
    gd = run_proc(["git", "diff", "--stat"], cwd=ROOT, timeout=30)
    results["git_diff_stat"] = gd["out"].strip()
except Exception as e:
    results["git_diff_stat"] = f"(error: {e})"

# --- Binary sizes / deps ---
log("[bench] Binary sizes")
try:
    def binary_info(path, label):
        info = {"exists": os.path.exists(path)}
        if not info["exists"]:
            return info
        info["size"] = os.path.getsize(path)
        strip_copy_dir = os.path.join(RUN, "strip-" + label)
        os.makedirs(strip_copy_dir, exist_ok=True)
        stripped = os.path.join(strip_copy_dir, "bin")
        shutil.copy2(path, stripped)
        rs = run_proc(["strip", stripped], timeout=120)
        info["strip_rc"] = rs["rc"]
        info["stripped_size"] = os.path.getsize(stripped)
        ldd = run_proc(["ldd", path], timeout=60)
        libs = []
        if ldd["rc"] == 0:
            for line in ldd["out"].splitlines():
                s = line.strip()
                if not s or "linux-vdso" in s or "ld-linux" in s:
                    continue
                libs.append(s)
        info["ldd_count"] = len(libs)
        rd = run_proc(["readelf", "-d", path], timeout=60)
        needed = len(re.findall(r"\(NEEDED\)", rd["out"])) if rd["rc"] == 0 else None
        info["needed"] = needed
        return info

    if blood_clean is not None and os.path.exists(blood_binary):
        results["blood_bin"] = binary_info(blood_binary, "blood")
    else:
        results["blood_bin"] = {"exists": False}
    results["rust_bin_personal"] = binary_info(RUST_PERSONAL, "rust")
except Exception as e:
    notes.append(f"Binary info error: {e}")

# --- Build itcli ---
log("[bench] Build itcli")
itcli = os.path.join(BLOOD, "out", "itcli")
itcli_ok = False
try:
    for attempt in range(1, 4):
        ri = run_proc(["blood", "build", "innertube", "-o", itcli], cwd=BLOOD, env=blood_build_env, timeout=900)
        if ri["rc"] == 0:
            itcli_ok = True
            break
        log(f"[bench] itcli build failed: {tail(ri['err'])}")
        if attempt < 3:
            time.sleep(15)
    if not itcli_ok:
        notes.append("itcli build failed; network metrics n/a")
except Exception as e:
    notes.append(f"itcli build error: {e}")

# --- Snapshots ---
log("[bench] Snapshots")
try:
    def parse_rune_stats(err_text):
        m = re.search(r"gpu init ([0-9.]+) ms, first frame ([0-9.]+) ms", err_text)
        if not m:
            return None
        return {"gpu_init_ms": float(m.group(1)), "first_frame_ms": float(m.group(2))}

    def measure_snapshot(label, cmd_builder, sandbox_name):
        env = sanitize_env(os.environ, sandbox_name)
        runs = []
        for i in range(5):
            png = os.path.join(TMP, "snap", f"{label}-demo-{i}.png")
            if os.path.exists(png):
                os.remove(png)
            cmd = cmd_builder(png)
            r = run_proc(cmd, env=env, timeout=120)
            dims = png_dims(png) if os.path.exists(png) else None
            rec = {
                "rc": r["rc"], "wall_ms": r["wall"] * 1000.0, "rss_kb": r["rss_kb"],
                "png_bytes": os.path.getsize(png) if os.path.exists(png) else 0,
                "dims": dims, "err": tail(r["err"], 500),
            }
            stats = parse_rune_stats(r["err"])
            if stats:
                rec["rune"] = stats
            runs.append(rec)
        ok_runs = [x for x in runs if x["rc"] == 0]
        out = {"runs": runs, "ok": len(ok_runs)}
        if ok_runs:
            out["median_wall_ms"] = statistics.median(x["wall_ms"] for x in ok_runs)
            out["min_wall_ms"] = min(x["wall_ms"] for x in ok_runs)
            out["max_wall_ms"] = max(x["wall_ms"] for x in ok_runs)
            out["median_rss_kb"] = statistics.median(x["rss_kb"] for x in ok_runs)
            out["png_bytes"] = ok_runs[-1]["png_bytes"]
            out["dims"] = ok_runs[-1]["dims"]
            rune_stats = [x["rune"] for x in ok_runs if "rune" in x]
            if rune_stats:
                out["rune_median_gpu_init_ms"] = statistics.median(x["gpu_init_ms"] for x in rune_stats)
                out["rune_median_first_frame_ms"] = statistics.median(x["first_frame_ms"] for x in rune_stats)
        return out

    if blood_clean is not None and os.path.exists(blood_binary):
        results["blood_snap"] = measure_snapshot(
            "blood",
            lambda png: [blood_binary, "--snap", png, "--scene", "demo", "--size", "1120x740"],
            "blood-snap",
        )
        log(f"[bench] blood snap median {results['blood_snap'].get('median_wall_ms')} ms")
    else:
        results["blood_snap"] = {"ok": 0}
    if os.path.exists(RUST_PERSONAL):
        results["rust_snap"] = measure_snapshot(
            "rust",
            lambda png: [RUST_PERSONAL, "--snap", png, "--scene", "demo", "--settle", "--size", "1120x740"],
            "rust-snap",
        )
        log(f"[bench] rust snap median {results['rust_snap'].get('median_wall_ms')} ms")
    else:
        results["rust_snap"] = {"ok": 0}
except Exception as e:
    notes.append(f"Snapshot measurement error: {e}")

# --- Network ---
log("[bench] Network")
try:
    if itcli_ok and os.path.exists(itcli):
        net_home = os.path.join(RUN, "net-home")
        def measure_net(label, args):
            totals, walls, phases_all, rcs, errs = [], [], [], [], []
            for i in range(5):
                shutil.rmtree(os.path.join(net_home, ".local", "share", "ytm-blood"), ignore_errors=True)
                os.makedirs(os.path.join(net_home, ".local", "share"), exist_ok=True)
                env = os.environ.copy()
                env.pop("DISPLAY", None)
                env.pop("WAYLAND_DISPLAY", None)
                env["HOME"] = net_home
                r = run_proc([itcli, "--timings"] + args, env=env, timeout=120)
                rcs.append(r["rc"])
                errs.append(tail(r["err"], 300))
                walls.append(r["wall"] * 1000.0)
                m = re.search(r"timings total=(\d+)ms(.*)", r["out"])
                if m:
                    totals.append(float(m.group(1)))
                    rest = m.group(2)
                    pd = {}
                    for k, v in re.findall(r"(\w+)=(\d+)ms", rest):
                        pd[k] = int(v)
                    phases_all.append(pd)
                else:
                    totals.append(None)
            ok = [t for t in totals if t is not None]
            out = {"runs_totals": totals, "runs_wall_ms": walls, "rcs": rcs, "errs": errs[-1]}
            if ok:
                out["median_total_ms"] = statistics.median(ok)
                out["median_wall_ms"] = statistics.median(walls)
                pkeys = sorted({k for d in phases_all for k in d})
                out["phase_medians"] = {k: statistics.median(d[k] for d in phases_all if k in d) for k in pkeys}
            return out

        results["net_search"] = measure_net("search", ["search", "daft punk"])
        log(f"[bench] net search median {results['net_search'].get('median_total_ms')}")
        results["net_home"] = measure_net("home", ["home"])
        log(f"[bench] net home median {results['net_home'].get('median_total_ms')}")
        results["net_stream"] = measure_net("stream", ["stream", "fa5IWHDbftI"])
        log(f"[bench] net stream median {results['net_stream'].get('median_total_ms')}")
    else:
        notes.append("Network timings n/a: itcli not built")
except Exception as e:
    notes.append(f"Network measurement error: {e}")

# --- Rust builds ---
log("[bench] Rust builds")
rust_env = os.environ.copy()
rust_env["CARGO_TARGET_DIR"] = RUST_TARGET
rust_clean = None
try:
    shutil.rmtree(RUST_TARGET, ignore_errors=True)
    log("[bench] rust clean build")
    r = run_proc(["cargo", "build", "--release", "-p", "ytm", "-j", "8"], cwd=ROOT, env=rust_env, timeout=10800)
    if r["rc"] == 0:
        rust_clean = r
        results["rust_clean_build"] = r["wall"]
        log(f"[bench] rust clean build {r['wall']:.2f}s")
    else:
        results["rust_clean_build"] = None
        notes.append(f"Rust clean build failed (rc={r['rc']}, timed_out={r['timed_out']}): {tail(r['err'], 500)}")
        log(f"[bench] rust clean build failed rc={r['rc']} timed_out={r['timed_out']}: {tail(r['err'])}")
except Exception as e:
    results["rust_clean_build"] = None
    notes.append(f"Rust clean build error: {e}")

try:
    if rust_clean is not None:
        log("[bench] rust no-op rebuild")
        rn = run_proc(["cargo", "build", "--release", "-p", "ytm", "-j", "8"], cwd=ROOT, env=rust_env, timeout=900)
        results["rust_noop_build"] = rn["wall"] if rn["rc"] == 0 else None
        if rn["rc"] != 0:
            notes.append(f"Rust no-op build failed: {tail(rn['err'], 300)}")
    else:
        results["rust_noop_build"] = None
except Exception as e:
    results["rust_noop_build"] = None
    notes.append(f"Rust no-op build error: {e}")

try:
    if rust_clean is not None:
        log("[bench] rust touch-one-file rebuild")
        subprocess.run(["touch", os.path.join(ROOT, "crates", "ytm", "src", "main.rs")], check=True)
        ri = run_proc(["cargo", "build", "--release", "-p", "ytm", "-j", "8"], cwd=ROOT, env=rust_env, timeout=1800)
        results["rust_incremental_build"] = ri["wall"] if ri["rc"] == 0 else None
        if ri["rc"] != 0:
            notes.append(f"Rust touch rebuild failed: {tail(ri['err'], 300)}")
    else:
        results["rust_incremental_build"] = None
except Exception as e:
    results["rust_incremental_build"] = None
    notes.append(f"Rust incremental build error: {e}")

try:
    if rust_clean is not None:
        fresh = os.path.join(RUST_TARGET, "release", "ytm")
        if os.path.exists(fresh):
            results["rust_fresh_bin_size"] = os.path.getsize(fresh)
except Exception:
    pass

# --- Smoke play ---
log("[bench] Smoke play")
try:
    main_blood = os.path.join(BLOOD, "app", "main.blood")
    smoke_src = os.path.exists(main_blood) and "--smoke-play" in open(main_blood, "r", encoding="utf-8", errors="replace").read()
    results["smoke_available"] = False
    if smoke_src and os.path.exists(blood_binary):
        blob_has = b"smoke-play:" in open(blood_binary, "rb").read()
        if not blob_has:
            log("[bench] rebuilding Blood app to pick up smoke-play")
            rr = run_proc(["blood", "build", "-o", blood_binary], cwd=app_dir, env=blood_build_env, timeout=600)
            blob_has = rr["rc"] == 0 and b"smoke-play:" in open(blood_binary, "rb").read()
        if blob_has:
            env = sanitize_env(os.environ, "smoke")
            r = run_proc([blood_binary, "--smoke-play", "fa5IWHDbftI"], env=env, timeout=60)
            results["smoke"] = {
                "rc": r["rc"], "wall_ms": r["wall"] * 1000.0, "rss_kb": r["rss_kb"],
                "out": r["out"], "err": tail(r["err"], 500), "timed_out": r["timed_out"],
            }
            results["smoke_available"] = True
            log(f"[bench] smoke-play rc={r['rc']} rss={r['rss_kb']} wall={r['wall']:.1f}s")
        else:
            notes.append("smoke-play in source but not present in built binary")
except Exception as e:
    notes.append(f"Smoke play measurement error: {e}")

# --- Markdown ---
rows = []
def row(metric, blood, rust, note=""):
    rows.append((metric, str(blood), str(rust), note))

bl = results.get("blood_loc", {})
rl = results.get("rust_loc", {})
fl = results.get("feature_loc", {})
row("LOC: code (no tests)",
    f"{bl.get('code', 'n/a'):,}" if bl else "n/a",
    f"{rl.get('code', 'n/a'):,}" if rl else "n/a",
    "Blood packages app/model/innertube/auth/player/mpris; Rust crates/*/src/**/*.rs")
row("LOC: tests",
    f"{bl.get('test', 'n/a'):,}" if bl else "n/a",
    f"{rl.get('test', 'n/a'):,}" if rl else "n/a",
    "Blood *_tests.blood/tests.blood; Rust inline #[cfg(test)] to EOF (rough)")
row("LOC: C shims",
    f"{bl.get('c', 'n/a'):,}" if bl else "n/a",
    "0 (none)",
    "Blood player/mpv_shim.c + mpris/dbus_shim.c")
if fl:
    row("LOC: feature-scoped (code / tests)",
        f"{bl.get('code', 0):,} / {bl.get('test', 0):,} (all Blood packages)" if bl else "n/a",
        f"{fl.get('rust_code', 0):,} / {fl.get('rust_test', 0):,}",
        f"Rust subset of {fl.get('files')} corresponding files; excludes downloads/lyrics/library/explore/settings/discord/updates")

bb = results.get("blood_bin", {})
rb = results.get("rust_bin_personal", {})
row("Binary size (unstripped)",
    fmt_bytes_mb(bb["size"]) if bb.get("exists") else "build failed",
    fmt_bytes_mb(rb["size"]) if rb.get("exists") else "n/a",
    "Blood fresh build at blood/out/ytm; Rust prebuilt /home/hedi/Work/personal/ytm/target/release/ytm")
row("Binary size (stripped copy)",
    fmt_bytes_mb(bb["stripped_size"]) if bb.get("exists") else "n/a",
    fmt_bytes_mb(rb["stripped_size"]) if rb.get("exists") else "n/a",
    "strip on copies in /tmp/opencode/bench/run")
row("Dynamic deps (ldd libs; direct NEEDED)",
    f"{bb.get('ldd_count', 'n/a')}; {bb.get('needed', 'n/a')}" if bb.get("exists") else "n/a",
    f"{rb.get('ldd_count', 'n/a')}; {rb.get('needed', 'n/a')}" if rb.get("exists") else "n/a",
    "ldd lines excluding vdso/loader; readelf DT_NEEDED count")
row("Clean build time",
    fmt_sec(results["blood_clean_build"]) if results.get("blood_clean_build") else "build failed",
    fmt_sec(results["rust_clean_build"]) if results.get("rust_clean_build") else "build failed",
    "fresh BLOOD_DB; fresh target/, cargo -j 8")
if results.get("blood_clean_build_cold_cache"):
    row("Clean build time (BLOOD_OBJ_CACHE=0)",
        fmt_sec(results["blood_clean_build_cold_cache"]),
        "n/a",
        f"Blood fresh BLOOD_DB without global ~/.cache/blood object reuse (normal clean build: {fmt_sec(results['blood_clean_build']) if results.get('blood_clean_build') else 'n/a'})")
row("No-op rebuild time",
    fmt_sec(results["blood_noop_build"]) if results.get("blood_noop_build") is not None else "n/a",
    fmt_sec(results["rust_noop_build"]) if results.get("rust_noop_build") is not None else "n/a")
row("One-line / one-file incremental rebuild",
    fmt_sec(results["blood_incremental_build"]) if results.get("blood_incremental_build") else "n/a",
    fmt_sec(results["rust_incremental_build"]) if results.get("rust_incremental_build") else "n/a",
    "Blood: append comment to app/main.blood then restore; Rust: touch crates/ytm/src/main.rs")

bs = results.get("blood_snap", {})
rs = results.get("rust_snap", {})
row("Snapshot render median wall time (5x)",
    fmt_ms(bs["median_wall_ms"]) if bs.get("ok") else "n/a",
    fmt_ms(rs["median_wall_ms"]) if rs.get("ok") else "n/a",
    "Blood --snap demo; Rust --snap demo --settle 1120x740")
row("Snapshot render peak RSS median (5x)",
    fmt_mib_from_kb(bs["median_rss_kb"]) if bs.get("ok") else "n/a",
    fmt_mib_from_kb(rs["median_rss_kb"]) if rs.get("ok") else "n/a")
if bs.get("ok") and rs.get("ok"):
    row("Snapshot PNG size / dimensions",
        f"{bs['png_bytes']:,} B / {bs['dims'][0]}x{bs['dims'][1]}" if bs.get("dims") else "n/a",
        f"{rs['png_bytes']:,} B / {rs['dims'][0]}x{rs['dims'][1]}" if rs.get("dims") else "n/a")

for label, key in (("search 'daft punk'", "net_search"), ("home", "net_home"), ("stream fa5IWHDbftI", "net_stream")):
    r = results.get(key, {})
    row(f"Network: itcli --timings {label} (median 5x)",
        f"{r['median_total_ms']:.0f} ms" if r.get("median_total_ms") is not None else "n/a",
        "n/a",
        "Rust ytm CLI has no search/home/stream subcommand")

if results.get("smoke_available") and results.get("smoke"):
    sm = results["smoke"]
    max_pos = re.search(r"max_pos=([0-9.]+)", sm.get("out", ""))
    samples = re.search(r"samples=(\d+)", sm.get("out", ""))
    detail = f"video fa5IWHDbftI, volume=0, ao=null; rc={sm['rc']}, wall={sm['wall_ms']/1000:.1f} s"
    if samples:
        detail += f", samples={samples.group(1)}"
    if max_pos:
        detail += f", max_pos={max_pos.group(1)}"
    if sm.get("timed_out"):
        detail += ", TIMED OUT"
    row("Smoke-play peak RSS", fmt_mib_from_kb(sm["rss_kb"]), "n/a", detail)
else:
    row("Smoke-play peak RSS", "n/a", "n/a", "blood/out/ytm --smoke-play not available when run")

lines = []
lines.append("| Metric | Blood | Rust | Notes |")
lines.append("|---|---|---|---|")
for m, b, r, n in rows:
    lines.append(f"| {m} | {b} | {r} | {n} |")

md = []
md.append("# Blood vs Rust ytm benchmarks")
md.append("")
md.append("Generated by blood/bench/run.sh. All measurements ran sequentially on this machine (never a Blood build and a Rust build at the same time). Runtime commands ran headless with DISPLAY/WAYLAND_DISPLAY unset and sandboxed HOME/XDG_* under /tmp/opencode/bench/run/; the user's ~/.local/share/ytm was not touched.")
md.append("")
md.append("## Summary")
md.append("")
md.extend(lines)
md.append("")
md.append("## Notes and methodology")
md.append("")
md.append("- **LOC:** Blood counts all .blood files in blood/{app,model,innertube,auth,player,mpris}; tests are files named *_tests.blood or tests.blood; C shims are .c files in those packages. Rust counts crates/{ytm,ytm-core}/src/**/*.rs; test LOC is approximated from the first top-level #[cfg(test)] to end of file. Both include comments/blank lines.")
md.append("- **Feature-scoped Rust subset:** corresponding model/client/innertube/stream/auth/player/media_controls plus main/home/search/playback/queue/core UI files (excludes downloads, lyrics, library editing, explore, settings, Discord, updates, which the Blood prototype also lacks).")
md.append("- **Binary sizes:** decimal MB. Blood binary was freshly built by this run; Rust binary is the prebuilt /home/hedi/Work/personal/ytm/target/release/ytm (read-only). strip ran on copies.")
md.append("- **Builds:** Blood clean build used a fresh BLOOD_DB=blood/.blood/db-bench; a second fresh-DB build with BLOOD_OBJ_CACHE=0 measured the effect of the global ~/.cache/blood object cache. Blood incremental build appended a marker comment to blood/app/main.blood and restored the original bytes (sha-verified). Rust clean build used CARGO_TARGET_DIR=<worktree>/target cargo build --release -p ytm -j 8; incremental touched crates/ytm/src/main.rs (content unchanged).")
md.append(f"- **Blood incremental restore:** {results.get('blood_incremental_restore', 'n/a')}; exact sha256 match: {results.get('blood_incremental_exact', 'n/a')}.")
md.append(f"- **git diff --stat after run:** {results.get('git_diff_stat', 'n/a') or '(empty)'} (blood/ is untracked in this worktree).")
md.append("- **Snapshot comparison:** Blood --snap renders a single headless frame from fixture state (step_host_with + present + screenshot). Rust uses Rune tooling --snap --settle, which gives layout/animations time to settle and includes GPU init/setup; both invoked with --scene demo --size 1120x740. Repeated 5x; medians reported.")
if bs.get("ok"):
    md.append(f"- **Blood snapshot runs (wall ms):** {', '.join(f'{x['wall_ms']:.1f}' for x in bs['runs'])}; peak RSS (MiB): {', '.join(f'{x['rss_kb']/1024:.1f}' for x in bs['runs'])}.")
if rs.get("ok"):
    md.append(f"- **Rust snapshot runs (wall ms):** {', '.join(f'{x['wall_ms']:.1f}' for x in rs['runs'])}; peak RSS (MiB): {', '.join(f'{x['rss_kb']/1024:.1f}' for x in rs['runs'])}.")
    if rs.get("rune_median_gpu_init_ms") is not None:
        md.append(f"- **Rust Rune stats (median of runs):** gpu init {rs['rune_median_gpu_init_ms']:.1f} ms, first frame {rs['rune_median_first_frame_ms']:.1f} ms.")
for key, label in (("net_search", "search 'daft punk'"), ("net_home", "home"), ("net_stream", "stream fa5IWHDbftI")):
    r = results.get(key)
    if r and r.get("median_total_ms") is not None:
        ph = ", ".join(f"{k}={v:.0f}ms" for k, v in sorted(r.get("phase_medians", {}).items()))
        md.append(f"- **Network {label}:** totals={r['runs_totals']} ms; median {r['median_total_ms']:.0f} ms; median wall {r['median_wall_ms']:.0f} ms; phases median: {ph}. 5 fresh runs with isolated HOME; cached ytm-blood data cleared before each run to avoid stale stream URL hits.")
    elif r:
        md.append(f"- **Network {label}:** failed/n/a (totals={r.get('runs_totals')}, errors={r.get('errs')}).")
if results.get("smoke_available") and results.get("smoke"):
    sm = results["smoke"]
    md.append("- **Smoke-play:** blood/out/ytm --smoke-play fa5IWHDbftI (headless Runner, mpv ao=null, volume=0). Output tail:")
    out_tail = sm.get("out", "").strip().splitlines()[-6:]
    if not out_tail:
        out_tail = ["(no stdout before timeout)" if sm.get("timed_out") else "(no output)"]
    if sm.get("err", "").strip():
        out_tail = out_tail + ["stderr: " + sm["err"].strip().splitlines()[-1]]
    md.append("~~~")
    md.extend(out_tail)
    md.append("~~~")
else:
    md.append("- **Smoke-play:** n/a (blood/out/ytm --smoke-play not available when run).")
if notes:
    md.append("")
    md.append("## Errors / caveats")
    md.append("")
    for n in notes:
        md.append(f"- {n}")

md_text = "\n".join(md) + "\n"
with open(os.path.join(BENCH, "results.md"), "w", encoding="utf-8") as f:
    f.write(md_text)
print(md_text)
PY
fi
python3 "$BLOOD/bench/perf.py" "$ROOT"

