#!/usr/bin/env bash
# PreToolUse hook: block edits under crates/<X>/ when that crate's charter is missing.
# Reads the tool call as JSON on stdin; exit 2 blocks the call.
set -euo pipefail

input="$(cat)"
path="$(printf '%s' "$input" | python3 -c '
import json, sys
try:
    d = json.load(sys.stdin)
except Exception:
    print(""); sys.exit(0)
print(d.get("tool_input", {}).get("file_path", ""))
')"

case "$path" in
  */crates/*)
    crate_dir="${path%%/crates/*}/crates/$(printf '%s' "${path#*/crates/}" | cut -d/ -f1)"
    if [ ! -f "$crate_dir/AGENTS.md" ]; then
      echo "BLOCKED (create-first): $crate_dir/AGENTS.md is missing. Per the Prime Directive, author the crate charter first (docs/workflows/add-a-crate.md) before editing crate source." >&2
      exit 2
    fi
    ;;
esac
exit 0
