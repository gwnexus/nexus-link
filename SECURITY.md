# Security Policy

## Supported Versions

| Version | Supported |
| ------- | --------- |
| 0.21.x  | Yes       |
| < 0.21  | No        |

## Reporting a Vulnerability

If you discover a security vulnerability, please report it responsibly:

1. **Do not** open a public GitHub issue
2. Email **post+security@gatewarden.eu** with:
   - Description of the vulnerability
   - Steps to reproduce
   - Potential impact
   - Affected component (CLI, agent, service, core)
3. You will receive an acknowledgement within 48 hours
4. We will work with you to understand and address the issue before any
   public disclosure

## Scope

The following are in scope:

- Node token handling and storage (`nxs_node_*`)
- TLS configuration and certificate management
- Command authentication and signature verification
- Network communication (telemetry push, command reception)
- Local file system operations (config, credentials)
- Install script (`install.sh`)
- Docker image security (base images, runtime user)

## Out of Scope

- Denial of service against the Nexus backend (report to the platform team)
- Social engineering
- Physical access attacks

## Disclosure Policy

We follow coordinated disclosure. We ask that you give us reasonable time
(typically 90 days) to address the issue before making it public.

## Security Best Practices

When deploying nexus-link:

- Keep the config restricted: nexus-link writes `/etc/nexus-link` configs as
  `0640 root:nexus-link` and user configs (`~/.nexus-link`) as `0600`; do not
  widen them
- The service speaks plain HTTP. Keep it on `127.0.0.1` (default) or a private
  network (WireGuard/VPN), or put a TLS reverse proxy in front of it
- Keep `compose.require_signatures = true` so writes need a hub signature
- After rotating the command token in the dashboard, run
  `nexus-link [--profile <name>] refresh-cmd` on v0.21.11 or newer; older
  releases left the old token active (see CHANGELOG 0.21.11)
- Run the service as a non-root user (Docker images use `nexus-link` user)
- Keep the binary updated to the latest release (`nexus-link upgrade` verifies
  the release checksum)
- Monitor the service logs for unauthorized command attempts
