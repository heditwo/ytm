#!/usr/bin/env bash
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
. "$ROOT/tools/env.sh"
export PATH="/home/hedi/Work/worktrees/ytm/blood-work/bin:$PATH"
export BLOOD_DB="$ROOT/.blood/db-repro"
export BLOOD_JOBS=4
OUT="$ROOT/vendor/upstream-qa/repro/out"
mkdir -p "$OUT"
REPRO="$ROOT/vendor/upstream-qa/repro"

run_case() {
  local name="$1"; shift
  echo "===== $name"
  "$@" >"$OUT/$name.log" 2>&1
  local rc=$?
  echo "rc=$rc"
  tail -30 "$OUT/$name.log" | sed 's/^/  /'
}

export BLOOD_CC=/usr/bin/clang
BLOOD_DB="$ROOT/.blood/db-repro-a" run_case a bash -c "cd '$REPRO/a' && BLOOD_CC=/usr/bin/clang blood build pkg -o '$OUT/a.out'"
BLOOD_DB="$ROOT/.blood/db-repro-b" run_case b bash -c "cd '$REPRO/b' && BLOOD_CC=/usr/bin/clang blood build pkg -o '$OUT/b.out'"
BLOOD_DB="$ROOT/.blood/db-repro-b2" run_case b2 bash -c "cd '$REPRO/b2' && BLOOD_CC=/usr/bin/clang blood build pkg -o '$OUT/b2.out'"
BLOOD_DB="$ROOT/.blood/db-repro-c" run_case c bash -c "cd '$REPRO/c' && BLOOD_CC='$REPRO/c/pkg/ccwrap' blood test pkg"
cp "$REPRO/c/pkg/ccwrap" "$REPRO/c/pkg/clang"; chmod +x "$REPRO/c/pkg/clang"
BLOOD_DB="$ROOT/.blood/db-repro-c2" run_case c_clang bash -c "cd '$REPRO/c' && BLOOD_CC='$REPRO/c/pkg/clang' blood test pkg"
BLOOD_DB="$ROOT/.blood/db-repro-d" run_case d bash -c "cd '$REPRO/d' && BLOOD_CC=/usr/bin/clang blood test good"
. "$ROOT/tools/env.sh"
(cd "$REPRO/uiws" && BLOOD_DB="$ROOT/.blood/db-repro-uiws" blood pkg lock --offline >/dev/null 2>&1 || true)
BLOOD_DB="$ROOT/.blood/db-repro-uiws" run_case e bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro/repro_e_tests.blood"
BLOOD_DB="$ROOT/.blood/db-repro-uiws" run_case f bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro/repro_f_tests.blood"
BLOOD_DB="$ROOT/.blood/db-repro-uiws" run_case g bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro/repro_g_tests.blood"
BLOOD_DB="$ROOT/.blood/db-repro-uiws" run_case i bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro/repro_i_tests.blood"
BLOOD_DB="$ROOT/.blood/db-repro-uiws" run_case j bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro/repro_j_tests.blood"
BLOOD_DB="$ROOT/.blood/db-repro-uiws" run_case k bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro_k/repro_k_tests.blood"
BLOOD_DB="$ROOT/.blood/db-repro-uiws" run_case l bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro/repro_l_tests.blood"
run_case m bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro_m/repro_m_tests.blood"
run_case metrics bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro/repro_metrics_tests.blood"
run_case n bash -c "cd '$REPRO/uiws' && blood test --no-color pkg/repro/repro_n_tests.blood"
run_case o bash -c "cd '$REPRO/o' && BLOOD_DB='$ROOT/.blood/db-repro-o' BLOOD_CC=/usr/bin/clang blood test app"
run_case h_build bash -c "cd '$REPRO/uiws' && blood build repro_h.main -o '$OUT/repro_h'"
if [ -x "$OUT/repro_h" ]; then
  echo "===== h_run"
  (cd "$OUT" && ./repro_h --headless-render "$OUT/repro_h.png") >"$OUT/h_run.log" 2>&1
  echo "rc=$?"
  tail -20 "$OUT/h_run.log" | sed 's/^/  /'
fi