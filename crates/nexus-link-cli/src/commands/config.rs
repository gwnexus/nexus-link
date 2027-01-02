use nexus_link_core::config::{self, Config, TokenEntry};
use nexus_link_core::heartbeat::HEARTBEAT_SEC_RANGE;

pub async fn show() -> anyhow::Result<()> {
    let config_path = config::effective_config_path();

    if !config_path.exists() {
        println!("No config found at {}", config_path.display());
        println!("Run 'nexus-link register' first.");
        return Ok(());
    }

    let config = Config::load()?;

    println!("Nexus Link Configuration");
    println!("========================");
    println!();
    println!("  Config file: {}", config_path.display());
    println!();
    println!("  [node]");
    println!("  node_id          = {}", config.node.node_id);
    println!("  name             = {}", config.node.name);
    println!("  token            = {}...", token_hint(&config.node.token));
    if !config.node.tags.is_empty() {
        println!("  tags             = {}", config.node.tags.join(", "));
    }
    println!();
    println!("  [api]");
    println!("  base_url         = {}", config.api.base_url);
    println!();
    println!("  [api.tokens]");
    match &config.api.tokens.telemetry {
        Some(t) => println!(
            "  telemetry        = {{ token = {}..., scope = \"{}\" }}",
            token_hint(&t.token),
            t.scope
        ),
        None => println!("  telemetry        = (not configured)"),
    }
    match &config.api.tokens.command {
        Some(t) => println!(
            "  command          = {{ token = {}..., scope = \"{}\" }}",
            token_hint(&t.token),
            t.scope
        ),
        None => println!("  command          = (not configured)"),
    }
    println!();
    println!("  [agent]");
    println!("  push_sec         = {}", config.agent.push_sec);
    println!("  poll_sec         = {}", config.agent.poll_sec);
    println!("  heartbeat_sec    = {}", config.agent.heartbeat_sec);
    match &config.agent.models_url {
        Some(u) => println!("  models_url       = {}", u),
        None => println!("  models_url       = (not configured; no model inventory)"),
    }
    if config.agent.models_api_key.is_some() {
        println!("  models_api_key   = (set)");
    }
    println!();
    println!("  [service]");
    println!("  listen_addr      = {}", config.service.listen_addr);
    println!("  port             = {}", config.service.port);
    println!();
    println!("  [compose]");
    println!("  dir              = {}", config.compose.dir.display());
    println!(
        "  extra_extensions = {}",
        config.compose.extra_extensions.join(", ")
    );
    match config.cmd_token() {
        Some(t) => println!("  cmd_token        = {}...", token_hint(t)),
        None => println!("  cmd_token        = (not configured — C&C channel disabled)"),
    }
    match (
        &config.compose.signing_public_keys,
        &config.compose.signing_public_key,
    ) {
        (Some(list), _) => {
            let shown: Vec<&str> = list.iter().map(|k| &k[..20.min(k.len())]).collect();
            println!("  signing_keys     = {}... (rotation)", shown.join("..., "));
        }
        (None, Some(k)) => println!("  signing_key      = {}...", &k[..20.min(k.len())]),
        (None, None) => println!(
            "  signing_key      = (not in config — legacy signing_key.pub is used if present)"
        ),
    }
    println!(
        "  require_signatures = {}",
        config.compose.require_signatures
    );
    println!("  writable         = {}", config.compose.writable);

    Ok(())
}

pub async fn set(key: String, value: String) -> anyhow::Result<()> {
    let mut config = Config::load()?;

    match key.as_str() {
        "api.base_url" | "api_url" => {
            config::validate_api_url(&value)?;
            config.api.base_url = value.clone();
            println!("  api.base_url = {}", value);
        }
        "agent.push_sec" | "api.push_interval_secs" | "push_interval" | "interval" => {
            let secs: u64 = value
                .parse()
                .map_err(|_| anyhow::anyhow!("Invalid value: expected integer (seconds)"))?;
            if secs < 1 {
                anyhow::bail!("Push interval must be at least 1 second");
            }
            config.agent.push_sec = secs;
            println!("  agent.push_sec = {}", secs);
        }
        "agent.poll_sec" | "poll_sec" => {
            let secs: u64 = value
                .parse()
                .map_err(|_| anyhow::anyhow!("Invalid value: expected integer (seconds)"))?;
            if secs < 1 {
                anyhow::bail!("Poll interval must be at least 1 second");
            }
            config.agent.poll_sec = secs;
            println!("  agent.poll_sec = {}", secs);
        }
        "agent.heartbeat_sec" | "heartbeat_sec" => {
            let secs: u64 = value
                .parse()
                .map_err(|_| anyhow::anyhow!("Invalid value: expected integer (seconds)"))?;
            if !HEARTBEAT_SEC_RANGE.contains(&secs) {
                anyhow::bail!(
                    "Heartbeat interval must be {}-{} seconds (hub marks nodes offline after 5 minutes)",
                    HEARTBEAT_SEC_RANGE.start(),
                    HEARTBEAT_SEC_RANGE.end()
                );
            }
            config.agent.heartbeat_sec = secs;
            println!("  agent.heartbeat_sec = {}", secs);
        }
        "agent.models_url" | "models_url" => {
            if value.is_empty() {
                config.agent.models_url = None;
                println!("  agent.models_url cleared (no model inventory)");
            } else {
                if !(value.starts_with("http://") || value.starts_with("https://")) {
                    anyhow::bail!("models_url must start with http:// or https://");
                }
                config.agent.models_url = Some(value.clone());
                println!("  agent.models_url = {}", value);
            }
        }
        "agent.models_api_key" | "models_api_key" => {
            config.agent.models_api_key = if value.is_empty() { None } else { Some(value) };
            println!("  agent.models_api_key updated");
        }
        "api.tokens.telemetry" | "telemetry_token" => {
            config.api.tokens.telemetry = if value.is_empty() {
                None
            } else {
                Some(TokenEntry {
                    token: value.clone(),
                    scope: "read".to_string(),
                })
            };
            // Keep node.token in sync
            if let Some(ref t) = config.api.tokens.telemetry {
                config.node.token = t.token.clone();
            }
            println!("  api.tokens.telemetry updated");
        }
        "api.tokens.command" | "command_token" => {
            config.api.tokens.command = if value.is_empty() {
                None
            } else {
                Some(TokenEntry {
                    token: value.clone(),
                    scope: "read_write".to_string(),
                })
            };
            // Keep compose.cmd_token in sync for backward compat
            config.compose.cmd_token = config.api.tokens.command.as_ref().map(|t| t.token.clone());
            println!("  api.tokens.command updated");
            println!("  Restart the services to apply it: nexus-link agent restart");
        }
        "service.listen_addr" | "listen_addr" => {
            config.service.listen_addr = value.clone();
            println!("  service.listen_addr = {}", value);
        }
        "service.port" | "port" => {
            let port: u16 = value
                .parse()
                .map_err(|_| anyhow::anyhow!("Invalid value: expected port number (1-65535)"))?;
            config.service.port = port;
            println!("  service.port = {}", port);
        }
        "node.name" | "name" => {
            config.node.name = value.clone();
            println!("  node.name = {}", value);
        }
        "node.tags" | "tags" => {
            config.node.tags = value.split(',').map(|s| s.trim().to_string()).collect();
            println!("  node.tags = {:?}", config.node.tags);
        }
        "compose.dir" | "compose_dir" => {
            config.compose.dir = std::path::PathBuf::from(&value);
            println!("  compose.dir = {}", value);
        }
        "compose.cmd_token" | "cmd_token" => {
            if !value.is_empty() && !nexus_link_core::token::validate_cmd_token_format(&value) {
                anyhow::bail!("Invalid cmd_token format. Expected: nxs_cmd_<...>");
            }
            config.set_cmd_token(if value.is_empty() {
                None
            } else {
                Some(value.clone())
            });
            println!("  compose.cmd_token = {}...", token_hint(&value));
            println!("  Restart the services to apply it: nexus-link agent restart");
        }
        "compose.require_signatures" | "require_signatures" => {
            let v: bool = value
                .parse()
                .map_err(|_| anyhow::anyhow!("Expected true or false"))?;
            config.compose.require_signatures = v;
            println!("  compose.require_signatures = {}", v);
        }
        "compose.writable" => {
            let v: bool = value
                .parse()
                .map_err(|_| anyhow::anyhow!("Expected true or false"))?;
            config.compose.writable = v;
            println!("  compose.writable = {}", v);
            println!(
                "  Re-run `nexus-link agent start` (or `nexus-link preflight --setup`) to update \
                 the service unit's write access"
            );
        }
        "compose.signing_public_key" | "signing_public_key" => {
            // Only this profile's config; the shared signing_key.pub is left
            // alone (ADR-0008). A single key ends a rotation list.
            if value.is_empty() {
                config.compose.signing_public_key = None;
                println!("  compose.signing_public_key cleared");
            } else {
                if nexus_link_core::signing::decode_verifying_key(&value).is_none() {
                    anyhow::bail!("Invalid signing key: expected base64url, 32 bytes");
                }
                config.compose.signing_public_key = Some(value.clone());
                println!(
                    "  compose.signing_public_key = {}...",
                    &value[..20.min(value.len())]
                );
            }
            if config.compose.signing_public_keys.take().is_some() {
                println!("  compose.signing_public_keys cleared");
            }
            println!("  Restart the service to apply the key");
        }
        "compose.signing_public_keys" | "signing_public_keys" => {
            // Rotation list (ADR-0008), comma-separated, at most two keys.
            let keys: Vec<String> = value
                .split(',')
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect();
            if keys.is_empty() {
                config.compose.signing_public_keys = None;
                println!("  compose.signing_public_keys cleared");
            } else {
                if keys.len() > nexus_link_core::signing::MAX_SIGNING_KEYS {
                    anyhow::bail!(
                        "At most {} signing keys are allowed",
                        nexus_link_core::signing::MAX_SIGNING_KEYS
                    );
                }
                if keys
                    .iter()
                    .any(|k| nexus_link_core::signing::decode_verifying_key(k).is_none())
                {
                    anyhow::bail!("Invalid signing key: expected base64url, 32 bytes");
                }
                println!("  compose.signing_public_keys = {} key(s)", keys.len());
                config.compose.signing_public_keys = Some(keys);
            }
            println!("  Restart the service to apply the keys");
        }
        _ => {
            anyhow::bail!(
                "Unknown config key: '{}'\n\nAvailable keys:\n  \
                 api_url, agent.push_sec, agent.poll_sec,\n  \
                 agent.heartbeat_sec, agent.models_url, agent.models_api_key,\n  \
                 api.tokens.telemetry, api.tokens.command,\n  \
                 listen_addr, port, name, tags,\n  \
                 compose_dir, compose.cmd_token, compose.signing_public_key,\n  \
                 compose.signing_public_keys,\n  \
                 compose.require_signatures, compose.writable",
                key
            );
        }
    }

    config.save()?;
    println!("  Config saved.");

    Ok(())
}

pub async fn get(key: String) -> anyhow::Result<()> {
    let config = Config::load()?;

    let value = match key.as_str() {
        "api.base_url" | "api_url" => config.api.base_url,
        "agent.push_sec" | "api.push_interval_secs" | "push_interval" | "interval" => {
            config.agent.push_sec.to_string()
        }
        "agent.poll_sec" | "poll_sec" => config.agent.poll_sec.to_string(),
        "agent.heartbeat_sec" | "heartbeat_sec" => config.agent.heartbeat_sec.to_string(),
        "agent.models_url" | "models_url" => config
            .agent
            .models_url
            .unwrap_or_else(|| "(not configured)".to_string()),
        "api.tokens.telemetry" | "telemetry_token" => config
            .api
            .tokens
            .telemetry
            .as_ref()
            .map(|t| t.token.clone())
            .unwrap_or_else(|| "(not configured)".to_string()),
        "api.tokens.command" | "command_token" => config
            .api
            .tokens
            .command
            .as_ref()
            .map(|t| t.token.clone())
            .unwrap_or_else(|| "(not configured)".to_string()),
        "service.listen_addr" | "listen_addr" => config.service.listen_addr,
        "service.port" | "port" => config.service.port.to_string(),
        "node.name" | "name" => config.node.name,
        "node.node_id" | "node_id" => config.node.node_id,
        "node.tags" | "tags" => config.node.tags.join(","),
        "node.token" | "token" => config.node.token,
        "compose.dir" | "compose_dir" => config.compose.dir.to_string_lossy().to_string(),
        "compose.cmd_token" | "cmd_token" => config
            .cmd_token()
            .map(str::to_string)
            .unwrap_or_else(|| "(not configured)".to_string()),
        "compose.require_signatures" | "require_signatures" => {
            config.compose.require_signatures.to_string()
        }
        "compose.writable" => config.compose.writable.to_string(),
        "compose.signing_public_key" | "signing_public_key" => config
            .compose
            .signing_public_key
            .unwrap_or_else(|| "(not configured)".to_string()),
        "compose.signing_public_keys" | "signing_public_keys" => config
            .compose
            .signing_public_keys
            .map(|k| k.join(","))
            .unwrap_or_else(|| "(not configured)".to_string()),
        _ => {
            anyhow::bail!(
                "Unknown config key: '{}'\n\nAvailable keys:\n  \
                 api_url, agent.push_sec, agent.poll_sec,\n  \
                 agent.heartbeat_sec, agent.models_url,\n  \
                 api.tokens.telemetry, api.tokens.command,\n  \
                 listen_addr, port, name, node_id, tags, token,\n  \
                 compose_dir, compose.cmd_token, compose.signing_public_key,\n  \
                 compose.signing_public_keys,\n  \
                 compose.require_signatures, compose.writable",
                key
            );
        }
    };

    println!("{}", value);
    Ok(())
}

pub async fn path() -> anyhow::Result<()> {
    println!("{}", config::effective_config_path().display());
    Ok(())
}

/// The first characters of a token (its type prefix and a few more), enough to
/// tell tokens apart without printing a usable secret.
fn token_hint(token: &str) -> &str {
    let end = token.char_indices().nth(12).map_or(token.len(), |(i, _)| i);
    &token[..end]
}
