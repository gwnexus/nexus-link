use nexus_link_core::config::{
    self, Config, DEFAULT_PROFILE, PROFILE_ENV_VAR, SERVICE_USER, SYSTEM_CONFIG_DIR,
    SYSTEM_STATE_DIR, dirs_home,
};
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use tracing::info;

/// Hard-reset the nexus-link installation on this device.
///
/// Removes all local credentials, keys, and configuration, stops all
/// nexus-link systemd services, removes unit files, the system user,
/// and installed binaries. Intended for use after a device has been
/// deleted in the Nexus dashboard and needs a clean slate for re-registration.
///
/// Unlike `unregister`, reset:
///   - Does NOT send any heartbeat to the backend (device may already be gone)
///   - Stops AND disables both nexus-link-agent and nexus-link-service
///   - Removes systemd unit files and reloads daemon
///   - Removes all files in ~/.nexus-link/, /etc/nexus-link/, AND /var/lib/nexus-link/
///   - Removes installed binaries from /usr/local/bin/
///   - Removes the nexus-link system user
///   - Never touches Docker containers or compose files
///
/// This affects every profile. With `--profile <name>` (or
/// `NEXUS_LINK_PROFILE`) only that profile is removed, see `reset_profile`.
pub async fn execute(force: bool) -> anyhow::Result<()> {
    if let Ok(profile) = std::env::var(PROFILE_ENV_VAR) {
        return reset_profile(&profile, force);
    }

    let mut profiles = vec![DEFAULT_PROFILE.to_string()];
    profiles.extend(config::named_profiles());
    let services: Vec<String> = profiles.iter().flat_map(|p| profile_services(p)).collect();

    let home = dirs_home();
    let config_path = config::default_config_path();
    let config_dir = Path::new(SYSTEM_CONFIG_DIR);
    let state_dir = Path::new(SYSTEM_STATE_DIR);

    // Describe what will be removed
    let node_info = if config_path.exists() {
        match Config::load() {
            Ok(c) => format!("node '{}' (ID: {})", c.node.name, c.node.node_id),
            Err(_) => "node (config unreadable)".to_string(),
        }
    } else if config_dir.join("config.toml").exists() {
        "node (system config)".to_string()
    } else if state_dir.join("config.toml").exists() {
        "node (legacy system config)".to_string()
    } else {
        "node (no config found)".to_string()
    };

    if !force {
        println!("This will RESET all nexus-link state for {}.", node_info);
        println!("  It affects ALL profiles: {}", profiles.join(", "));
        println!("  To remove a single profile: nexus-link --profile <name> reset");
        println!();
        println!("  The following will be removed:");
        println!("    {}  (legacy user directory)", home.display());
        println!("    {}  (system config directory)", SYSTEM_CONFIG_DIR);
        println!("    {}  (runtime state directory)", SYSTEM_STATE_DIR);
        println!("    /usr/local/bin/nexus-link*  (installed binaries)");
        println!("    /etc/systemd/system/nexus-link-*.service  (unit files)");
        println!("    System user '{}'", SERVICE_USER);
        println!();
        println!("  The following services will be stopped and disabled:");
        for service in &services {
            println!("    {service}");
        }
        println!();
        println!("  Docker containers and compose files are NOT affected.");
        println!();
        if !confirm()? {
            println!("Cancelled.");
            return Ok(());
        }
    }

    println!("Resetting nexus-link on {}...", node_info);
    println!();

    // 1. Stop and disable all nexus-link systemd services
    for service in &services {
        stop_service(service, true);
    }

    // 2. Remove systemd unit files
    remove_systemd_units(&services);

    // 3. Remove the legacy ~/.nexus-link/ directory
    remove_dir_if_exists(&home, "legacy config dir");

    // 4. Remove the system /etc/nexus-link/ directory
    remove_system_dir(config_dir);

    // 5. Remove the runtime state /var/lib/nexus-link/ directory
    remove_system_dir(state_dir);

    // 5. Remove installed binaries from /usr/local/bin/
    remove_installed_binaries();

    // 6. Remove the system user
    remove_system_user();

    println!();
    println!("Reset complete.");
    println!("  All credentials, config, services, and binaries removed.");
    println!("  Run 'nexus-link register' to re-register this device.");

    Ok(())
}

/// Remove one profile: its units, config and state. Binaries, the system
/// user, the shared `signing_key.pub` and all other profiles stay.
fn reset_profile(profile: &str, force: bool) -> anyhow::Result<()> {
    let services = profile_services(profile);
    let config_path =
        Path::new(SYSTEM_CONFIG_DIR).join(config::config_filename_for_profile(profile));
    let state_dir = config::state_dir_for_profile(profile);

    if !force {
        println!("This will RESET the nexus-link profile '{profile}' only.");
        println!();
        println!("  The following will be stopped, disabled and removed:");
        for service in &services {
            println!("    {service}");
        }
        println!("    {}", config_path.display());
        println!("    {}  (state of this profile)", state_dir.display());
        println!();
        println!(
            "  Other profiles, binaries, Docker containers and compose files are NOT affected."
        );
        println!();
        if !confirm()? {
            println!("Cancelled.");
            return Ok(());
        }
    }

    for service in &services {
        // No pkill: all profiles run the same binaries.
        stop_service(service, false);
    }
    remove_systemd_units(&services);

    // No exists() checks: these dirs are not readable for a login user.
    sudo_remove(&["rm", "-f"], &config_path, &[]);
    if profile == DEFAULT_PROFILE {
        // The state dirs of named profiles are below this one, so only the
        // files directly in it go. signing_key.pub is shared.
        sudo_remove(
            &["find"],
            &state_dir,
            &[
                "-maxdepth",
                "1",
                "-type",
                "f",
                "!",
                "-name",
                "signing_key.pub",
                "-delete",
            ],
        );
        // Otherwise the next setup would migrate it back.
        let _ = std::fs::remove_file(config::default_config_path());
    } else {
        sudo_remove(&["rm", "-rf"], &state_dir, &[]);
    }

    println!();
    println!("Reset of profile '{profile}' complete.");
    Ok(())
}

fn sudo_remove(command: &[&str], path: &Path, args: &[&str]) {
    let result = Command::new("sudo")
        .args(command)
        .arg(path)
        .args(args)
        .output();
    match result {
        Ok(o) if o.status.success() => println!("  Removed: {}", path.display()),
        _ => println!("  Warning: could not remove {}", path.display()),
    }
}

fn confirm() -> io::Result<bool> {
    print!("Proceed? [y/N] ");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(input.trim().eq_ignore_ascii_case("y"))
}

/// Unit names (without `.service`) of a profile.
fn profile_services(profile: &str) -> [String; 2] {
    [
        config::systemd_agent_service_name(profile),
        config::systemd_service_service_name(profile),
    ]
}

/// Stop and disable a unit. Tries user-mode first, then system-mode, then
/// (with `allow_pkill`) pkill. Never fails, best effort only.
fn stop_service(service: &str, allow_pkill: bool) {
    // Try systemctl --user first
    let user_stop = Command::new("systemctl")
        .args(["--user", "stop", service])
        .output();

    if let Ok(o) = user_stop
        && o.status.success()
    {
        println!("  Stopped (user service): {}", service);
        disable_service(service, true);
        return;
    }

    // Try system-wide (with sudo)
    let system_stop = Command::new("sudo")
        .args(["systemctl", "stop", service])
        .output();

    if let Ok(o) = system_stop
        && o.status.success()
    {
        println!("  Stopped (system service): {}", service);
        disable_service(service, false);
        return;
    }

    if !allow_pkill {
        println!("  Not running: {}", service);
        return;
    }

    // Fall back to pkill
    let pkill = Command::new("pkill").args(["-f", service]).output();

    match pkill {
        Ok(o) if o.status.success() => println!("  Killed process: {}", service),
        _ => println!("  Not running: {}", service),
    }
}

fn disable_service(service: &str, user: bool) {
    let result = if user {
        Command::new("systemctl")
            .args(["--user", "disable", service])
            .output()
    } else {
        Command::new("sudo")
            .args(["systemctl", "disable", service])
            .output()
    };

    if let Ok(o) = result
        && o.status.success()
    {
        info!("Disabled service: {}", service);
    }
}

fn remove_systemd_units(services: &[String]) {
    for service in services {
        let unit = format!("/etc/systemd/system/{service}.service");
        if Path::new(&unit).exists() {
            let result = Command::new("sudo").args(["rm", "-f", &unit]).output();
            match result {
                Ok(o) if o.status.success() => println!("  Removed: {}", unit),
                _ => println!("  Warning: could not remove {}", unit),
            }
        }
    }

    // Reload systemd daemon
    let _ = Command::new("sudo")
        .args(["systemctl", "daemon-reload"])
        .output();
    println!("  Systemd daemon reloaded");
}

fn remove_dir_if_exists(dir: &Path, label: &str) {
    if !dir.exists() {
        return;
    }

    match std::fs::remove_dir_all(dir) {
        Ok(()) => println!("  Removed: {} ({})", dir.display(), label),
        Err(e) => println!("  Warning: could not remove {} — {}", dir.display(), e),
    }
}

fn remove_system_dir(dir: &Path) {
    if !dir.exists() {
        return;
    }

    let result = Command::new("sudo")
        .args(["rm", "-rf", &dir.to_string_lossy()])
        .output();

    match result {
        Ok(o) if o.status.success() => println!("  Removed: {} (system config dir)", dir.display()),
        _ => println!("  Warning: could not remove {}", dir.display()),
    }
}

fn remove_installed_binaries() {
    let binaries = &[
        "/usr/local/bin/nexus-link",
        "/usr/local/bin/nexus-link-agent",
        "/usr/local/bin/nexus-link-service",
    ];

    for bin in binaries {
        if Path::new(bin).exists() || std::fs::symlink_metadata(bin).is_ok() {
            let result = Command::new("sudo").args(["rm", "-f", bin]).output();
            match result {
                Ok(o) if o.status.success() => println!("  Removed: {}", bin),
                _ => println!("  Warning: could not remove {}", bin),
            }
        }
    }
}

fn remove_system_user() {
    // Check if user exists
    let check = Command::new("id").arg(SERVICE_USER).output();
    if let Ok(o) = check
        && !o.status.success()
    {
        return; // User doesn't exist, nothing to do
    }

    let result = Command::new("sudo")
        .args(["userdel", SERVICE_USER])
        .output();

    match result {
        Ok(o) if o.status.success() => {
            println!("  Removed system user: {}", SERVICE_USER)
        }
        _ => println!("  Warning: could not remove user {}", SERVICE_USER),
    }
}
