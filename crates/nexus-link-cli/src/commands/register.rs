use nexus_link_core::config::{
    ApiConfig, ApiTokens, ComposeConfig, Config, NodeConfig, SYSTEM_CONFIG_DIR, TokenEntry,
    registered_require_signatures, registered_signing_keys, registration_base, signing_key_dirs,
    system_config_path,
};
use nexus_link_core::preflight::{self, PreflightVerdict};
use nexus_link_core::signing::load_verifying_keys;
use nexus_link_core::types::RegisterRequest;
use tracing::info;

#[allow(clippy::too_many_arguments)] // one parameter per CLI flag
pub async fn execute(
    api_url: String,
    token: String,
    cmd_token: Option<String>,
    name: Option<String>,
    tags: Vec<String>,
    service_port: Option<u16>,
    skip_preflight: bool,
    force: bool,
    replace_signing_key: bool,
) -> anyhow::Result<()> {
    let hostname = hostname::get()
        .map(|h| h.to_string_lossy().to_string())
        .unwrap_or_else(|_| "unknown".to_string());

    let node_name = name.unwrap_or_else(|| hostname.clone());

    // Run preflight check unless explicitly skipped
    if !skip_preflight {
        info!("Running device preflight check...");
        let report = preflight::run_preflight();
        preflight::print_report(&report);

        match report.verdict {
            PreflightVerdict::Compatible => {}
            PreflightVerdict::NotRecommended => {
                if !force {
                    anyhow::bail!(
                        "Device is not in the compatibility registry. \
                         Use --force to register anyway, or --skip-preflight to bypass checks."
                    );
                }
                println!("  Proceeding with registration (--force)...");
                println!();
            }
            PreflightVerdict::Incompatible => {
                if !force {
                    anyhow::bail!(
                        "Device is incompatible (no GPU detected). \
                         Nexus Link requires NVIDIA GPU hardware."
                    );
                }
                println!("  WARNING: Forcing registration on incompatible device...");
                println!();
            }
        }
    }

    nexus_link_core::config::validate_api_url(&api_url)?;
    info!("Registering node '{}' with Nexus at {}", node_name, api_url);

    // Run system setup (create nexus-link user, dirs, migrate config)
    println!("Running system setup...");
    let setup_report = nexus_link_core::setup::run_setup();
    nexus_link_core::setup::print_report(&setup_report);
    if !setup_report.success {
        anyhow::bail!("System setup failed — resolve the issues above before registering.");
    }

    // Validate node token format
    if !nexus_link_core::token::validate_token_format(&token) {
        anyhow::bail!("Invalid token format. Expected: nxs_node_<...>");
    }

    // Validate cmd_token format if provided
    if let Some(ref ct) = cmd_token
        && !nexus_link_core::token::validate_cmd_token_format(ct)
    {
        anyhow::bail!("Invalid cmd-token format. Expected: nxs_cmd_<...>");
    }

    // The existing config of this profile: its port is part of the endpoint
    // reported to the hub.
    let save_path = if std::path::Path::new(SYSTEM_CONFIG_DIR).exists() {
        system_config_path()
    } else {
        nexus_link_core::config::effective_config_path()
    };
    let existing = save_path
        .exists()
        .then(|| Config::load_from(save_path.clone()).ok())
        .flatten();
    // Local settings ([agent], [service], compose dir/extensions/writable)
    // survive a re-registration; a fresh profile gets the defaults.
    let mut base = registration_base(existing.as_ref());
    if let Some(port) = service_port {
        base.service.port = port;
    }

    // Detect private IP — used as the service endpoint when no public DNS is available.
    // For nodes behind WireGuard / LAN-only setups this is the only reachable address.
    let private_ip = nexus_link_core::network::detect_private_ip();
    let public_endpoint = private_ip
        .as_deref()
        .map(|ip| nexus_link_core::network::format_service_endpoint(ip, base.service.port));

    if let Some(ref ep) = public_endpoint {
        println!("  Detected private IP → service endpoint: {}", ep);
    } else {
        println!("  Warning: could not detect private IP. public_endpoint will be unset.");
    }

    let client = reqwest::Client::new();
    let register_req = RegisterRequest {
        name: node_name.clone(),
        private_ip: private_ip.clone(),
        tags: tags.clone(),
        description: Some(format!("Registered via nexus-link CLI from {}", hostname)),
        public_endpoint,
    };

    let resp = client
        .post(format!("{}/api/nodes/register", api_url))
        .bearer_auth(&token)
        .json(&register_req)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        anyhow::bail!("Registration failed ({}): {}", status, body);
    }

    let register_resp: nexus_link_core::types::RegisterResponse = resp.json().await?;

    // Save config locally — new [api.tokens] + [agent] layout
    let resolved_cmd_token = register_resp.cmd_token.clone().or(cmd_token);

    // Per-profile signing keys (ADR-0008): never overwrite a configured,
    // differing key of this profile unless --replace-signing-key is given.
    let signing = registered_signing_keys(
        existing.as_ref().map(|c| &c.compose),
        register_resp.signing_public_key.as_deref(),
        replace_signing_key,
    );
    // Enforced by default for a fresh profile; an existing profile keeps
    // its value (ADR-0007).
    let require_signatures = registered_require_signatures(existing.as_ref().map(|c| &c.compose));

    let telemetry_entry = TokenEntry {
        token: register_resp.token.clone(),
        scope: "read".to_string(),
    };
    let command_entry = resolved_cmd_token.as_deref().map(|t| TokenEntry {
        token: t.to_string(),
        scope: "read_write".to_string(),
    });

    let config = Config {
        node: NodeConfig {
            node_id: register_resp.node_id.clone(),
            name: node_name.clone(),
            token: register_resp.token.clone(),
            tags,
        },
        api: ApiConfig {
            base_url: api_url,
            database_url: register_resp.database_url.clone(),
            tokens: ApiTokens {
                telemetry: Some(telemetry_entry),
                command: command_entry,
            },
            push_interval_secs: None,
        },
        agent: base.agent,
        service: base.service,
        compose: ComposeConfig {
            cmd_token: resolved_cmd_token,
            signing_public_key: signing.signing_public_key.clone(),
            signing_public_keys: signing.signing_public_keys.clone(),
            require_signatures,
            ..base.compose
        },
    };

    // Save config to system path (preferred) or fallback to user path.
    // Permissions come from save_to: 0640 root:nexus-link in /etc/nexus-link
    // (service reads, cannot modify), 0600 in ~/.nexus-link.
    // The signing key goes only into this profile's config; the shared
    // signing_key.pub is no longer written (ADR-0008).
    config.save_to(save_path.clone())?;

    if signing.kept_existing {
        println!(
            "  Warning: the hub's command signing key differs from the key configured \
             for this profile; the configured key was kept."
        );
        println!("  Re-run with --replace-signing-key to use the hub's key.");
    } else if config.compose.signing_public_key.is_some()
        || config.compose.signing_public_keys.is_some()
    {
        println!("  Signing key: stored in {}", save_path.display());
    }

    if !base.kept_non_default.is_empty() {
        println!(
            "  Kept from the existing config: {}",
            base.kept_non_default.join(", ")
        );
    }

    if config.compose.require_signatures
        && load_verifying_keys(&config.compose, &signing_key_dirs())
            .keys()
            .is_empty()
    {
        println!(
            "  Warning: compose.require_signatures = true but the hub sent no command \
             signing key and none is configured; every compose command will be rejected."
        );
        println!("  Set the hub's public key before starting the service:");
        println!("    nexus-link config set compose.signing_public_key <key>");
    }

    println!("Node registered successfully!");
    println!("  Node ID: {}", register_resp.node_id);
    println!("  Name:    {}", node_name);
    println!("  Config:  {}", save_path.display());

    // Remind the operator if the C&C channel is not yet configured
    if config.compose.cmd_token.is_none() {
        println!();
        println!("  Note: C&C channel not configured (--cmd-token not provided).");
        println!("  Compose management API will return 403 until a cmd token is set:");
        println!("    nexus-link config set compose.cmd_token <nxs_cmd_*>");
    }

    Ok(())
}

// Minimal hostname helper
mod hostname {
    use std::ffi::OsString;

    pub fn get() -> Result<OsString, std::io::Error> {
        #[cfg(unix)]
        {
            use std::process::Command;
            let output = Command::new("hostname").output()?;
            Ok(OsString::from(
                String::from_utf8_lossy(&output.stdout).trim().to_string(),
            ))
        }
        #[cfg(not(unix))]
        {
            Ok(OsString::from("unknown"))
        }
    }
}
