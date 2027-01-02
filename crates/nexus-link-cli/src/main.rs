use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

mod commands;

#[derive(Parser)]
#[command(
    name = "nexus-link",
    about = concat!(
        "Nexus Link v",
        env!("CARGO_PKG_VERSION"),
        " — Nexus hardware node agent\n",
        "(C) 2025-present RelicFrog Holding UG | Nexus Product Group"
    ),
    long_about = concat!(
        "Nexus Link v",
        env!("CARGO_PKG_VERSION"),
        " — Nexus hardware node agent\n",
        "(C) 2025-present RelicFrog Holding UG | Nexus Product Group"
    ),
    version
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,

    /// Path to config file
    #[arg(long, global = true)]
    config: Option<String>,

    /// Named profile for multi-endpoint support (e.g. staging, production)
    #[arg(long, global = true)]
    profile: Option<String>,
}

#[derive(Subcommand)]
enum Commands {
    /// Register this node with the Nexus backend
    Register {
        /// Nexus API base URL
        #[arg(long, default_value = "https://nexus.gatewarden.eu")]
        api_url: String,

        /// Node registration token (nxs_node_*)
        #[arg(long)]
        token: String,

        /// C&C command token (nxs_cmd_*) for compose management.
        /// Generated in the Nexus dashboard alongside the node token.
        #[arg(long)]
        cmd_token: Option<String>,

        /// Human-readable name for this node
        #[arg(long)]
        name: Option<String>,

        /// Tags for categorization
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,

        /// Port of this profile's command service. Default: the port in the
        /// existing config of the profile, else 8443
        #[arg(long)]
        service_port: Option<u16>,

        /// Skip the device preflight check
        #[arg(long)]
        skip_preflight: bool,

        /// Force registration even if device is not recommended
        #[arg(long)]
        force: bool,

        /// Replace a configured command signing key of this profile with the
        /// hub's key (by default a differing key is kept, ADR-0008)
        #[arg(long)]
        replace_signing_key: bool,
    },

    /// Run device preflight check without registering
    Preflight {
        /// Also run system setup: create dedicated service user, directories, and permissions
        #[arg(long)]
        setup: bool,
    },

    /// Refresh the node token (node token rotation)
    Refresh {
        /// New node token (nxs_node_*) from the Nexus dashboard
        #[arg(long)]
        token: String,
    },

    /// Refresh the C&C command token (cmd token rotation).
    /// Run this after rotating the token in the Nexus dashboard; the
    /// profile's running services are restarted to apply it.
    RefreshCmd {
        /// New C&C command token (nxs_cmd_*) from the Nexus dashboard
        #[arg(long)]
        cmd_token: String,
    },

    /// Show current node status
    Status,

    /// Unregister this node and remove local credentials
    Unregister {
        /// Skip confirmation prompt and suppress errors
        #[arg(long)]
        force: bool,
    },

    /// Hard-reset this device: remove all credentials and keys of ALL
    /// profiles, stop and disable all nexus-link services. With --profile,
    /// remove only that profile. Use after deleting the node in the Nexus
    /// dashboard to prepare for clean re-registration.
    Reset {
        /// Skip confirmation prompt
        #[arg(long)]
        force: bool,
    },

    /// Upgrade nexus-link to the latest release
    Upgrade {
        /// Force re-download even if already on latest version
        #[arg(long)]
        force: bool,
    },

    /// Configuration management
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// Agent daemon management
    Agent {
        #[command(subcommand)]
        action: AgentAction,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Display current configuration
    Show,
    /// Set a configuration value (e.g. nexus-link config set api_url https://...)
    Set {
        /// Config key, e.g. api.base_url, agent.push_sec, service.port,
        /// compose.dir, compose.cmd_token (see README, "Config management")
        key: String,
        /// New value
        value: String,
    },
    /// Get a configuration value
    Get {
        /// Config key
        key: String,
    },
    /// Show the config file path
    Path,
}

#[derive(Subcommand)]
enum AgentAction {
    /// Start the telemetry agent and command service
    Start,
    /// Stop the running agent and service
    Stop,
    /// Restart the agent and service (stop + start)
    Restart,
    /// Show agent logs
    Logs {
        /// Number of tail lines
        #[arg(short, long, default_value = "50")]
        tail: u32,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();

    // Wire global --config flag into env var so Config::load() picks it up
    if let Some(ref config_path) = cli.config {
        // SAFETY: set_var is called before any threads are spawned (single-threaded main).
        unsafe { std::env::set_var("NEXUS_LINK_CONFIG", config_path) };
    }

    // Wire global --profile flag into env var so Config::load() uses the correct profile
    if let Some(ref profile) = cli.profile {
        unsafe { std::env::set_var("NEXUS_LINK_PROFILE", profile) };
    }
    // The name becomes part of file, directory and unit names.
    let profile = nexus_link_core::config::active_profile();
    if !nexus_link_core::config::is_valid_profile_name(&profile) {
        anyhow::bail!(
            "Invalid profile name '{profile}': use letters, digits, '-', '_' and '.', \
             not starting with '.' or '-'"
        );
    }

    match cli.command {
        Commands::Register {
            api_url,
            token,
            cmd_token,
            name,
            tags,
            service_port,
            skip_preflight,
            force,
            replace_signing_key,
        } => {
            commands::register::execute(
                api_url,
                token,
                cmd_token,
                name,
                tags,
                service_port,
                skip_preflight,
                force,
                replace_signing_key,
            )
            .await
        }
        Commands::Preflight { setup } => {
            let report = nexus_link_core::preflight::run_preflight();
            nexus_link_core::preflight::print_report(&report);

            if setup {
                let setup_report = nexus_link_core::setup::run_setup();
                nexus_link_core::setup::print_report(&setup_report);
                if !setup_report.success {
                    std::process::exit(1);
                }
            }

            match report.verdict {
                nexus_link_core::preflight::PreflightVerdict::Incompatible => {
                    std::process::exit(1);
                }
                _ => Ok(()),
            }
        }
        Commands::Refresh { token } => commands::refresh::execute(token).await,
        Commands::RefreshCmd { cmd_token } => commands::refresh_cmd::execute(cmd_token).await,
        Commands::Status => commands::status::execute().await,
        Commands::Unregister { force } => commands::unregister::execute(force).await,
        Commands::Reset { force } => commands::reset::execute(force).await,
        Commands::Upgrade { force } => commands::upgrade::execute(force).await,
        Commands::Config { action } => match action {
            ConfigAction::Show => commands::config::show().await,
            ConfigAction::Set { key, value } => commands::config::set(key, value).await,
            ConfigAction::Get { key } => commands::config::get(key).await,
            ConfigAction::Path => commands::config::path().await,
        },
        Commands::Agent { action } => match action {
            AgentAction::Start => commands::agent::start().await,
            AgentAction::Stop => commands::agent::stop().await,
            AgentAction::Restart => commands::agent::restart().await,
            AgentAction::Logs { tail } => commands::agent::logs(tail).await,
        },
    }
}
