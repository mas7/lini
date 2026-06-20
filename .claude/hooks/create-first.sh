#!/usr/bin/env bash
# PreToolUse hook: block Write/Edit/MultiEdit/NotebookEdit to a file under crates/<X>/ when that
# crate's AGENTS.md charter is missing. Authoring the charter itself is always allowed.
# All parsing/canonicalization is done in Python for portability (no bash-version dependency).
# Reads the tool call as JSON on stdin; exit 2 blocks the call, exit 0 allows it.
command -v python3 >/dev/null 2>&1 || exit 0  # fail-open if python3 is unavailable (only exit 2 blocks)
exec python3 -c '
import json, os, sys
root = sys.argv[1] if len(sys.argv) > 1 else os.getcwd()
try:
    d = json.load(sys.stdin)
# Fail-open on unparseable input: Claude Code always sends valid JSON, and a governance hook must not brick the session on a parse hiccup; a non-JSON payload is not a crate edit anyway.
except Exception:
    sys.exit(0)
ti = d.get("tool_input", {}) or {}
paths = []
if isinstance(ti.get("file_path"), str):
    paths.append(ti["file_path"])
if isinstance(ti.get("notebook_path"), str):
    paths.append(ti["notebook_path"])
for e in ti.get("edits", []) or []:
    if isinstance(e, dict) and isinstance(e.get("file_path"), str):
        paths.append(e["file_path"])
# Only paths inside this workspace crates/ are governed; absolute paths to other trees are not ours. normpath collapses ".." BEFORE this check, so a charter-bearing crate name cannot be used as cover to reach a charterless one.
crates = os.path.join(root, "crates") + os.sep
for p in paths:
    ap = p if os.path.isabs(p) else os.path.normpath(os.path.join(root, p))
    if not ap.startswith(crates):
        continue
    crate = ap[len(crates):].split(os.sep, 1)[0]
    charter = os.path.join(root, "crates", crate, "AGENTS.md")
    if ap == charter:
        continue  # authoring/repairing the charter is always allowed
    if not os.path.isfile(charter):
        sys.stderr.write(
            "BLOCKED (create-first): crates/%s/AGENTS.md is missing. Per the Prime Directive, "
            "author the crate charter first (docs/workflows/add-a-crate.md) before editing crate source.\n" % crate
        )
        sys.exit(2)
sys.exit(0)
' "${CLAUDE_PROJECT_DIR:-$(pwd)}"
