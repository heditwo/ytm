#!/usr/bin/env bash
set -euo pipefail
QA_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BLOOD_ROOT="$(cd "$QA_DIR/../.." && pwd)"
. "$BLOOD_ROOT/tools/env.sh"
export PATH="/home/hedi/Work/worktrees/ytm/blood-work/bin:$PATH"
export BLOOD_DB="$BLOOD_ROOT/.blood/db-qa"
export BLOOD_JOBS=4
mkdir -p "$BLOOD_ROOT/.blood" "$QA_DIR/runs"
WORK="$QA_DIR/work"
rm -rf "$WORK"
PATCH_SRC="$WORK/patchsrc"
TESTS_FILE="$QA_DIR/testfiles.txt"
TIMEOUT_SECS="${QA_TIMEOUT:-300}"

PKGS=(ui ui.app ui.tokens ui.authority ui.doc ui.handoff ui.render_plan)
declare -A DEST=(
  [ui]=ui
  [ui.app]=ui/app
  [ui.tokens]=ui.tokens
  [ui.authority]=ui.authority
  [ui.doc]=ui.doc
  [ui.handoff]=ui.handoff
  [ui.render_plan]=ui.render_plan
)
UI_CACHE="$HOME/.cache/blood/pkgs/84fe0229f1c499e7d82c6bcb2eace217255bcaef76dc6e74a8d611dbf3e2dd1f"
APP_CACHE="$HOME/.cache/blood/pkgs/2572ee5969100acf29ee4a24bd989a011c6d9e0cdeb859ddb9fdc97a98418ad4"
[ -d "$UI_CACHE" ] || UI_CACHE="$QA_DIR/cache/84fe0229f1c499e7d82c6bcb2eace217255bcaef76dc6e74a8d611dbf3e2dd1f"
[ -d "$APP_CACHE" ] || APP_CACHE="$QA_DIR/cache/2572ee5969100acf29ee4a24bd989a011c6d9e0cdeb859ddb9fdc97a98418ad4"

mkdir -p "$PATCH_SRC"
for p in "${PKGS[@]}"; do
  mkdir -p "$PATCH_SRC/$p"
  SRC_DIR="$BLOOD_ROOT/vendor/$p"
  [ -d "$QA_DIR/pristine/$p" ] && SRC_DIR="$QA_DIR/pristine/$p"
  cp -a "$SRC_DIR/." "$PATCH_SRC/$p/"
  chmod -R u+rwX "$PATCH_SRC/$p"
done

normalize_patch() {
  python3 - "$1" "$2" "${PKGS[@]}" <<'PY'
import re, sys
src, dst = sys.argv[1], sys.argv[2]
pkgs = sorted(sys.argv[3:], key=len, reverse=True)
raw = open(src, encoding="utf-8", errors="surrogateescape").read().splitlines(keepends=True)

sections = []
cur = []
i = 0
while i < len(raw):
    line = raw[i]
    nxt = raw[i + 1] if i + 1 < len(raw) else ""
    nxt2 = raw[i + 2] if i + 2 < len(raw) else ""
    if line.startswith("diff ") and not line.startswith("diff --git") and nxt.startswith("--- ") and nxt2.startswith("+++ "):
        if cur: sections.append(cur)
        cur = [line, nxt, nxt2]
        i += 3
    elif line.startswith("diff --git "):
        if cur: sections.append(cur)
        cur = [line]
        i += 1
    elif line.startswith("--- ") and nxt.startswith("+++ "):
        if cur: sections.append(cur)
        cur = [line, nxt]
        i += 2
    elif line.startswith("Index: "):
        if cur: sections.append(cur)
        cur = [line]
        i += 1
    else:
        cur.append(line)
        i += 1
if cur: sections.append(cur)

def norm_path(path):
    path = path.strip()
    newpath = path
    for p in pkgs:
        for pat in (f"vendor/{p}/", f"pristine/{p}/", f"pristine/pkg/{p}/", f"pkg/{p}/", f"a/vendor/{p}/", f"b/vendor/{p}/", f"a/pkg/{p}/", f"b/pkg/{p}/", f"a/{p}/", f"b/{p}/", f"{p}/"):
            ix = path.find(pat)
            if ix != -1:
                newpath = p + "/" + path[ix + len(pat):]
                break
        if newpath != path:
            break
    if newpath.startswith(("a/", "b/")):
        newpath = newpath[2:]
    return newpath

out = []
for sec in sections:
    path = ""
    for line in sec:
        if line.startswith("+++ "):
            rest = line[4:]
            path = rest.split("\t")[0].strip()
            break
    if not path:
        for line in sec:
            if line.startswith("--- "):
                rest = line[4:]
                path = rest.split("\t")[0].strip()
                break
    if not path:
        for line in sec:
            if line.startswith("diff "):
                parts = line.split()
                if len(parts) >= 3:
                    path = parts[2]
                break
    if not path or path == "/dev/null":
        continue
    npath = norm_path(path)
    if npath.endswith(("_tests.blood", "tests.blood")):
        continue
    res = []
    for line in sec:
        if line.startswith("diff "):
            if line.startswith("diff --git "):
                parts = line.split()
                if len(parts) >= 4:
                    res.append("diff --git " + norm_path(parts[2]) + " " + norm_path(parts[3]) + "\n")
                else:
                    res.append(line)
            else:
                rest = line[5:]
                token_end = rest.find(" ") if " " in rest else len(rest)
                res.append("diff " + norm_path(rest[:token_end]) + rest[token_end:])
        elif line.startswith("Index: "):
            res.append("Index: " + npath + "\n")
        elif line.startswith("--- ") or line.startswith("+++ "):
            head = line[:4]
            rest = line[4:]
            rest_body = rest.rstrip("\r\n")
            line_end = rest[len(rest_body):]
            token_end = rest_body.find("\t") if "\t" in rest_body else len(rest_body)
            fname = rest_body[:token_end]
            trailing = rest_body[token_end:] + line_end
            if fname.strip() == "/dev/null":
                res.append(head + fname + trailing)
            else:
                res.append(head + norm_path(fname) + trailing)
            if not trailing.endswith("\n"):
                res.append("\n")
        else:
            res.append(line)
    out.extend(res)
open(dst, "w", encoding="utf-8", errors="surrogateescape").writelines(out)
PY
}

PATCH_ID="unpatched"
if [ "$#" -gt 0 ]; then
  PATCH_ID="$(basename "$(echo "$1" | sed 's:/*$::')")"
fi
TMPPATCH="$WORK/.patch.tmp"
PATCH_LIST="$WORK/.patch.list"
python3 - "$PATCH_LIST" "$@" <<'PY'
import os, re, sys
out = sys.argv[1]
dirs = sys.argv[2:]
best = {}
for d in dirs:
    if not os.path.isdir(d):
        print("patch dir not found: " + d, file=sys.stderr)
        sys.exit(1)
    for name in os.listdir(d):
        if not name.endswith(".patch"):
            continue
        key = re.sub(r"^[0-9]+-", "", name)
        path = os.path.join(d, name)
        mt = os.stat(path).st_mtime_ns
        if key not in best or mt >= best[key][0]:
            best[key] = (mt, name, path, d)
with open(out, "w") as f:
    for mt, name, path, d in sorted(best.values(), key=lambda t: t[1]):
        print(name + "|" + path + "|" + d, file=f)
PY
i=0
while IFS='|' read -r base pf pdir; do
  normalize_patch "$pf" "$TMPPATCH"
  if ! patch -p0 --no-backup-if-mismatch -s -d "$PATCH_SRC" < "$TMPPATCH"; then
    resolved=0
    while IFS= read -r rel; do
      src="$(cd "$pdir/.." && pwd)/$rel"
      if [ -f "$src" ]; then
        cp "$src" "$PATCH_SRC/$rel"
        echo "conflict in $rel; synced final file from $src"
        resolved=$((resolved+1))
      fi
    done < <(grep '^+++ ' "$TMPPATCH" | sed 's/^+++ //' | cut -f1 | sed 's/^b\///')
    if [ "$resolved" -eq 0 ]; then
      echo "FAILED applying $pf" >&2
      exit 2
    fi
  fi
  echo "applied $base from $pdir"
  i=$((i+1))
done < "$PATCH_LIST"
PATCH_HASH="none"
if [ "$i" -gt 0 ]; then
  PATCH_HASH="$(while IFS='|' read -r base pf pdir; do cat "$pf"; done < "$PATCH_LIST" | sha256sum | cut -c1-8)"
fi
echo "patches applied: $i hash=$PATCH_HASH"

SCRATCH="$WORK/scratch"
mkdir -p "$SCRATCH/.blood" "$SCRATCH/pkg/ui/app"
cp -a "$BLOOD_ROOT/.blood/pkgs/." "$SCRATCH/.blood/pkgs" 2>/dev/null || true
chmod -R u+rwX "$SCRATCH/.blood"
for p in "${PKGS[@]}"; do
  d="$SCRATCH/pkg/${DEST[$p]}"
  mkdir -p "$d"
  cp -a "$PATCH_SRC/$p/." "$d/"
done
chmod -R u+rwX "$SCRATCH/pkg"
if [ -d "$UI_CACHE/android" ]; then
  (cd "$UI_CACHE/android" && find . -type f ! -name '*.blood' -printf '%P\n') | while IFS= read -r rel; do
    mkdir -p "$SCRATCH/pkg/ui/android/$(dirname "$rel")"
    cp "$UI_CACHE/android/$rel" "$SCRATCH/pkg/ui/android/$rel"
  done
fi
if [ -d "$UI_CACHE/examples" ]; then
  mkdir -p "$SCRATCH/pkg/ui/examples"
  cp "$UI_CACHE/examples/smoke.blood" "$SCRATCH/pkg/ui/examples/smoke.blood"
  cp "$UI_CACHE/examples/package.blood" "$SCRATCH/pkg/ui/examples/package.blood"
fi

: > "$TESTS_FILE"
restore_test() {
  local cache="$1" rel="$2" dest="$3"
  mkdir -p "$SCRATCH/pkg/$(dirname "$dest")"
  cp "$cache/$rel" "$SCRATCH/pkg/$dest"
  echo "pkg/$dest" >> "$TESTS_FILE"
}
while IFS= read -r rel; do
  case "$rel" in
    android/*|desktop/*|examples/*|inbox/*|terminal/*|web/*|app/*) continue;;
    tokens/*) restore_test "$UI_CACHE" "$rel" "ui.tokens/${rel#tokens/}";;
    authority/*) restore_test "$UI_CACHE" "$rel" "ui.authority/${rel#authority/}";;
    doc/*) restore_test "$UI_CACHE" "$rel" "ui.doc/${rel#doc/}";;
    handoff/*) restore_test "$UI_CACHE" "$rel" "ui.handoff/${rel#handoff/}";;
    render_plan/*) restore_test "$UI_CACHE" "$rel" "ui.render_plan/${rel#render_plan/}";;
    *) restore_test "$UI_CACHE" "$rel" "ui/$rel";;
  esac
done < <(cd "$UI_CACHE" && find . -name '*_tests.blood' -printf '%P\n' | sort)
while IFS= read -r rel; do
  restore_test "$APP_CACHE" "$rel" "ui/app/$rel"
done < <(cd "$APP_CACHE" && find . -maxdepth 1 -name '*_tests.blood' -printf '%P\n' | sort)
sort -u -o "$TESTS_FILE" "$TESTS_FILE"
chmod -R u+rwX "$SCRATCH/pkg"

cat > "$SCRATCH/workspace.blood" <<'WS'
Workspace { members: ["pkg/ui", "pkg/ui/app", "pkg/ui.authority", "pkg/ui.doc", "pkg/ui.handoff", "pkg/ui.render_plan", "pkg/ui.tokens"] }
WS
(cd "$SCRATCH" && blood pkg lock --offline >/dev/null 2>&1 || true)
# pkg lock may need to create package.lock; retry once after local lock refresh.
if [ ! -f "$SCRATCH/package.lock" ]; then
  # Blood's Git mirror is a partial clone, so a new mirror can lack the files an offline lock needs.
  (cd "$SCRATCH" && { blood pkg lock --offline || blood pkg lock; })
fi

RUN_DIR="$QA_DIR/runs/${PATCH_ID}-${PATCH_HASH}"
mkdir -p "$RUN_DIR"
echo "run dir: $RUN_DIR"
cp "$TESTS_FILE" "$RUN_DIR/testfiles.txt"

python3 - "$SCRATCH" "$RUN_DIR" "$TIMEOUT_SECS" "$PATCH_ID" "$PATCH_HASH" <<'PY'
import json, os, subprocess, sys, time
root, run_dir, timeout_s, patch_id, patch_hash = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4], sys.argv[5]
testfiles = [l.strip() for l in open(os.path.join(run_dir, "testfiles.txt")) if l.strip()]
jpath = os.path.join(run_dir, "results.jsonl")
previous = {}
force = os.environ.get("QA_FORCE", "") == "1"
if os.path.exists(jpath) and not force:
    for line in open(jpath):
        line = line.strip()
        if not line:
            continue
        try:
            rec = json.loads(line)
            if rec.get("testfiles", len(testfiles)) == len(testfiles):
                previous[rec["file"]] = rec
        except Exception:
            pass
results = []
t0 = time.time()
for tf in testfiles:
    if tf in previous and not force:
        results.append(previous[tf])
        r = previous[tf]
        print(f"RESUME\t{r['status']}\t{r['file']}\t{r['passed']}/{r['picked']} passed\t{r['failed']} failed\t{r['refused']} refused\t{r['seconds']}s", flush=True)
        continue
    started = time.time()
    try:
        p = subprocess.run(["blood", "test", "--format=json", tf], cwd=root,
                           capture_output=True, text=True, timeout=timeout_s)
        out, err, rc = p.stdout, p.stderr, p.returncode
    except subprocess.TimeoutExpired as e:
        out = (e.stdout or b"").decode() if isinstance(e.stdout, bytes) else (e.stdout or "")
        err = (e.stderr or b"").decode() if isinstance(e.stderr, bytes) else (e.stderr or "")
        rc = -9
    dt = round(time.time() - started, 2)
    rec = {"testfiles": len(testfiles), "file": tf, "rc": rc, "seconds": dt, "status": "ERROR", "listed": 0, "picked": 0,
           "executed": 0, "cached": 0, "passed": 0, "failed": 0, "skipped": 0, "refused": 0,
           "failures": [], "refusals": [], "stderr": err[-2000:]}
    data = None
    try:
        data = json.loads(out)
    except Exception:
        ix = out.find("{")
        if ix != -1:
            try: data = json.loads(out[ix:])
            except Exception: pass
    if data:
        for k in ("listed", "picked", "executed", "cached", "passed", "failed", "skipped", "refused"):
            rec[k] = data.get(k, 0)
        if data.get("refused", 0) > 0 or data.get("refusals"):
            rec["status"] = "REFUSED"
            rec["refusals"] = [r.get("why", str(r))[:3000] for r in data.get("refusals", [])]
        elif rc == -9:
            rec["status"] = "TIMEOUT"
        elif data.get("failed", 0) > 0 or not data.get("ok", True):
            rec["status"] = "FAIL"
        elif data.get("passed", 0) > 0:
            rec["status"] = "PASS"
        elif data.get("skipped", 0) > 0:
            rec["status"] = "SKIP"
        else:
            rec["status"] = "NO_TESTS"
        for c in data.get("choices", []):
            if c.get("refusal"):
                rec["failures"].append({"name": c.get("name"), "detail": c.get("refusal")[:3000]})
            obs = c.get("observation", {}) or {}
            stop = obs.get("stop")
            detail = obs.get("detail") or obs.get("stderr") or obs.get("stdout") or ""
            failed = bool(obs.get("failed")) or stop not in (None, "", "Complete") or bool(detail)
            if failed and not c.get("refusal"):
                rec["failures"].append({"name": c.get("name"), "detail": (detail or stop or "")[:3000]})
    else:
        if rc == -9:
            rec["status"] = "TIMEOUT"
        else:
            rec["status"] = "ERROR"
        rec["errors"] = (err or out)[-2000:]
    results.append(rec)
    with open(jpath, "a") as jf:
        jf.write(json.dumps(rec) + "\n")
    print(f"{rec['status']}\t{rec['file']}\t{rec['passed']}/{rec['picked']} passed\t{rec['failed']} failed\t{rec['refused']} refused\t{rec['seconds']}s", flush=True)

for r in results:
    for f in r.get("failures", []):
        print(f"  FAILTEST {r['file']} :: {f.get('name')} :: {str(f.get('detail'))[:700].replace(chr(10), ' ')}", flush=True)
    for x in r.get("refusals", []):
        print(f"  REFUSAL {r['file']} :: {str(x)[:700].replace(chr(10), ' ')}", flush=True)
json.dump({"patch_id": patch_id, "patch_hash": patch_hash, "timestamp": int(t0), "results": results}, open(os.path.join(run_dir, "results.json"), "w"), indent=1)
summary = {}
for r in results:
    summary.setdefault(r["status"], 0)
    summary[r["status"]] += 1
print("SUMMARY", " ".join(f"{k}={v}" for k, v in sorted(summary.items())))
print(f"TOTAL_TESTS passed={sum(r['passed'] for r in results)} failed={sum(r['failed'] for r in results)} refused={sum(r['refused'] for r in results)} seconds={round(time.time()-t0,1)}")
PY