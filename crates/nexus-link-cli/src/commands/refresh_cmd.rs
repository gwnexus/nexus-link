use nexus_link_core::config::Config;

/// Apply a rotated C&C command token to the local config.
///
/// The backend's `POST /api/nodes/:id/rotate-cmd` invalidates the old token
/// immediately.  The operator copies the new `nxs_cmd_*` token from the
/// dashboard and runs:
///
///   nexus-link refresh-cmd --cmd-token <nxs_cmd_*>
///
/// The token is written to `api.tokens.command` and `compose.cmd_token`.
/// nexus-link-service reads it only at startup, so the profile's running
/// services are restarted afterwards.
pub async fn execute(cmd_token: String) -> anyhow::Result<()> {
    // 1. Validate nxs_cmd_* prefix
    if !nexus_link_core::token::validate_cmd_token_format(&cmd_token) {
        anyhow::bail!(
            "Invalid cmd-token format. Expected: nxs_cmd_<...>\n\
             Copy the new token from the Nexus dashboard (Hardware → Node → Rotate C&C Token)."
        );
    }

    // 2. Load current config
    let mut config = Config::load()?;

    // 3. Check for no-op
    if config.cmd_token() == Some(cmd_token.as_str()) {
        println!("C&C token is already set to the provided value. Nothing to do.");
        return Ok(());
    }

    let node_name = &config.node.name;
    let prefix = cmd_token[..cmd_token.len().min(12)].to_owned();

    println!("Updating C&C token for node '{}'...", node_name);

    // 4. Write the new token to both locations, then reload the services
    config.set_cmd_token(Some(cmd_token));
    config.save()?;

    println!("  C&C token updated. Prefix: {}...", prefix);
    crate::commands::agent::restart_running_units();

    Ok(())
}
