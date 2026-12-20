#!/usr/bin/env bash
# -------------------------------------------------------------------
# scripts/devbox/ops/check-local.sh: Validate local environment
# @version 3.2.0
# Exits 1 when a required tool is missing (optional ones only warn).
# -------------------------------------------------------------------
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/../lib/common.sh"

dbx_detect_os
dbx_header "Local Environment Check"

fails=0

# Git (required)
if dbx_has git; then
  dbx_ok "git" "$(git --version)"
else
  dbx_fail "git" "not found"
  fails=$((fails + 1))
fi

# Node
if dbx_has node; then
  dbx_ok "node" "$(node --version)"
else
  dbx_warn "node" "not found"
fi

# npm
if dbx_has npm; then
  dbx_ok "npm" "$(npm --version)"
else
  dbx_warn "npm" "not found"
fi

# Claude Code (required: Nexus sessions run in it)
claude_bin="$(command -v claude 2>/dev/null || true)"
if [[ -z "${claude_bin}" ]]; then
  for c in "${HOME}/.local/bin/claude" "${HOME}/.claude/local/claude"; do
    [[ -x "${c}" ]] && { claude_bin="${c}"; break; }
  done
fi
if [[ -z "${claude_bin}" ]]; then
  dbx_fail "claude" "Claude Code not found: curl -fsSL https://claude.ai/install.sh | bash"
  fails=$((fails + 1))
elif claude_ver="$("${claude_bin}" --version 2>/dev/null | head -1)" && [[ -n "${claude_ver}" ]]; then
  if command -v claude >/dev/null 2>&1; then
    dbx_ok "claude" "${claude_ver}"
  else
    dbx_warn "claude" "${claude_ver}, but ${claude_bin%/claude} is not on PATH"
  fi
else
  dbx_fail "claude" "${claude_bin} does not run (claude --version failed)"
  fails=$((fails + 1))
fi

echo
if [[ "${fails}" -gt 0 ]]; then
  echo "Local check failed: ${fails} required tool(s) missing."
  exit 1
fi
echo "Local check complete."
