#!/usr/bin/env python3
"""Measures frames, startup, idle memory and parsing, and writes the tables of bench/results.md.

Run it on an idle PC: tools/build.sh && bench/perf.py [--flags]
--flags also compares Blood's optimization flags, which builds the app six times.
"""
import argparse
import os
import re
import shutil
import statistics
import subprocess
import sys
import time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
OUT = os.path.join(ROOT, "out")
RUN = os.path.join(OUT, "bench")
RESULTS = os.path.join(ROOT, "bench", "results.md")
BEGIN, END = "<!-- perf-begin -->", "<!-- perf-end -->"

CASES = {
    "idle": "Nothing changed",
    "scroll": "Scroll step on home",
    "hover": "Hover change on home",
    "tick": "Player tick: only the progress bar moves",
    "search200": "Search with 200 rows, nothing changed",
    "invalidate": "Forced full rebuild",
}
FLAGS = {
    "default": [],
    "--release": ["--release"],
    "--opt 3": ["--opt", "3"],
    "--opt s": ["--opt", "s"],
    "--lto thin": ["--lto", "thin"],
    "--lto full": ["--lto", "full"],
}


def log(message):
    print("[perf] " + message, file=sys.stderr, flush=True)


def build(package, name, flags=()):
    log(" ".join(["build", package, *flags]))
    path = os.path.join(RUN, name)
    command = '. tools/env.sh && exec blood build "$@"'
    subprocess.run(["bash", "-c", command, "blood", package, *flags, "-o", path], cwd=ROOT, check=True,
                   stdout=subprocess.DEVNULL)
    return path


def app_env():
    """No display, and a home folder of its own: a run must not open a window or reach the user's data."""
    home = os.path.join(RUN, "home")
    os.makedirs(home, exist_ok=True)
    hidden = ("DISPLAY", "WAYLAND_DISPLAY", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME")
    env = {key: value for key, value in os.environ.items() if key not in hidden}
    env["HOME"] = home
    return env


def run(*command):
    done = subprocess.run(command, cwd=ROOT, env=app_env(), capture_output=True, text=True, timeout=120)
    if done.returncode != 0:
        sys.exit(f"{' '.join(command)} exited {done.returncode}\n{done.stderr[-800:]}")
    return done.stdout


def fields(line):
    return dict(token.split("=", 1) for token in line.split() if "=" in token)


def frame_runs(binary, case, count, runs):
    """The first frame of each run, and all the later ones."""
    first, later = [], []
    for _ in range(runs):
        out = run(binary, "--case", case, "--frames", str(count), "--headless-render", os.path.join(RUN, "frame.png"))
        frames = [fields(line) for line in out.splitlines() if line.startswith("frame ")]
        first += frames[:1]
        later += frames[1:]
    return first, later


def ms(frames, key, quantile=0.5):
    values = sorted(int(frame[key]) / 1e6 for frame in frames)
    return values[round((len(values) - 1) * quantile)]


def median_allocs(frames):
    return round(statistics.median(int(frame["allocs"]) for frame in frames))


def frame_tables(binary):
    steady = ["| Frame | p50 ms | p99 ms | Layout and draw p50 ms | Present p50 ms | Heap allocations | Nodes |",
              "| --- | --- | --- | --- | --- | --- | --- |"]
    cold = ["| First frame | p50 ms | Layout and draw p50 ms | Present p50 ms | Heap allocations |",
            "| --- | --- | --- | --- | --- |"]
    names = {"idle": "Playing", "scroll": "Home", "search200": "Search with 200 rows"}
    for case, label in CASES.items():
        log("frames: " + case)
        first, later = frame_runs(binary, case, 100, 5)
        steady.append(f"| {label} | {ms(later, 'total_ns'):.2f} | {ms(later, 'total_ns', 0.99):.2f} "
                      f"| {ms(later, 'step_ns'):.2f} | {ms(later, 'present_ns'):.2f} "
                      f"| {median_allocs(later)} | {later[-1]['nodes']} |")
        if case in names:
            cold.append(f"| {names[case]} | {ms(first, 'total_ns'):.1f} | {ms(first, 'step_ns'):.1f} "
                        f"| {ms(first, 'present_ns'):.1f} | {median_allocs(first)} |")
    return steady + [""] + cold


def startup_ms(binary):
    times = []
    for _ in range(7):
        started = time.monotonic_ns()
        out = run(binary, "--case", "startup", "--headless-render", os.path.join(RUN, "startup.png"))
        times.append((int(re.search(r"first_present_ns=(\d+)", out)[1]) - started) / 1e6)
    return statistics.median(times)


def idle_memory_mib(binary):
    command = [binary, "--case", "runner-idle", "--seconds", "5", "--headless-render", os.path.join(RUN, "idle.png")]
    process = subprocess.Popen(command, cwd=ROOT, env=app_env(), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    samples = []
    time.sleep(0.5)
    while process.poll() is None:
        with open(f"/proc/{process.pid}/status", encoding="utf-8") as status:
            samples += [int(line.split()[1]) / 1024 for line in status if line.startswith("VmRSS:")]
        time.sleep(0.2)
    return statistics.median(samples)


def parse_result(binary):
    out = [run(binary, "--iterations", "10") for _ in range(5)]
    size = int(re.search(r"read (\d+) bytes", out[0])[1])
    totals = [re.search(r"total_ns=(\d+) allocs_total=(\d+)", text) for text in out]
    return size, statistics.median(int(t[1]) for t in totals) / 1e7, int(totals[0][2]) // 10


def flag_table():
    rows = ["| Flags | `ytm` size | Player tick p50 / p99 ms | Hover p50 / p99 ms |", "| --- | --- | --- | --- |"]
    for label, flags in FLAGS.items():
        size = os.path.getsize(build("app", "ytm", flags)) / 1e6
        frames = build("bench/frames", "frames", flags)
        cells = []
        for case in ("tick", "hover"):
            later = frame_runs(frames, case, 60, 3)[1]
            cells.append(f"{ms(later, 'total_ns'):.2f} / {ms(later, 'total_ns', 0.99):.2f}")
        rows.append(f"| {label} | {size:.1f} MB | {cells[0]} | {cells[1]} |")
    return rows


def main():
    arguments = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    arguments.add_argument("--flags", action="store_true", help="also compare Blood's optimization flags")
    options = arguments.parse_args()
    shutil.rmtree(RUN, ignore_errors=True)
    os.makedirs(RUN)
    frames = build("bench/frames", "frames")
    parse = build("bench/parse", "parse")

    lines = [f"Measured on {time.strftime('%d %b %Y')}, load average {os.getloadavg()[0]:.1f}.", "", "## Frames", ""]
    lines += frame_tables(frames)
    log("startup, memory, parsing")
    size, parse_ms, allocations = parse_result(parse)
    lines += ["", "## Startup, memory, parsing", "", "| | |", "| --- | --- |",
              f"| Start to first frame | {startup_ms(frames):.0f} ms |",
              f"| Memory of an idle window | {idle_memory_mib(frames):.0f} MiB |",
              f"| Parse a search response of {size // 1024} KiB | {parse_ms:.2f} ms, {allocations} heap allocations |"]
    if options.flags:
        lines += ["", "## Build flags", ""] + flag_table()

    with open(RESULTS, encoding="utf-8") as file:
        text = file.read()
    before, after = text[:text.index(BEGIN)], text[text.index(END):]
    with open(RESULTS, "w", encoding="utf-8") as file:
        file.write(before + BEGIN + "\n" + "\n".join(lines) + "\n" + after)
    print("\n".join(lines))


if __name__ == "__main__":
    main()