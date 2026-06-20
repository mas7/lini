#!/usr/bin/env bash
# PreToolUse hook: block Write/Edit/MultiEdit/NotebookEdit/Bash to a file under crates/<X>/ when
# that crate's AGENTS.md charter is missing. Authoring the charter itself is always allowed.
# All parsing/canonicalization is done in Python for portability (no bash-version dependency).
# Reads the tool call as JSON on stdin; exit 2 blocks the call, exit 0 allows it.
command -v python3 >/dev/null 2>&1 || exit 0  # fail-open if python3 is unavailable (only exit 2 blocks)

# Read stdin before the heredoc consumes it, then pass via environment variable.
stdin_data=$(cat)
export _HOOK_STDIN="$stdin_data"

python3 - "${CLAUDE_PROJECT_DIR:-$(pwd)}" <<'PYEOF'
import json, os, re, sys

root = sys.argv[1] if len(sys.argv) > 1 else os.getcwd()
stdin_data = os.environ.get("_HOOK_STDIN", "")

try:
    d = json.loads(stdin_data)
# Fail-open on unparseable input: Claude Code always sends valid JSON, and a governance hook must
# not brick the session on a parse hiccup; a non-JSON payload is not a crate edit anyway.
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
# Bash tool: scan the command for path tokens that contain crates/<name>/...
# Capture the FULL token (including any absolute-path prefix) so that
# `echo x > /abs/path/crates/ghost/f` is caught alongside `crates/ghost/f`.
# A token is a maximal run of non-shell-separator chars; we keep only those
# that contain `crates/` (case-insensitive) somewhere inside them.
cmd = ti.get("command")
if isinstance(cmd, str):
    for m in re.finditer(r"[^\s\"'<>|;&)]*[Cc]rates/[^\s\"'<>|;&)]+", cmd):
        paths.append(m.group(0))


def realcase(p):
    # realpath resolves symlinks and "..", and on a case-insensitive FS returns the on-disk case.
    return os.path.realpath(p)


crates = realcase(os.path.join(root, "crates")) + os.sep
for p in paths:
    ap = realcase(p if os.path.isabs(p) else os.path.join(root, p))
    # Case-insensitive compare guards the macOS case-variant evasion (Crates/ == crates/).
    if not (ap + os.sep).lower().startswith(crates.lower()):
        continue
    crate = ap[len(crates):].split(os.sep, 1)[0]
    charter = os.path.join(root, "crates", crate, "AGENTS.md")
    if realcase(ap) == realcase(charter):
        continue  # authoring/repairing the charter is always allowed
    if not os.path.isfile(charter):
        sys.stderr.write(
            "BLOCKED (create-first): crates/%s/AGENTS.md is missing. Per the Prime Directive, "
            "author the crate charter first (docs/workflows/add-a-crate.md) before editing crate source.\n" % crate
        )
        sys.exit(2)
sys.exit(0)
PYEOF
