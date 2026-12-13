#!/usr/bin/env bash
# Records Orca's pure TS units with rust-anything (QUAL-046).
#
#   parity/record.sh [--check] [ID ...]
#
# Each parity/<ID>/ holds:
#   unit.json    {"units": [{"unit": "src/...ts", "exports": ["fn", ...]}]}
#   inputs.jsonl {"fn": name, "args": [...]} per line: the calls to record
#   cases.jsonl  the recording (written here; read by the <id>_oracle_replay test)
# With no ID, every parity/*/unit.json is recorded. --check records into a scratch
# folder and fails when a committed cases.jsonl differs from the fresh one.
#
# Environment: ORCA_DIR (an Orca checkout at orca_commit; cloned into
# parity/.work/orca when unset), RUST_ANYTHING (default: rust-anything on PATH).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/.." && pwd)"
lock() { sed -n "s/^$1=//p" "$here/orca.lock"; }

check=0
ids=()
for a in "$@"; do
  case "$a" in
    --check) check=1 ;;
    -*) echo "unknown option $a" >&2; exit 2 ;;
    *) ids+=("$a") ;;
  esac
done
if [ ${#ids[@]} -eq 0 ]; then
  for f in "$here"/*/unit.json; do ids+=("$(basename "$(dirname "$f")")"); done
fi

ra="${RUST_ANYTHING:-rust-anything}"
want_ra="$(lock rust_anything)"
have_ra="$("$ra" --version | awk '{print $2}')"
if [ "$have_ra" != "$want_ra" ]; then
  echo "rust-anything $have_ra found, orca.lock wants $want_ra" >&2
  exit 1
fi

work="$here/.work"
mkdir -p "$work"
commit="$(lock orca_commit)"
orca="${ORCA_DIR:-$work/orca}"
if [ ! -d "$orca/.git" ] && [ ! -f "$orca/.git" ]; then
  git clone --quiet --filter=blob:none "$(lock orca_repo)" "$orca"
fi
if [ "$(git -C "$orca" rev-parse HEAD)" != "$commit" ]; then
  git -C "$orca" fetch --quiet origin "$commit" 2>/dev/null || true
  git -C "$orca" -c advice.detachedHead=false checkout --quiet "$commit"
fi
orca="$(cd "$orca" && pwd)"

# The original runs in a fixed zone and locale so recordings match across machines.
export TZ=UTC LANG=C.UTF-8 LC_ALL=C.UTF-8

status=0
for id in "${ids[@]}"; do
  dir="$here/$id"
  [ -f "$dir/unit.json" ] || { echo "$id: no parity/$id/unit.json" >&2; status=1; continue; }
  out="$work/$id.cases.jsonl"
  : > "$out"
  n="$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).units.length)' "$dir/unit.json")"
  for ((i = 0; i < n; i++)); do
    crate="$work/$id/unit$i"
    rm -rf "$crate"
    mkdir -p "$crate"
    unit="$(node -e '
      const u = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8")).units[+process.argv[2]]
      console.log(u.unit)' "$dir/unit.json" "$i")"
    # DB-backed units may declare a stable override for cold-start cost.
    case_timeout="$(node -e '
      const u = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8")).units[+process.argv[2]]
      console.log(u.case_timeout_seconds ?? "")' "$dir/unit.json" "$i")"
    # A unit under parity/<ID>/ is a driver: a small TS module that calls Orca code for
    # scenario-style features. It is copied into the Orca checkout (as .sorcar-parity/<ID>/)
    # so its relative imports (../../src/...) resolve, and removed after recording.
    driver=""
    if [ -f "$dir/$unit" ]; then
      driver="$orca/.sorcar-parity/$id/$unit"
      mkdir -p "$(dirname "$driver")"
      cp "$dir/$unit" "$driver"
      unit=".sorcar-parity/$id/$unit"
    fi
    # The bridge config rust-anything reads; written here instead of by `bridge`, whose
    # whole-repo analysis takes minutes and is not needed to record.
    node -e '
      const fs = require("fs")
      const [unitJson, i, root, cratePath, inputs, units] = process.argv.slice(1)
      const u = JSON.parse(fs.readFileSync(unitJson, "utf8")).units[+i]
      u.unit = process.argv[6]
      const fns = new Set(fs.readFileSync(inputs, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l).fn))
      const exports = u.exports.map((name) => ({
        name, file: u.unit, line: 1, params: [], returns: "unknown",
        is_async: false, is_generator: false, type_params: [], uses_instanceof: false
      }))
      fs.writeFileSync(cratePath + "/rust-anything.json", JSON.stringify({
        schema: "rust-anything/bridge@1", root, unit: u.unit, language: "ts", kind: "napi",
        crate_name: "parity-" + i + "-rs", exports, classes: [], js_only: []
      }, null, 2))
      const own = fs.readFileSync(inputs, "utf8").split("\n").filter(Boolean)
        .filter((l) => u.exports.includes(JSON.parse(l).fn))
      fs.writeFileSync(cratePath + "/inputs.jsonl", own.join("\n") + "\n")
    ' "$dir/unit.json" "$i" "$orca" "$crate" "$dir/inputs.jsonl" "$unit"
    rec=0
    if [ -n "$case_timeout" ]; then
      RUST_ANYTHING_CASE_TIMEOUT="$case_timeout" "$ra" record "$crate" --inputs "$crate/inputs.jsonl" --count 0 >"$crate/record.log" 2>&1 || rec=$?
    else
      "$ra" record "$crate" --inputs "$crate/inputs.jsonl" --count 0 >"$crate/record.log" 2>&1 || rec=$?
    fi
    if [ -n "$driver" ]; then rm -rf "$orca/.sorcar-parity"; fi
    if [ "$rec" != 0 ]; then
      echo "$id: rust-anything record failed for $unit" >&2
      cat "$crate/record.log" >&2
      status=1
      continue
    fi
    node "$here/normalize.mjs" "$crate/cases.jsonl" "parity/$id/inputs.jsonl" "$unit" >>"$out"
  done
  if [ "$check" = 1 ]; then
    if ! diff -u "$dir/cases.jsonl" "$out"; then
      echo "$id: parity/$id/cases.jsonl differs from a fresh recording at Orca $commit" >&2
      status=1
    else
      echo "$id: recording matches"
    fi
  else
    cp "$out" "$dir/cases.jsonl"
    echo "$id: $(wc -l <"$out") cases -> parity/$id/cases.jsonl"
  fi
done
exit $status
