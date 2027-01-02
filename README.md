# Nexus Link

[![Release](https://github.com/gwnexus/nexus-link/actions/workflows/release.yml/badge.svg)](https://github.com/gwnexus/nexus-link/releases)
[![CI](https://github.com/gwnexus/nexus-link/actions/workflows/ci.yml/badge.svg)](https://github.com/gwnexus/nexus-link/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-orange.svg)](https://www.rust-lang.org)

Hardware agent for the [Gatewarden Nexus](https://nexus.gatewarden.eu) platform.
Connects on-premise AI hardware nodes (NVIDIA DGX Spark, A100, H100) to the
Nexus backend: live telemetry push and remote compose management — without
requiring inbound network access into your infrastructure.

## Versioning and Nexus Hub compatibility

Since v0.21.0 the nexus-link version follows the Nexus Hub release line it is
built against (ADR-0006):

- `MAJOR.MINOR` equals the hub release line: nexus-link `0.21.x` targets Nexus Hub `0.21.x`.
- `PATCH` is independent: nexus-link `0.21.3` does not imply hub `0.21.3`.
- nexus-link `X.Y.z` requires Nexus Hub `>= X.Y.0` for its full feature set. New
  payload fields are additive, so older hubs ignore what they do not know.

| nexus-link | Nexus Hub | Notes |
|---|---|---|
| 0.21.x | >= 0.21.0 | Heartbeat with served-model inventory (`models`) |
| 0.21.2+ | >= 0.21.0 | Signed queue commands verified when the hub sends them; enforcement (`require_signatures = true`) needs a hub that signs queued commands |
| 0.21.6+ | >= 0.21.0 | Per-profile signing keys and two-key rotation (ADR-0008); heartbeat `signing_key_fingerprints` |
| 0.21.7+ | >= 0.21.0 | `register` enables `require_signatures` for a fresh profile; the hub must sign queued commands (0.21.0+) |
| 0.7.0 to 0.11.0 | any (pre-alignment) | Independent numbering before ADR-0006 |

## Install

### One-liner (recommended)

```bash
curl -fsSL https://nexus.gatewarden.eu/install-link.sh | bash
```

The installer detects your platform (Linux aarch64 / x86\_64), downloads the
pre-built binary from GitHub Releases, and verifies its SHA-256 checksum.
It refuses a release without a checksum (releases before v0.21.11) unless
`NEXUS_LINK_ALLOW_UNVERIFIED=1` is set. Falls back to `cargo install --locked
--git` if no binary exists for your platform.

Installer environment variables:

| Variable | Meaning |
|---|---|
| `NEXUS_LINK_VERSION` | Release tag to install, e.g. `v0.21.11` (default: latest) |
| `NEXUS_LINK_BIN_DIR` | Install directory (default: `~/.local/bin` or `~/.cargo/bin`) |
| `GITHUB_TOKEN` | Optional GitHub token, only for higher API rate limits |
| `NEXUS_LINK_ALLOW_UNVERIFIED` | `1`: install a release without a `.sha256` checksum |

### From source

```bash
cargo install --locked --git https://github.com/gwnexus/nexus-link.git \
  nexus-link-cli nexus-link-agent nexus-link-service
```

Requires Rust >= 1.95 (2024 edition). Inside the repository, rustup uses the
exact version pinned in `rust-toolchain.toml`.

### Pin a specific version

Set the variable for `bash`, not for `curl`:

```bash
curl -fsSL https://nexus.gatewarden.eu/install-link.sh | NEXUS_LINK_VERSION=v0.21.11 bash
```

---

## Quick Start

```bash
# 1. Preflight check (optional — register runs this automatically)
nexus-link preflight

# 2. Register the node with both tokens from the Nexus dashboard
#    (root: it creates the service user and /etc/nexus-link)
sudo nexus-link register \
  --token     <nxs_node_*> \
  --cmd-token <nxs_cmd_*>

# 3. Start the telemetry agent and the command service (both systemd units)
sudo nexus-link agent start

# 4. Check status
nexus-link status
```

Both tokens are generated and displayed **once** in the Nexus dashboard
registration wizard. Copy them before closing the dialog.

---

## Two-Token Security Model

nexus-link uses two independent credentials with different trust levels:

```
┌─────────────────────────────────────────────────────────────────┐
│                      Two-Token Architecture                     │
├───────────────────┬─────────────────────────────────────────────┤
│  Token            │  nxs_node_*  (Node Token)                   │
│  Used by          │  nexus-link-agent (telemetry daemon)        │
│  Operations       │  POST /telemetry, heartbeat                 │
│  Trust level      │  Read-only — cannot modify anything         │
│  Rotation         │  24-hour grace period                       │
├───────────────────┼─────────────────────────────────────────────┤
│  Token            │  nxs_cmd_*  (Command Token)                 │
│  Used by          │  nexus-link-service (compose management)    │
│  Operations       │  File read/write, docker compose up, logs   │
│  Trust level      │  Write-capable                              │
│  Rotation         │  Immediate — no grace period                │
│  Backend storage  │  AES-256-GCM encrypted — never in browser   │
└───────────────────┴─────────────────────────────────────────────┘
```

This separation ensures a compromised telemetry process cannot trigger service
restarts or modify compose configuration. Both tokens are generated together
during node registration and stored in the profile's config (see
[Configuration](#configuration)).

### PG Listener Credential (v0.9.0+)

A third, optional credential enables the real-time command wake-up channel:

```
┌───────────────────┬─────────────────────────────────────────────┐
│  Credential       │  database_url (PG connection string)        │
│  Used by          │  nexus-link-service (LISTEN/NOTIFY)         │
│  Operations       │  LISTEN only — zero table access            │
│  Trust level      │  Minimal — cannot read or write any data    │
│  Provisioned      │  Returned by POST /api/nodes/register       │
│  Config location  │  [api].database_url                         │
└───────────────────┴─────────────────────────────────────────────┘
```

The `nexus_link_listener` database user has `LOGIN` privileges only. It cannot
SELECT, INSERT, UPDATE, or DELETE any table. Even if the connection string
leaks, an attacker gains no data access.

---

## Compose Management API

The `nexus-link-service` (port 8443) exposes a compose management API used by
the Nexus dashboard **Compose tab**:

| Endpoint                    | Method | Description                                              |
|-----------------------------|--------|----------------------------------------------------------|
| `/api/health`               | GET    | Health check — no auth required                          |
| `/api/compose/file`         | GET    | Read `docker-compose.yaml` + companion config files      |
| `/api/compose/file`         | PUT    | Write compose file (YAML validation, atomic write)       |
| `/api/compose/activate`     | POST   | Run `docker compose up -d` (120s timeout)                |
| `/api/compose/logs`         | GET    | Live log stream (SSE, `docker logs --follow` per container) |
| `/api/commands`             | POST   | Legacy command endpoint (node token auth); its handlers are stubs that do nothing |

`/api/compose/logs` takes the query parameters `service` (optional, one compose
service) and `tail` (lines per container before following, default 200, at most
10000). At most 8 streams are open at a time; lines longer than 64 KiB are cut
and end with ` [truncated]`. Errors arrive as events starting with `error: `.

All `/api/compose/*` endpoints require `Authorization: Bearer <nxs_cmd_*>`.
The node token (`nxs_node_*`) is **not accepted** on compose routes.

### From the Nexus dashboard

The AI Hardware node detail page has a **Compose** tab where you can:

- **View and edit** `docker-compose.yaml` and companion files (`.env`, `.conf`, `.toml`)
- **Save & Commit** — atomically writes the file with YAML validation; commits to git if the compose directory is a repository
- **Activate Config** — runs `docker compose up -d` with stdout/stderr displayed in the UI
- **Stream Logs** — live container logs as Server-Sent Events; `.env` is not read

The dashboard proxy routes all compose API calls server-side — the command
token never reaches the browser.

---

## Ed25519 Request Signing (v2)

Write operations (`PUT /api/compose/file`, `POST /api/compose/activate`) support
Ed25519 request signing. The Nexus backend signs each write request with its
private key; nexus-link-service verifies the signature before processing.

**Canonical message format:**

```
METHOD\n
PATH\n
ISO8601_UTC_TIMESTAMP\n
NONCE_HEX8\n
SHA256_HEX(body_bytes)
```

**Headers sent by the backend:**

```
X-Nexus-Signature: <hex-encoded 64-byte Ed25519 signature>
X-Nexus-Timestamp: 2026-06-25T10:00:00Z
X-Nexus-Nonce:     a3f5c21b9e4d7f08
```

`PATH` is the request path without the `/api` prefix, e.g. `/compose/file`.

**Protection:**
- ±5-minute timestamp window prevents replay attacks
- Each nonce is accepted once; it is remembered for 11 minutes (until its
  timestamp can no longer be valid) and shared with the command queue
- SHA-256 body hash in the canonical message detects payload tampering
- The signing private key never leaves the Nexus backend

**Device setup:** The matching Ed25519 public key (32 bytes, base64url) is
delivered in the `RegisterResponse` at registration time and stored as
`compose.signing_public_key` in the profile's config. See
[Signing keys per profile](#signing-keys-per-profile-v0216) for precedence and
key rotation.

Signature enforcement (`compose.require_signatures`):

- **Fresh profile (v0.21.7+):** `register` writes `require_signatures = true`.
  If the hub sends no signing key and none is configured, `register` prints a
  warning: the node would report `key_missing` and reject every command.
- **Existing profile:** upgrades and re-registration keep the configured
  value. A config without the key (or without a `[compose]` section) means
  `false`.
- Switch it by hand with:

```bash
nexus-link config set compose.require_signatures true    # or false
```

Read-only routes (GET) never require a signature.

### Signed command queue (v0.21.2+)

Commands fetched from the queue (`GET /api/nodes/{id}/compose/commands/pending`)
are verified before execution. A signed item carries the arguments as the
exact JSON string the hub signed:

```json
{
  "id": "cmd-123",
  "type": "put_file",
  "payload": "{\"content\":\"services: ...\"}",
  "signature": "<hex, 64-byte Ed25519 signature>",
  "timestamp": "2026-11-17T04:30:00Z",
  "nonce": "<unique per signature>"
}
```

**Signed message** (UTF-8, lines joined with `\n`, no trailing newline):

```
nexus-cmd-v1
<node_id>
<command id>
<type>
<timestamp>
<nonce>
<sha256 hex of the payload string>
```

- Node id and command id are part of the signature, so a signed command
  cannot be replayed to another node or under another id. ±5-minute window and
  a nonce cache (shared with the HTTP path) prevent replays on the same node.
- With `compose.require_signatures = true`, **every** queued command type needs
  a valid signature. Unsigned or invalid commands are not executed and are
  reported back as `failed` with an error starting with `signature:`.
- A command that carries a signature is always verified, also with
  enforcement off; an invalid signature is rejected.
- `payload` takes precedence over the legacy `args` object.
- Supported types: `get_file`, `put_file`, `activate`, `get_logs_snapshot`,
  `validate_yaml`. Any other type is signature-checked like the rest and then
  reported as `failed` with `unsupported command type: <type>`; it is never
  executed. Items are handled one by one, so one unknown or malformed item
  does not hold up the others.

The heartbeat reports the enforcement state as `command_signatures`:
`enforced`, `off`, or `key_missing` (enforcement on but no verifying key; the
node rejects every command).

> Do not enable `require_signatures` on a node before its hub signs queued
> commands, or the command queue stops working.

#### Signing keys per profile (v0.21.6+)

Each profile verifies commands (HTTP writes and the queue) against its own
keys, so profiles on one host that talk to different hubs (e.g. production
and staging) can use different keypairs (ADR-0008). The first source that is
set decides:

1. `compose.signing_public_keys`: 1 or 2 keys, for a hub key rotation.
2. `compose.signing_public_key`: a single key.
3. `signing_key.pub` (legacy fallback, searched as described in
   [Profile file layout](#profile-file-layout); shared by all profiles).

A source that is set but invalid (bad key, empty list, more than 2 keys) does
not fall through to the next one: with enforcement on, every command is
rejected and the heartbeat reports `key_missing`. Keys are loaded when the
service starts; restart it after a change.

`register` and `config set` write the key only into the profile's config and
never create or change `signing_key.pub`. `register` keeps a configured key
that differs from the hub's key (and prints a warning) unless
`--replace-signing-key` is given.

**Rotation without a failure window:**

```bash
sudo nexus-link config set compose.signing_public_keys "<new>,<old>"  # accept both
sudo systemctl restart nexus-link-service                             # per profile
# ... the hub switches to the new key ...
sudo nexus-link config set compose.signing_public_key "<new>"         # clears the list
sudo systemctl restart nexus-link-service
```

The heartbeat reports `signing_key_fingerprints`: one entry per loaded key,
SHA-256 of the raw 32 bytes, first 16 hex characters. The hub can compare
them with its own key before it switches.

#### Read-only compose (`compose.writable = false`)

For a profile that must not change the compose stack, typically a staging
profile sharing the production stack on the same host:

- `put_file` and `activate` are rejected, on the queue as `failed` with
  `compose: read-only (compose.writable = false on this node)` (after the
  signature check, so a forged command still reports `signature:`), on the
  HTTP path with `403`. Reads (`get_file`, `get_logs_snapshot`,
  `validate_yaml`, logs) keep working.
- The service unit gets no `ReadWritePaths` for the compose dir (re-run
  `nexus-link agent start` or `nexus-link preflight --setup` after changing the flag).
- The heartbeat reports `compose_writable: false`. Hubs should allow compose
  writes and promotion only when `command_signatures` is `enforced` **and**
  `compose_writable` is not `false`.

---

## Multi-Profile Support (v0.11.0+)

A single device can register against multiple Nexus App backends (e.g.
production + staging) using named profiles. Each profile runs as an independent
systemd instance with its own config, tokens, and node identity.

```bash
# Register against staging
nexus-link --profile staging register --service-port 8444 \
  --api-url https://staging.nexus.gatewarden.eu \
  --token <nxs_node_*> --cmd-token <nxs_cmd_*>

# Start staging services
nexus-link --profile staging agent start

# Production (default profile, no --profile needed)
nexus-link agent start
```

### Profile file layout

```
/etc/nexus-link/              0750 root:nexus-link
  config.toml                 0640 root:nexus-link  default profile (production)
  config.staging.toml         0640 root:nexus-link  staging profile
  signing_key.pub             0640 root:nexus-link  legacy verifying key (fallback, shared)

/var/lib/nexus-link/          0700 nexus-link       default profile state
/var/lib/nexus-link/staging/  0700 nexus-link       staging profile state
```

The services run as `nexus-link` and can read their config but not change
it; only root (`sudo nexus-link config set ...`, `register`, `setup`) writes
`/etc/nexus-link`. Every write applies these modes, and `nexus-link preflight --setup`
converges an existing install to them. A user-mode config in
`~/.nexus-link/` is `0600` in a `0700` dir.

The verifying keys come from the profile's config
(`compose.signing_public_keys`, then `compose.signing_public_key`). Only a
profile without a key in its config falls back to `signing_key.pub`, looked
up next to the config, then in the profile's state dir, `/var/lib/nexus-link/`
and `~/.nexus-link/`. These locations are shared by all profiles, so give
each profile its own key in its config when the profiles talk to different
hubs.

### Systemd services

| Profile   | Agent service                        | Command service                        |
|-----------|--------------------------------------|----------------------------------------|
| default   | `nexus-link-agent.service`           | `nexus-link-service.service`           |
| staging   | `nexus-link-agent@staging.service`   | `nexus-link-service@staging.service`   |

`nexus-link preflight --setup` (default profile) and `nexus-link [--profile P] agent
start` generate the units from one template: `User=nexus-link`,
`StateDirectory=nexus-link[/<profile>]` as working directory,
`ProtectSystem=strict` with `/etc/nexus-link` read-only, and write access to
`compose.dir` for the command service only. `agent start` does not overwrite
existing unit files; delete them first to regenerate. `preflight --setup` and
`register` overwrite the units of the default profile, but only when they run
for the default profile.

**Important:** Each profile MUST use a distinct `compose.dir` and `service.port`
to prevent command conflicts and port collisions between profiles.

---

## Configuration

After registration, the node config is stored at `/etc/nexus-link/config.toml`
(system mode, FHS-compliant) or `~/.nexus-link/config.toml` (user mode fallback).

Config resolution order:
1. `NEXUS_LINK_CONFIG` env var or `--config <path>` flag (explicit override, no fallback)
2. `/etc/nexus-link/config.toml` (FHS standard, preferred for system services)
3. `/var/lib/nexus-link/config.toml` (legacy, auto-migrated by `preflight --setup`)
4. `~/.nexus-link/config.toml` (user-mode fallback)

```toml
[node]
node_id = "eb287dc7-f51f-47b8-a665-0241b1cc2010"
name    = "spark-ccd9"
token   = "nxs_node_..."        # telemetry credential

[api]
base_url         = "https://nexus.gatewarden.eu"   # https:// required (http:// only for localhost)
database_url     = "postgresql://nexus_link_listener.<ref>:<password>@<pooler-host>:5432/postgres?sslmode=require"

[agent]
push_sec      = 6                        # telemetry push interval
poll_sec      = 2                        # command queue poll interval
heartbeat_sec = 60                       # online heartbeat interval (max 120)
models_url    = "http://127.0.0.1:4000"  # optional: local LiteLLM/vLLM runtime
# models_api_key: optional local key, only if /v1/models needs auth (config set agent.models_api_key)

[service]
listen_addr = "127.0.0.1"   # default; plain HTTP, see SECURITY.md before binding wider
port        = 8443

[compose]
dir                = "/opt/dgx-llm"   # compose root (docker-compose.yaml location)
extra_extensions   = [".env", ".conf", ".toml"]
cmd_token          = "nxs_cmd_..."    # compose management credential (legacy location)
signing_public_key = "<base64url>"    # Ed25519 verifying key (written at registration)
# signing_public_keys = ["<new>", "<old>"]  # rotation: both accepted, wins over the above
require_signatures = true             # enforce signed writes (fresh register: true)
writable           = true             # false: compose read-only (no put_file/activate)
```

`register` also writes both tokens to `[api.tokens]`
(`telemetry = { token = "nxs_node_...", scope = "read" }`,
`command = { token = "nxs_cmd_...", scope = "read_write" }`). These entries take
precedence over `node.token` and `compose.cmd_token`; `config set` and the
`refresh` commands keep both locations in sync. If only `compose.cmd_token`
differs from `[api.tokens].command` (a rotation by an older release), the
`compose.cmd_token` value wins on load. `node.tags` holds the tags given to
`register --tags`.

### Config management

```bash
nexus-link config show                                    # display full config (tokens shortened)
nexus-link config set compose.dir /opt/my-stack          # change compose root
nexus-link config set compose.require_signatures true     # enable Ed25519
nexus-link config set compose.signing_public_key <key>    # this profile's key
nexus-link config set compose.signing_public_keys "<a>,<b>"  # key rotation
nexus-link config set compose.writable false              # compose read-only
nexus-link config get node.node_id                        # read a single value
nexus-link config path                                    # show config file path
```

### Credentials and environment files

nexus-link reads its runtime credentials from the node config, not from env
files. The repository has no app-layer `.env.<env>` file.

| Credential / key | Layer | Where it lives |
|---|---|---|
| `node.token` (`nxs_node_*`), `compose.cmd_token` (`nxs_cmd_*`), `api.database_url` (listener DSN), `agent.models_api_key` | runtime (on the node) | `config.toml` of the profile, written by `register` / `config set`; never in the repository |
| `NEXUS_LINK_CONFIG`, `NEXUS_LINK_PROFILE`, `NEXUS_LINK_UNIT_DIR`, `STATE_DIRECTORY`, `RUST_LOG` | runtime (non-secret) | process environment / systemd unit (`--profile` sets `NEXUS_LINK_PROFILE`) |
| `NEXUS_LINK_TEST_PG_URL`, `NEXUS_LINK_TEST_COMPOSE_DIR` | test | shell environment for `cargo test -- --ignored`; CI sets a throwaway local URL in `.github/workflows/integration.yml` |
| `NEXUS_PROJECT_TOKEN`, Nexus/MCP tokens | nexus | `.env.nexus.local` (git-ignored, mode 600, managed by `nexus pull`) |
| `HEADROOM_*` | plugin | `.nexus/plugin.env` (written by `nexus pull`; do not edit) |

The hub keeps the listener DSN per environment (staging, QA, production) on its
side; operators copy it into `api.database_url` on each node.

### Heartbeat and model inventory (v0.21.0+)

`nexus-link-agent` sends an `online` heartbeat every `agent.heartbeat_sec`
seconds (default 60) to `POST /api/nodes/{id}/heartbeat`. The Nexus dashboard
shows a node as offline after five minutes without a heartbeat, so the
interval is capped at 120 seconds.

When `agent.models_url` points to the node's local OpenAI-compatible runtime
(LiteLLM or vLLM), the heartbeat also reports the models it serves, read from
`GET <models_url>/v1/models` on the node itself:

```json
{ "status": "online", "models": ["nexus-embed", { "id": "nexus-review-local", "max_model_len": 131072, "backing_model": "Qwen/Qwen3.6-35B-A3B-NVFP4" }] }
```

- Ids are exactly what clients send as `model` (LiteLLM: the aliases);
  `max_model_len` is included when the runtime reports it (vLLM).
- `backing_model` (v0.21.1+) names the physical model behind an id, so the hub
  can group aliases served by one runtime. LiteLLM: read from
  `GET <models_url>/model/info` (`litellm_params.model` without the provider
  prefix; the key in `models_api_key` must be allowed to read it). vLLM: the
  model's `root`, unless it is an absolute local path. Omitted when unknown;
  endpoints and keys from `/model/info` are never reported.
- At most 50 entries; ids outside `[A-Za-z0-9._:/@+-]{1,200}` and duplicates are dropped.
- If the runtime cannot be queried, `models` is omitted, so the hub keeps the
  last known inventory. An empty list means the runtime serves nothing.
- `models_url` and `models_api_key` never leave the device.

```bash
nexus-link config set agent.models_url http://127.0.0.1:4000   # enable inventory
nexus-link config set agent.models_api_key '<local-key>'       # if the runtime requires auth
nexus-link config set agent.heartbeat_sec 60                   # 1 to 120 seconds
nexus-link agent restart                                       # apply
```

---

## CLI Reference

### Core commands

```
nexus-link register --token <nxs_node_*> --cmd-token <nxs_cmd_*>
  Register this node. Runs preflight check. Writes both tokens and signing key
  to config. --force skips non-compatible device warning.
  --api-url <url> (default https://nexus.gatewarden.eu; https:// required,
  http:// only for localhost), --name <name>, --tags <a,b>,
  --skip-preflight, --replace-signing-key (take the hub's key even if the
  profile has a different one, ADR-0008).
  Re-registering an existing profile keeps its [agent] and [service]
  sections, compose.dir, compose.extra_extensions and compose.writable, and
  lists the kept non-default keys (v0.21.8+).
  --service-port <port> sets the command service port (v0.21.8+); it is also
  the port of the endpoint reported to the hub. Default: the configured port,
  else 8443.
  With --profile <name>, the units and config of the default profile are not
  touched (v0.21.8+), and existing binaries in /usr/local/bin are kept
  (v0.21.9+).

nexus-link preflight
  Run device compatibility check only (no registration).

nexus-link preflight --setup
  Full system provisioning: create nexus-link system user, install binaries
  to /usr/local/bin/, write systemd units, migrate config, enable and start
  services. Run with sudo. Idempotent — safe to re-run.

nexus-link status
  Show node registration and configured endpoints.

nexus-link reset [--force]
  Affects ALL profiles. Hard-reset: stop and disable all services, remove systemd unit files,
  delete /etc/nexus-link/, /var/lib/nexus-link/, and ~/.nexus-link/,
  uninstall binaries from /usr/local/bin/, remove the nexus-link system
  user. Use after deleting the node in the Nexus dashboard for a clean slate.
  Docker containers and compose files are not affected.

nexus-link --profile <name> reset [--force]
  Remove only this profile (v0.21.8+): its two units, config and state
  directory. Binaries, the system user and other profiles stay.

nexus-link [--profile <name>] unregister [--force]
  Send an offline heartbeat to the backend, stop the agent of the profile and
  remove its config.
```

### Token rotation

```
nexus-link [--profile <name>] refresh --token <nxs_node_*>
  Rotate the node token. Verifies the new token with a heartbeat before saving.
  Restarts the profile's agent and service if they are running. 24-hour grace
  period on the backend.

nexus-link [--profile <name>] refresh-cmd --cmd-token <nxs_cmd_*>
  Apply a rotated command token from the Nexus dashboard. Writes it to
  [api.tokens].command and compose.cmd_token, then restarts the profile's
  agent and service if they are running (the service reads the token only at
  startup). The hub invalidates the old token instantly, with no grace period;
  before v0.21.11 this command left the old token active on the node.
```

### Agent and config

```
All commands take the global options --profile <name> and --config <path>;
the agent and service binaries accept them too.

nexus-link agent start          Install (if needed), enable and start agent and service
nexus-link agent stop           Stop agent and service
nexus-link agent restart        Restart agent and service
nexus-link agent logs [-t N]    Show the last N log lines of both (default: 50)

nexus-link config show          Display the effective configuration (tokens shortened)
nexus-link config set <k> <v>   Set a configuration value
nexus-link config get <k>       Get a configuration value
nexus-link config path          Print the effective config file path

nexus-link upgrade [--force]    Upgrade to the latest release. Verifies the
                                SHA-256 checksum of the release and refuses a
                                release without one. Restart the services
                                afterwards: nexus-link agent restart
```

---

## Architecture

A hybrid data channel decouples telemetry from compose management:

```
┌────────────────────────────────────────────────────────────────────────┐
│  On-Premise Node (DGX Spark / A100 / H100)                             │
│                                                                        │
│  nexus-link-agent ──────────── nxs_node_* ────────────► Nexus API     │
│  (telemetry push, 6s)            POST /api/nodes/:id/telemetry         │
│                                                                        │
│  nexus-link-service ◄─── nxs_cmd_* + Ed25519 sig ─── Nexus Dashboard │
│  (axum HTTP :8443)               /api/compose/*                        │
│                                                                        │
│  nexus-link-service ◄─── PG LISTEN/NOTIFY ─── Supabase (port 5432)   │
│  (wake-up channel)               channel: node_cmd_<nodeId>            │
│                                  Triggers instant command poll          │
└────────────────────────────────────────────────────────────────────────┘
```

### Command Queue (ADR-0071)

The service uses a **reverse-agent pattern**: it polls the Nexus backend for
pending commands (`GET /api/nodes/:id/compose/commands/pending`). Starting with
v0.9.0, a PostgreSQL `LISTEN/NOTIFY` channel provides **instant wake-up** so
commands are picked up within milliseconds instead of waiting for the next poll
interval.

| Mode             | Latency       | Requires              |
|------------------|---------------|-----------------------|
| HTTP polling     | 2-30 s        | `nxs_cmd_*` token     |
| PG LISTEN/NOTIFY | < 100 ms      | `database_url` in config |
| Combined (default) | < 100 ms active, 30 s idle | Both configured |

The HTTP poll loop respects the `X-Poll-Interval` response header from the
backend: 2 s when commands are pending (active mode), 30 s when idle.
PG NOTIFY bypasses the interval entirely for instant response.

> Before 0.21.5 the listener hung right after connecting on every node (no
> error, no wake-up), so commands were only picked up by the idle poll.

How the listener works (0.21.5+):

- After `LISTEN node_cmd_<node_id>` (node id lowercase) the service sends a
  probe notification to its own channel. If it does not come back, the DSN
  cannot deliver notifications, typically the Supabase **transaction pooler**
  (port 6543); use the session pooler or a direct connection. The service
  logs `PG LISTEN self-test failed` and retries every 5 minutes.
- A `SELECT 1` health check every 30 s plus TCP keepalives detect dead
  connections; it reconnects with backoff (1 s to 30 s).
- The state is logged at start and on every change (`PG LISTEN wake-up
  state`), never the DSN, and reported in the heartbeat as `wake_listener`:
  `connected`, `disconnected` or `unconfigured`. The service writes it to
  `$STATE_DIRECTORY/wake_listener`, the agent reads it from there (both
  units of a profile share the systemd state directory; outside systemd the
  field is omitted).

**Fallback:** If the PG connection drops, the service continues with HTTP
polling and reconnects with exponential backoff (1 s to 30 s max).

### Components

```
nexus-link/
├── crates/
│   ├── nexus-link-cli/     # CLI binary: register, reset, refresh-cmd, config, …
│   ├── nexus-link-agent/   # Telemetry collector + push daemon
│   ├── nexus-link-service/ # Axum HTTP server — compose management (:8443)
│   └── nexus-link-core/    # Shared types, token auth, config, Ed25519
├── docker/
│   ├── Dockerfile.release  # Minimal runtime image (binary-only, no compiler)
│   ├── Dockerfile.native   # Native ARM64 full build (for local dev / Spark)
│   └── Dockerfile.service  # Cross-compiled aarch64 service image
└── .github/workflows/
    ├── ci.yml              # Clippy + fmt + tests (ubuntu + macos)
    └── release.yml         # Cross-compile → multi-arch container → GitHub Release
```

---

## Device Compatibility

Registration includes an automatic preflight check:

| Check        | What it verifies                      |
|--------------|---------------------------------------|
| Architecture | Linux aarch64 or x86\_64              |
| GPU          | NVIDIA GPU present (via `nvidia-smi`) |
| Docker       | Docker daemon accessible              |
| Network      | Nexus API reachable                   |
| Disk         | >= 10 GB available                    |
| Device Match | Known device in compatibility registry|

| Verdict             | Meaning                                                              |
|---------------------|----------------------------------------------------------------------|
| **COMPATIBLE**      | Device is in the tested registry. Registration proceeds.             |
| **NOT RECOMMENDED** | GPU detected but device is unknown. Use `--force` to proceed anyway. |
| **INCOMPATIBLE**    | No GPU detected. Registration blocked unless `--force` is passed.    |

### Known devices (fully tested)

| Device                  | Identifier  | Notes                                  |
|-------------------------|-------------|----------------------------------------|
| NVIDIA DGX Spark        | `gb10`      | GB10 Grace Blackwell, 128 GB, aarch64  |
| NVIDIA DGX Station A100 | `a100`      | 4× A100 80 GB, AMD EPYC, x86\_64      |
| NVIDIA DGX A100         | `dgx-a100`  | 8× A100 80 GB, AMD EPYC, x86\_64      |
| NVIDIA DGX H100         | `dgx-h100`  | 8× H100 80 GB, x86\_64                |

---

## CI/CD

All workflows pin actions to commit SHAs, run with least-privilege
`permissions:`, and build with the Rust version pinned in
`rust-toolchain.toml`. Dependabot (`.github/dependabot.yml`) bumps actions,
Cargo dependencies, the toolchain and the Debian base image digest weekly.
actionlint and zizmor configs live in `.github/`, hadolint's in
`.hadolint.yaml`.

**One Rust version everywhere.** `rust-toolchain.toml` is the single source
of truth: CI and the release build install it with `rustup toolchain
install`, rustup applies it locally and in devbox. The Docker builders
(`docker/Dockerfile.service`, `docker/Dockerfile.native`) cannot read it and
carry the same version as `ARG RUST_VERSION`; `make docker-build` passes it
from the toolchain file. `scripts/ci/check-rust-version.sh` runs in CI and
fails on any drift, a floating `:latest` image or an unpinned Debian base.
To bump Rust: change `channel` in `rust-toolchain.toml` (or take the
Dependabot PR), run `scripts/ci/check-rust-version.sh --fix`, commit both.

- **CI** (`ci.yml`) and **Integration Tests** (`integration.yml`): every push
  and PR to `main`, on Linux and macOS: `cargo fmt --check`,
  `cargo clippy -D warnings`, tests and CLI/service scenarios. CI also runs
  a gitleaks scan over the full history and `cargo audit` on `Cargo.lock`
  (fails on any RustSec vulnerability).

- **Release** (`release.yml`): triggered by `v*` tags. Builds through the
  reusable `release-build.yml`, then attaches both tarballs and their
  `.sha256` checksum files (v0.21.11+) to the GitHub Release. `release-build.yml` runs in order:
  1. **Verify version**: tag must equal the `Cargo.toml` workspace version, and
     `CHANGELOG.md` must have a section for it
  2. **Build binaries** (aarch64 + x86\_64) via `cross`
  3. **Verify artifacts**: all three binaries in each tarball, CLI
     `--version` matches
  4. **Container Image** (linux/arm64 + linux/amd64): copies the pre-built
     binary into `debian:bookworm-slim` via `Dockerfile.release` (no compiler,
     no QEMU)
  5. **Publish Multi-Arch Manifest**: tags `<version>`, `<major.minor>` and
     `latest` via `docker buildx imagetools create`

- **Release Dry Run** (`release-dryrun.yml`): the same `release-build.yml`
  without publishing (no image push, no GitHub Release, no tag). Runs on
  changes to release workflows, `docker/`, `rust-toolchain.toml`,
  `Cargo.toml`, `Cargo.lock` or `CHANGELOG.md`, and on demand:

  ```bash
  scripts/ci/release-dryrun.sh          # current branch (must be pushed)
  scripts/ci/release-dryrun.sh main     # explicit branch
  ```

### Container image

```bash
# Automatically selects the correct platform (arm64 or amd64)
docker pull ghcr.io/gwnexus/nexus-link/nexus-link-service:latest

# Pin to a specific version
docker pull ghcr.io/gwnexus/nexus-link/nexus-link-service:0.21.0
```

---

## Build

```bash
cargo build --release
```

### Cross-compile for ARM64 (DGX Spark)

```bash
cross build --release --target aarch64-unknown-linux-gnu
```

### Development quality gate

```bash
cargo fmt --all                          # format
cargo clippy --all -- -D warnings        # lint
cargo nextest run --all                  # test
make check                               # all three
```

Pre-commit hooks run `cargo fmt`, `cargo check`, and `cargo clippy` automatically
before each commit (installed via `pre-commit install --install-hooks`).

---

## Related

- [Gatewarden Nexus](https://nexus.gatewarden.eu) — Platform (Next.js / Supabase)
- [nexus-cli](https://github.com/gwnexus/nexus-cli) — Workspace CLI
- [nexus-mcp](https://github.com/gwnexus/nexus-mcp) — MCP server

---

## License

[Apache-2.0](LICENSE) — Copyright (c) 2026 RelicFrog Holding UG (haftungsbeschraenkt)
