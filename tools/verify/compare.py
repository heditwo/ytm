#!/usr/bin/env python3
"""Compares two builds of ytm. Called by run.sh: compare.py CHECK BASE_BIN HEAD_BIN REPORT_DIR DUMP_KEY

Every program runs without a display and with an empty home folder of its own.
Exit code: 0 same, 1 different or broken, 2 not known because the base fails too.
"""
import concurrent.futures
import contextlib
import ctypes
import difflib
import json
import os
import re
import shutil
import signal
import statistics
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
PASS, FAIL, UNSURE = 0, 1, 2

SIZES = {"normal": "1120x740", "small": "900x600", "big": "1600x1000"}
SONG = "KzLlVKXKnyU"
PAGES = {
    "home": [],
    "search": ["--query", "daft punk"],
    "album": ["--open-collection", "MPREb_K8qWMWVqXGi"],
}

TIME_FACTOR, TIME_SLACK_MS = 1.15, 0.02
ALLOC_FACTOR = 1.02
INSTRUCTION_FACTOR = 1.05
ROUNDS, MAX_ROUNDS = 5, 20


@contextlib.contextmanager
def sandbox():
    home = tempfile.mkdtemp(prefix="ytm-verify.", dir=os.environ.get("TMPDIR"))
    os.mkdir(home + "/run", 0o700)
    drop = ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "XDG_DATA_HOME", "XDG_CACHE_HOME",
            "XDG_CONFIG_HOME", "XDG_STATE_HOME")
    env = {k: v for k, v in os.environ.items() if k not in drop}
    # libwayland finds a compositor in the runtime folder without WAYLAND_DISPLAY.
    env.update(HOME=home, XDG_RUNTIME_DIR=home + "/run", CI="1")
    try:
        yield env
    finally:
        shutil.rmtree(home, ignore_errors=True)


def run(cmd, timeout=90):
    """Exit code and output; a program that takes too long gets the code of its kill signal."""
    with sandbox() as env, tempfile.TemporaryFile() as err:
        p = subprocess.Popen(cmd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=err,
                             start_new_session=True)
        try:
            out = p.communicate(timeout=timeout)[0]
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
            out = p.communicate()[0]
        err.seek(0)
        return p.returncode, out.decode(errors="replace"), err.read().decode(errors="replace")


def count_instructions(cmd):
    """Instructions that a program and its threads run outside the kernel; None if the CPU counter is not available."""
    PERF_EVENT_OPEN = 298  # x86-64
    HARDWARE, INSTRUCTIONS = 0, 1
    DISABLED, INHERIT, NO_KERNEL, NO_HYPERVISOR, ENABLE_ON_EXEC = 1, 1 << 1, 1 << 5, 1 << 6, 1 << 12
    size = 112
    flags = DISABLED | INHERIT | NO_KERNEL | NO_HYPERVISOR | ENABLE_ON_EXEC
    attr = struct.pack("IIQQQQQ", HARDWARE, size, INSTRUCTIONS, 0, 0, 0, flags).ljust(size, b"\0")
    fd = ctypes.CDLL(None, use_errno=True).syscall(PERF_EVENT_OPEN, attr, 0, -1, -1, 0)
    if fd < 0:
        return None
    try:
        code, out, err = run(cmd)
        if code != 0:
            raise RuntimeError(f"{' '.join(cmd)} exits with {code}: {(out + err).strip()[-300:]}")
        return struct.unpack("q", os.read(fd, 8))[0] or None
    finally:
        os.close(fd)


def together(*calls):
    with concurrent.futures.ThreadPoolExecutor(len(calls)) as pool:
        return [f.result() for f in [pool.submit(*call) for call in calls]]


def snapshots(base, head, report, _):
    shots = []
    for line in open(HERE + "/scenes.txt"):
        scene, *sizes = line.split()
        shots += [(scene, size) for size in ["normal"] + sizes]
    for side in ("base", "head", "diff"):
        os.makedirs(f"{report}/snapshots/{side}")

    def shoot(shot):
        scene, size = shot
        name = scene if size == "normal" else f"{scene}-{size}"
        paths = {}
        for side, bin_dir in (("base", base), ("head", head)):
            paths[side] = f"{report}/snapshots/{side}/{name}.png"
            code, _, err = run([bin_dir + "/ytm", "--snap", paths[side], "--scene", scene, "--size", SIZES[size]])
            if code != 0 or not os.path.exists(paths[side]):
                return name, f"{side} exits with {code}: {err.strip()[-200:]}"
        if open(paths["base"], "rb").read() == open(paths["head"], "rb").read():
            return name, None
        diff = subprocess.run(["magick", "compare", "-metric", "AE", paths["base"], paths["head"],
                               f"{report}/snapshots/diff/{name}.png"], capture_output=True, text=True)
        if diff.returncode == 0:
            return name, None
        return name, f"{diff.stderr.strip().split(' ')[0]} pixels differ"

    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        results = list(pool.map(shoot, shots))
    bad = [f"{name}: {problem}" for name, problem in results if problem]
    for line in bad:
        print("  " + line)
    if bad:
        print(f"  images: {report}/snapshots/diff")
    print(f"  {len(results) - len(bad)} of {len(results)} are the same")
    return FAIL if bad else PASS


def without_every(value, n, count):
    """A copy that lacks every nth key, to reach the parsers' fallbacks."""
    if isinstance(value, list):
        return [without_every(v, n, count) for v in value]
    if not isinstance(value, dict):
        return value
    kept = {}
    for key, v in value.items():
        count[0] += 1
        if count[0] % n or key in ("contents", "tabs", "content", "tabRenderer", "sectionListRenderer"):
            kept[key] = without_every(v, n, count)
    return kept


def parser_inputs(fixtures, folder):
    for f in sorted(os.listdir(fixtures)):
        name = f.removesuffix(".json")
        shutil.copy(f"{fixtures}/{f}", f"{folder}/{name}.json")
        value = json.load(open(f"{fixtures}/{f}"))
        for n in (17, 37, 101):
            with open(f"{folder}/{name}.without{n}.json", "w") as out:
                json.dump(without_every(value, n, [0]), out, ensure_ascii=False)
    for name, text in (("empty", "{}"), ("array", "[1]"), ("cut", '{"contents":')):
        open(f"{folder}/{name}.json", "w").write(text)


def dump_parsers(program, folder, out_path):
    code, out, err = run([program] + [f"{folder}/{f}" for f in sorted(os.listdir(folder))])
    out = out.replace(folder + "/", "")
    # One value on a line, so that a diff shows the value that changed.
    lines = re.sub(r"(?<=[\[{,]) (?=\w+(?:\.\w+)* ?[{:])|(?<=\[)(?=\w+(?:\.\w+)* ?\{)", "\n  ", out)
    open(out_path, "w").write(lines)
    if code != 0:
        raise RuntimeError(f"{program} exits with {code}: {err.strip()[-300:]}")
    answers = {}
    for block in lines.split("=== ")[1:]:
        title, _, body = block.partition("\n")
        answers[title] = body
    return answers


def parsers(base, head, report, dump_key):
    folder = report + "/parsers/inputs"
    os.makedirs(folder)
    parser_inputs(report + "/fixtures", folder)
    for bin_dir in (base, head):
        if not os.path.exists(f"{bin_dir}/parsers-{dump_key}"):
            print(f"  the parser dump does not build: {bin_dir}/build.log\n"
                  "  When a parser has new parameters, add a block for it to tools/verify/parsers.blood.in")
            return FAIL
    try:
        old, new = (dump_parsers(f"{bin_dir}/parsers-{dump_key}", folder, f"{report}/parsers/{side}.txt")
                    for side, bin_dir in (("base", base), ("head", head)))
    except RuntimeError as e:
        print(f"  {e}")
        return FAIL
    kinds = {title.split()[1] for title in old}
    lost = sorted(kinds - {title.split()[1] for title in new})
    if lost:
        print(f"  not found in head: {', '.join(lost)}. Add the new names to tools/verify/parsers.blood.in")
    changed = [t for t in old if t in new and old[t] != new[t]]
    with open(report + "/parsers/changes.diff", "w") as out:
        for title in changed:
            out.writelines(difflib.unified_diff(old[title].splitlines(True), new[title].splitlines(True),
                                                "base " + title, "head " + title, n=1))
    for title in changed[:10]:
        print(f"  {title}: differs")
    if changed:
        print(f"  {len(changed)} answers differ: {report}/parsers/changes.diff")
    answers = sum(1 for body in old.values() if not body.startswith("error "))
    print(f"  {len(old) - len(changed)} of {len(old)} answers are the same "
          f"({len(kinds)} parsers, {len(os.listdir(folder))} files, {answers} answers without an error)")
    return FAIL if lost or changed or not answers else PASS


def frames_command(bin_dir, case, frames, shot):
    return [bin_dir + "/bench-frames", "--case", case, "--frames", str(frames), "--headless-render", shot + "/frame.png"]


def frame_numbers(bin_dir, case):
    with tempfile.TemporaryDirectory() as shot:
        code, out, err = run(frames_command(bin_dir, case, 100, shot))
    frames = [dict(field.split("=", 1) for field in line.split()[1:])
              for line in out.splitlines() if line.startswith("frame ")]
    if code != 0 or len(frames) != 101:
        raise RuntimeError(f"frames --case {case} exits with {code}: {err.strip()[-300:]}")
    first, steady = frames[0], frames[1:]
    # An unchanged search page draws nothing after its first frame, so that frame is what counts.
    timed = [first] if case == "search200" else steady
    return {
        "step_ms": statistics.median(int(f["step_ns"]) for f in timed) / 1e6,
        "total_ms": statistics.median(int(f["total_ns"]) for f in timed) / 1e6,
        "allocs": statistics.median(int(f["allocs"]) for f in steady),
        "first_allocs": int(first["allocs"]),
        "nodes": int(steady[-1]["nodes"]),
        "kinds": " ".join(sorted({f["kind"] for f in steady})),
    }


def frame_instructions(bin_dir, case):
    """Thousands for one frame: a long run less a short one, so that the start does not count."""
    counts = []
    with tempfile.TemporaryDirectory() as shot:
        for frames in (200, 1200):
            runs = [count_instructions(frames_command(bin_dir, case, frames, shot)) for _ in range(3)]
            if None in runs:
                return None
            counts.append(min(runs))
    return (counts[1] - counts[0]) / 1000 / 1000


def parse_numbers(bin_dir, fixture):
    code, out, err = run([bin_dir + "/bench-parse", "--path", fixture, "--iterations", "200"])
    found = re.search(r"iterations=(\d+) total_ns=(\d+) allocs_total=(\d+)", out)
    if code != 0 or not found:
        raise RuntimeError(f"parse exits with {code}: {(out + err).strip()[-300:]}")
    n, ns, allocs = map(int, found.groups())
    return {"total_ms": ns / n / 1e6, "allocs": allocs / n}


def bench(base, head, report, _):
    cases = {case: (frame_numbers, case) for case in ("tick", "hover", "search200")}
    cases["parse"] = (parse_numbers, report + "/fixtures/search.json")
    bin_dirs = {"base": base, "head": head}
    result = PASS
    rows = []
    for case, (measure, arg) in cases.items():
        best = {}
        rounds = 0
        try:
            while True:
                for side in ("base", "head") if rounds % 2 else ("head", "base"):
                    got = measure(bin_dirs[side], arg)
                    for key, value in got.items():
                        # Other work on the computer only adds time, so the fastest round is the true one.
                        if key.endswith("_ms"):
                            got[key] = min(value, best.get(side, got)[key])
                    best[side] = got
                rounds += 1
                slow = [k for k, v in best["head"].items()
                        if k.endswith("_ms") and v > best["base"][k] * TIME_FACTOR + TIME_SLACK_MS]
                if rounds >= ROUNDS and not slow or rounds >= MAX_ROUNDS:
                    break
            if case in ("tick", "hover"):
                for side in best:
                    best[side]["instructions"] = frame_instructions(bin_dirs[side], case)
        except RuntimeError as e:
            print(f"  {e}")
            result = FAIL
            continue
        for key, old in best["base"].items():
            new = best["head"][key]
            if key.endswith("_ms"):
                ok, shown = key not in slow, (f"{old:.3f}", f"{new:.3f}")
            elif key == "instructions":
                if old is None or new is None:
                    print(f"  {case}: this computer does not let a program count its instructions")
                    continue
                ok, shown = new <= old * INSTRUCTION_FACTOR, (f"{old:.0f}k", f"{new:.0f}k")
            elif key == "allocs" and case != "parse":
                ok, shown = new <= old, (f"{old:g}", f"{new:g}")
            elif "allocs" in key:
                ok, shown = new <= old * ALLOC_FACTOR, (f"{old:g}", f"{new:g}")
            else:
                ok, shown = new == old, (str(old), str(new))
            rows.append((case, key, *shown, "ok" if ok else "WORSE" if key != "kinds" else "CHANGED"))
            if not ok:
                result = FAIL
    for case, key, old, new, verdict in [("case", "number", "base", "head", ""), *rows]:
        print(f"  {case:<10} {key:<13} {old:>12} {new:>12}  {verdict}".rstrip())
    return result


def fields(line):
    return dict(re.findall(r"(\w+)=(\S*)", line))


def live_page(bin_dir, args, png):
    code, out, err = run([bin_dir + "/ytm", "--live", "--snap", png, "--size", "1120x740", *args], timeout=60)
    line = next((l for l in out.splitlines() if l.startswith("live snap:")), "")
    got = fields(line)
    got["ok"] = code == 0 and got.get("ok") == "true" and int(got.get("images", 0)) > 0 and got.get("failed") == "0"
    got["text"] = line.removeprefix("live snap: ") or f"exit code {code} {err.strip()[-200:]}"
    return got


def live(base, head, report, _):
    os.makedirs(report + "/live")
    result = PASS
    for page, args in PAGES.items():
        for _attempt in range(3):
            old, new = together(*((live_page, bin_dir, args, f"{report}/live/{page}-{side}.png")
                                  for side, bin_dir in (("base", base), ("head", head))))
            problem = None
            if not new["ok"]:
                problem = "did not load"
            elif old["ok"]:
                if new["tracks"] != old["tracks"]:
                    problem = "another number of tracks"
                # YouTube gives each signed-out visitor another home page.
                elif not 0.7 <= int(new["images"]) / int(old["images"]) <= 1.4:
                    problem = "another number of covers"
            if not problem:
                break
        status = PASS if not problem else FAIL if old["ok"] else UNSURE
        print(f"  {page}: {problem or 'ok'}\n    base {old['text']}\n    head {new['text']}")
        result = FAIL if FAIL in (status, result) else max(status, result)
    return result


def play(bin_dir):
    code, out, err = run([bin_dir + "/ytm", "--smoke-play", SONG], timeout=60)
    lines = [l for l in out.splitlines() if l.startswith("smoke-play:")]
    text = lines[-1] if lines else f"exit code {code} {err.strip()[-200:]}"
    return code == 0 and "ok=true" in text, fields(text).get("resolve", ""), text


def smoke(base, head, _report, _):
    for _attempt in range(3):
        (old_ok, old_way, old_text), (new_ok, new_way, new_text) = together((play, base), (play, head))
        # Playback through yt-dlp works too, but hides a broken request to YouTube.
        same_way = not old_ok or new_way == old_way
        if new_ok and same_way:
            break
    print(f"  base {old_text}\n  head {new_text}")
    if new_ok and same_way:
        return PASS
    return FAIL if old_ok else UNSURE


if __name__ == "__main__":
    checks = {"snapshots": snapshots, "parsers": parsers, "bench": bench, "live": live, "smoke": smoke}
    sys.exit(checks[sys.argv[1]](*sys.argv[2:6]))
