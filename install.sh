#!/usr/bin/env bash
# Nexus Link installer
#
# Usage:
#   curl -fsSL https://nexus.gatewarden.eu/install-link.sh | bash
#
# Options (via env vars):
#   NEXUS_LINK_VERSION   Pin a specific version tag, e.g. "v0.1.0" (default: latest)
#   NEXUS_LINK_BIN_DIR   Custom install directory (default: ~/.local/bin or ~/.cargo/bin)
#   GITHUB_TOKEN         GitHub PAT (optional -- only needed for higher rate limits)
#   NEXUS_LINK_ALLOW_UNVERIFIED=1
#                        Install a release without a .sha256 checksum (releases
#                        before v0.21.11). Default: refuse.
#
# Pin a version by setting the variable for bash, not for curl:
#   curl -fsSL https://nexus.gatewarden.eu/install-link.sh | NEXUS_LINK_VERSION=v0.21.11 bash
#
# The installer downloads a pre-built binary from GitHub Releases and verifies
# its SHA-256 checksum. If no binary exists for the current platform it falls
# back to `cargo install --locked`.

set -euo pipefail

REPO="gwnexus/nexus-link"
BINARY_NAME="nexus-link"

# -- colours (disabled when piped) --
if [ -t 1 ]; then
  BOLD="\033[1m"  GREEN="\033[32m"  YELLOW="\033[33m"
  RED="\033[31m"   CYAN="\033[36m"   RESET="\033[0m"
else
  BOLD="" GREEN="" YELLOW="" RED="" CYAN="" RESET=""
fi

info()  { printf "${BOLD}${CYAN}info${RESET}  %s\n" "$1"; }
ok()    { printf "${BOLD}${GREEN}  ok${RESET}  %s\n" "$1"; }
warn()  { printf "${BOLD}${YELLOW}warn${RESET}  %s\n" "$1"; }
err()   { printf "${BOLD}${RED} err${RESET}  %s\n" "$1" >&2; }
die()   { err "$1"; exit 1; }

# -- detect platform --
detect_platform() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"

  case "$os" in
    Linux*)  OS="linux"  ;;
    Darwin*) OS="darwin" ;;
    *)       die "Unsupported OS: $os (nexus-link targets Linux nodes)" ;;
  esac

  case "$arch" in
    x86_64|amd64)  ARCH="x86_64"  ;;
    aarch64|arm64) ARCH="aarch64" ;;
    *)             die "Unsupported architecture: $arch" ;;
  esac

  case "${OS}-${ARCH}" in
    linux-aarch64) TARGET="aarch64-unknown-linux-gnu"
                   ASSET_SLUG="aarch64-linux" ;;
    linux-x86_64)  TARGET="x86_64-unknown-linux-gnu"
                   ASSET_SLUG="x86_64-linux" ;;
    darwin-*)      TARGET="${ARCH}-apple-darwin"
                   ASSET_SLUG="${ARCH}-darwin"
                   warn "nexus-link is designed for Linux nodes. macOS install is for development only." ;;
    *)             die "No target triple for ${OS}-${ARCH}" ;;
  esac

  info "Platform: ${OS}/${ARCH} -> ${ASSET_SLUG}"
}

# -- resolve install dir --
resolve_bin_dir() {
  if [ -n "${NEXUS_LINK_BIN_DIR:-}" ]; then
    BIN_DIR="$NEXUS_LINK_BIN_DIR"
  elif [ -d "$HOME/.local/bin" ]; then
    BIN_DIR="$HOME/.local/bin"
  elif [ -d "$HOME/.cargo/bin" ]; then
    BIN_DIR="$HOME/.cargo/bin"
  else
    BIN_DIR="$HOME/.local/bin"
  fi
  mkdir -p "$BIN_DIR"
}

# -- authenticated curl helper --
# The token goes to curl on stdin (--config -), not on its command line,
# where other local users could read it in the process list.
auth_curl() {
  if [ -n "${GITHUB_TOKEN:-}" ]; then
    printf 'header = "Authorization: token %s"\n' "$GITHUB_TOKEN" | curl --config - "$@"
  else
    curl "$@"
  fi
}

# -- check GitHub auth --
check_github_auth() {
  if [ -n "${GITHUB_TOKEN:-}" ]; then
    info "GitHub auth: authenticated"
  else
    info "GitHub auth: anonymous (public repo)"
  fi
}

# -- try binary download --
try_binary_download() {
  local version="${NEXUS_LINK_VERSION:-latest}"
  local api_base="https://api.github.com/repos/${REPO}"
  local api_url

  if [ "$version" = "latest" ]; then
    api_url="${api_base}/releases/latest"
  else
    api_url="${api_base}/releases/tags/${version}"
  fi

  info "Checking for pre-built binary (${version})..."

  local tmp_dir
  tmp_dir="$(mktemp -d)"
  trap "rm -rf '$tmp_dir'" EXIT

  local http_code
  http_code="$(auth_curl -sL -w "%{http_code}" -o "${tmp_dir}/release.json" \
    -H "Accept: application/vnd.github+json" \
    "$api_url" 2>/dev/null || echo "000")"

  if [ "$http_code" != "200" ]; then
    warn "No release found (HTTP ${http_code}) -- falling back to source build"
    return 1
  fi

  local release_json
  release_json="$(cat "${tmp_dir}/release.json")"

  # Expected asset: nexus-link-<slug>.tar.gz (e.g. nexus-link-aarch64-linux.tar.gz)
  local asset_name="nexus-link-${ASSET_SLUG}.tar.gz"
  local asset_id
  asset_id="$(echo "$release_json" \
    | python3 -c "
import sys, json
data = json.load(sys.stdin)
for a in data.get('assets', []):
    if a['name'] == '${asset_name}':
        print(a['id'])
        break
" 2>/dev/null || echo "")"

  if [ -z "$asset_id" ]; then
    warn "No asset '${asset_name}' in release -- falling back to source build"
    return 1
  fi
  case "$asset_id" in
    *[!0-9]*) die "Unexpected asset id in the release data: ${asset_id}" ;;
  esac

  info "Downloading ${asset_name}..."

  auth_curl -fsSL \
    -H "Accept: application/octet-stream" \
    -o "${tmp_dir}/${asset_name}" \
    "${api_base}/releases/assets/${asset_id}"

  # Verify checksum if available
  local sha_id
  sha_id="$(echo "$release_json" \
    | python3 -c "
import sys, json
data = json.load(sys.stdin)
for a in data.get('assets', []):
    if a['name'] == '${asset_name}.sha256':
        print(a['id'])
        break
" 2>/dev/null || echo "")"

  if [ -n "$sha_id" ]; then
    case "$sha_id" in
      *[!0-9]*) die "Unexpected asset id in the release data: ${sha_id}" ;;
    esac
    auth_curl -fsSL \
      -H "Accept: application/octet-stream" \
      -o "${tmp_dir}/${asset_name}.sha256" \
      "${api_base}/releases/assets/${sha_id}"

    info "Verifying SHA256 checksum..."
    if command -v sha256sum &>/dev/null; then
      (cd "$tmp_dir" && sha256sum -c "${asset_name}.sha256") \
        || die "Checksum mismatch for ${asset_name}; not installing"
    elif command -v shasum &>/dev/null; then
      (cd "$tmp_dir" && shasum -a 256 -c "${asset_name}.sha256") \
        || die "Checksum mismatch for ${asset_name}; not installing"
    else
      die "Neither sha256sum nor shasum found; cannot verify ${asset_name}"
    fi
  elif [ "${NEXUS_LINK_ALLOW_UNVERIFIED:-}" = "1" ]; then
    warn "Release has no checksum for ${asset_name}; installing unverified (NEXUS_LINK_ALLOW_UNVERIFIED=1)"
  else
    die "Release has no checksum '${asset_name}.sha256' (releases before v0.21.11).
  Install v0.21.11 or newer, or set NEXUS_LINK_ALLOW_UNVERIFIED=1 to accept an unverified binary."
  fi

  tar -xzf "${tmp_dir}/${asset_name}" -C "$tmp_dir"

  # Install all binaries from the archive
  for bin in nexus-link nexus-link-agent nexus-link-service; do
    local found=""
    for candidate in "${tmp_dir}/${bin}" "${tmp_dir}/nexus-link-${ASSET_SLUG}/${bin}" "${tmp_dir}/dist/${bin}"; do
      if [ -f "$candidate" ]; then
        found="$candidate"
        break
      fi
    done
    if [ -n "$found" ]; then
      mv "$found" "${BIN_DIR}/${bin}"
      chmod +x "${BIN_DIR}/${bin}"
      ok "Installed ${bin} -> ${BIN_DIR}/${bin}"
    fi
  done

  local release_tag
  release_tag="$(echo "$release_json" | python3 -c "import sys,json; print(json.load(sys.stdin).get('tag_name','?'))" 2>/dev/null || echo "?")"

  ok "Nexus Link ${release_tag} installed successfully"
  return 0
}

# -- build from source (fallback) --
build_from_source() {
  if ! command -v cargo &>/dev/null; then
    die "No pre-built binary for ${TARGET} and Rust toolchain not found.
  Install Rust first: https://rustup.rs
  Then re-run this installer."
  fi

  local rust_ver major minor
  rust_ver="$(rustc --version | awk '{print $2}')"
  major="$(echo "$rust_ver" | cut -d. -f1)"
  minor="$(echo "$rust_ver" | cut -d. -f2)"
  if [ "$major" -lt 1 ] || { [ "$major" -eq 1 ] && [ "$minor" -lt 95 ]; }; then
    die "Rust >= 1.95 required (found ${rust_ver}). Run: rustup update stable"
  fi

  info "Building from source with cargo (Rust ${rust_ver})..."

  local repo_url="https://github.com/${REPO}.git"
  local version="${NEXUS_LINK_VERSION:-}"
  local version_args=()
  if [ -n "$version" ] && [ "$version" != "latest" ]; then
    version_args=(--tag "$version")
  fi

  # --locked: build exactly the reviewed Cargo.lock, no newer dependencies.
  RUSTFLAGS="" cargo install \
    --locked \
    --git "$repo_url" \
    "${version_args[@]}" \
    nexus-link-cli nexus-link-agent nexus-link-service 2>&1

  ok "Built and installed from source"
}

# -- create symlinks in /usr/local/bin if not already there --
create_symlinks() {
  # Skip if already installed in a system path
  if [ "$BIN_DIR" = "/usr/local/bin" ] || [ "$BIN_DIR" = "/usr/bin" ]; then
    return 0
  fi

  # Only attempt if we can write to /usr/local/bin (root or sudo)
  local target_dir="/usr/local/bin"

  for bin in nexus-link nexus-link-agent nexus-link-service; do
    local src="${BIN_DIR}/${bin}"
    local dst="${target_dir}/${bin}"

    if [ ! -f "$src" ]; then
      continue
    fi

    if [ -f "$dst" ] || [ -L "$dst" ]; then
      continue  # already exists
    fi

    # Try direct symlink
    if ln -sf "$src" "$dst" 2>/dev/null; then
      ok "Symlinked ${bin} -> ${dst}"
    elif command -v sudo &>/dev/null; then
      if sudo ln -sf "$src" "$dst" 2>/dev/null; then
        ok "Symlinked ${bin} -> ${dst} (sudo)"
      fi
    fi
  done
}

# -- verify --
verify_install() {
  if command -v "$BINARY_NAME" &>/dev/null; then
    local ver
    ver="$("$BINARY_NAME" --version 2>/dev/null || echo "unknown")"
    ok "${ver}"
  elif [ -x "${BIN_DIR}/${BINARY_NAME}" ]; then
    local ver
    ver="$("${BIN_DIR}/${BINARY_NAME}" --version 2>/dev/null || echo "unknown")"
    ok "${ver}"
    warn "${BIN_DIR} is not in your PATH. Add it:"
    echo ""
    echo "  export PATH=\"${BIN_DIR}:\$PATH\""
    echo ""
  else
    die "Installation failed -- '${BINARY_NAME}' binary not found"
  fi
}

# -- main --
main() {
  echo ""
  printf "${BOLD}Nexus Link Installer${RESET}\n"
  echo "============================="
  echo ""

  detect_platform
  resolve_bin_dir
  check_github_auth

  if ! try_binary_download; then
    build_from_source
  fi

  create_symlinks
  verify_install

  echo ""
  ok "Done! Run '${BINARY_NAME} --help' to get started."
  echo ""
  echo "  Quick start:"
  echo "    ${BINARY_NAME} register --token <nxs_node_*>   # register this node"
  echo "    ${BINARY_NAME} agent start                      # start telemetry push"
  echo "    ${BINARY_NAME} status                           # check node status"
  echo ""
}

main "$@"
