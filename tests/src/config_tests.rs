use nexus_link_core::config::{
    AgentConfig, ApiConfig, ApiTokens, ComposeConfig, Config, FRESH_INSTALL_REQUIRE_SIGNATURES,
    NodeConfig, RegisteredSigningKeys, ServiceConfig, TokenEntry, registered_require_signatures,
    registered_signing_keys, registration_base,
};
use tempfile::TempDir;

fn make_api_config(base_url: &str) -> ApiConfig {
    ApiConfig {
        base_url: base_url.to_string(),
        database_url: None,
        tokens: ApiTokens {
            telemetry: Some(TokenEntry {
                token: "nxs_node_testtoken".to_string(),
                scope: "read".to_string(),
            }),
            command: None,
        },
        push_interval_secs: None,
    }
}

#[test]
fn test_config_save_and_load() {
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");

    let config = Config {
        node: NodeConfig {
            node_id: "test-node-123".to_string(),
            name: "test-node".to_string(),
            token: "nxs_node_testtoken".to_string(),
            tags: vec!["gpu".to_string(), "aarch64".to_string()],
        },
        api: make_api_config("https://nexus.gatewarden.eu"),
        agent: AgentConfig {
            push_sec: 30,
            poll_sec: 2,
            ..AgentConfig::default()
        },
        service: ServiceConfig::default(),
        compose: ComposeConfig::default(),
    };

    config.save_to(config_path.clone()).unwrap();
    let loaded = Config::load_from(config_path).unwrap();

    assert_eq!(loaded.node.node_id, "test-node-123");
    assert_eq!(loaded.node.name, "test-node");
    assert_eq!(loaded.node.token, "nxs_node_testtoken");
    assert_eq!(loaded.node.tags, vec!["gpu", "aarch64"]);
    assert_eq!(loaded.api.base_url, "https://nexus.gatewarden.eu");
    assert_eq!(loaded.agent.push_sec, 30);
}

#[test]
fn test_config_default_service() {
    let svc = ServiceConfig::default();
    assert_eq!(svc.listen_addr, "127.0.0.1");
    assert_eq!(svc.port, 8443);
}

#[test]
fn test_config_default_agent() {
    let agent = AgentConfig::default();
    assert_eq!(agent.push_sec, 6);
    assert_eq!(agent.poll_sec, 2);
    assert_eq!(agent.heartbeat_sec, 60);
    assert!(agent.models_url.is_none());
    assert!(agent.models_api_key.is_none());
}

#[test]
fn test_config_agent_models_roundtrip() {
    // models_url / models_api_key / heartbeat_sec survive save + load,
    // and a pre-0.21.0 [agent] section without them still loads with defaults.
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");

    let old_toml = r#"
[node]
node_id = "n1"
name    = "spark"
token   = "nxs_node_x"

[api]
base_url = "https://nexus.gatewarden.eu"

[agent]
push_sec = 6
poll_sec = 2
"#;
    std::fs::write(&config_path, old_toml).unwrap();
    let mut loaded = Config::load_from(config_path.clone()).unwrap();
    assert_eq!(loaded.agent.heartbeat_sec, 60);
    assert!(loaded.agent.models_url.is_none());

    loaded.agent.heartbeat_sec = 30;
    loaded.agent.models_url = Some("http://127.0.0.1:4000".to_string());
    loaded.agent.models_api_key = Some("local-key".to_string());
    loaded.save_to(config_path.clone()).unwrap();

    let reloaded = Config::load_from(config_path).unwrap();
    assert_eq!(reloaded.agent.heartbeat_sec, 30);
    assert_eq!(
        reloaded.agent.models_url.as_deref(),
        Some("http://127.0.0.1:4000")
    );
    assert_eq!(reloaded.agent.models_api_key.as_deref(), Some("local-key"));
}

#[test]
fn test_config_default_compose() {
    let compose = ComposeConfig::default();
    assert_eq!(compose.dir.to_str().unwrap(), "/opt/dgx-llm");
    assert!(compose.extra_extensions.contains(&".env".to_string()));
    assert!(
        compose.writable,
        "compose is writable unless configured otherwise"
    );
}

#[test]
fn test_compose_writable_defaults_true_when_missing_and_parses_false() {
    // Existing configs have no `writable` key: they must stay writable.
    let old: ComposeConfig = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(old.writable);
    let ro: ComposeConfig =
        serde_json::from_value(serde_json::json!({ "writable": false })).unwrap();
    assert!(!ro.writable);
}

#[test]
fn test_config_load_missing_file() {
    let result = Config::load_from("/nonexistent/path/config.toml".into());
    assert!(result.is_err());
}

#[test]
fn test_config_save_creates_directory() {
    let tmp = TempDir::new().unwrap();
    let nested_path = tmp.path().join("nested").join("dir").join("config.toml");

    let config = Config {
        node: NodeConfig {
            node_id: "id".to_string(),
            name: "name".to_string(),
            token: "nxs_node_tok".to_string(),
            tags: vec![],
        },
        api: make_api_config("https://example.com"),
        agent: AgentConfig {
            push_sec: 60,
            poll_sec: 2,
            ..AgentConfig::default()
        },
        service: ServiceConfig::default(),
        compose: ComposeConfig::default(),
    };

    config.save_to(nested_path.clone()).unwrap();
    assert!(nested_path.exists());
}

#[test]
fn test_config_roundtrip_with_custom_service() {
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");

    let config = Config {
        node: NodeConfig {
            node_id: "node-1".to_string(),
            name: "spark".to_string(),
            token: "nxs_node_x".to_string(),
            tags: vec![],
        },
        api: make_api_config("https://api.example.com"),
        agent: AgentConfig {
            push_sec: 15,
            poll_sec: 3,
            ..AgentConfig::default()
        },
        service: ServiceConfig {
            listen_addr: "127.0.0.1".to_string(),
            port: 9443,
        },
        compose: ComposeConfig::default(),
    };

    config.save_to(config_path.clone()).unwrap();
    let loaded = Config::load_from(config_path).unwrap();

    assert_eq!(loaded.service.listen_addr, "127.0.0.1");
    assert_eq!(loaded.service.port, 9443);
    assert_eq!(loaded.agent.push_sec, 15);
    assert_eq!(loaded.agent.poll_sec, 3);
}

#[test]
fn test_config_roundtrip_with_custom_compose_dir() {
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");

    let config = Config {
        node: NodeConfig {
            node_id: "node-2".to_string(),
            name: "spark2".to_string(),
            token: "nxs_node_y".to_string(),
            tags: vec![],
        },
        api: ApiConfig {
            base_url: "https://api.example.com".to_string(),
            database_url: None,
            tokens: ApiTokens {
                telemetry: Some(TokenEntry {
                    token: "nxs_node_y".to_string(),
                    scope: "read".to_string(),
                }),
                command: Some(TokenEntry {
                    token: "nxs_cmd_testtoken".to_string(),
                    scope: "read_write".to_string(),
                }),
            },
            push_interval_secs: None,
        },
        agent: AgentConfig::default(),
        service: ServiceConfig::default(),
        compose: ComposeConfig {
            dir: std::path::PathBuf::from("/srv/llm-stack"),
            extra_extensions: vec![".env".into()],
            cmd_token: Some("nxs_cmd_testtoken".to_string()),
            signing_public_key: None,
            signing_public_keys: None,
            require_signatures: false,
            writable: true,
        },
    };

    config.save_to(config_path.clone()).unwrap();
    let loaded = Config::load_from(config_path).unwrap();

    assert_eq!(loaded.compose.dir.to_str().unwrap(), "/srv/llm-stack");
    assert_eq!(loaded.compose.extra_extensions, vec![".env"]);
    assert_eq!(loaded.agent.push_sec, 6); // default
    assert_eq!(loaded.agent.poll_sec, 2); // default
}

#[test]
fn test_config_migration_legacy_push_interval() {
    // Verify that old TOML with api.push_interval_secs is migrated to agent.push_sec
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");

    let legacy_toml = r#"
[node]
node_id = "legacy-node"
name    = "old-spark"
token   = "nxs_node_legacytoken"

[api]
base_url           = "https://nexus.gatewarden.eu"
push_interval_secs = 20

[service]
listen_addr = "0.0.0.0"
port        = 8443
"#;

    std::fs::write(&config_path, legacy_toml).unwrap();
    let loaded = Config::load_from(config_path).unwrap();

    // Migration: push_interval_secs → agent.push_sec
    assert_eq!(loaded.agent.push_sec, 20);
    // Legacy field should be cleared after migration
    assert!(loaded.api.push_interval_secs.is_none());
    // node.token → api.tokens.telemetry
    assert_eq!(
        loaded.api.tokens.telemetry.as_ref().unwrap().token,
        "nxs_node_legacytoken"
    );
}

#[test]
fn test_config_node_token_accessor() {
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");

    let config = Config {
        node: NodeConfig {
            node_id: "n1".to_string(),
            name: "n".to_string(),
            token: "nxs_node_fallback".to_string(),
            tags: vec![],
        },
        api: ApiConfig {
            base_url: "https://nexus.gatewarden.eu".to_string(),
            database_url: None,
            tokens: ApiTokens {
                telemetry: Some(TokenEntry {
                    token: "nxs_node_primary".to_string(),
                    scope: "read".to_string(),
                }),
                command: None,
            },
            push_interval_secs: None,
        },
        agent: AgentConfig::default(),
        service: ServiceConfig::default(),
        compose: ComposeConfig::default(),
    };

    config.save_to(config_path).unwrap();
    // node_token() prefers api.tokens.telemetry
    assert_eq!(config.node_token(), "nxs_node_primary");
}

#[test]
fn test_config_load_uses_effective_path() {
    let _lock = crate::ENV_MUTEX.lock().unwrap();
    // Config::load() should use effective_config_path(), which respects
    // the NEXUS_LINK_CONFIG env var. Point it at a temp file and verify
    // the config loads from there.
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("env-override-config.toml");

    let config = Config {
        node: NodeConfig {
            node_id: "env-test-node".to_string(),
            name: "env-test".to_string(),
            token: "nxs_node_envtest".to_string(),
            tags: vec![],
        },
        api: make_api_config("https://env.example.com"),
        agent: AgentConfig::default(),
        service: ServiceConfig::default(),
        compose: ComposeConfig::default(),
    };
    config.save_to(config_path.clone()).unwrap();

    // SAFETY: test holds ENV_MUTEX
    unsafe { std::env::set_var("NEXUS_LINK_CONFIG", config_path.to_str().unwrap()) };
    let loaded = Config::load().unwrap();
    unsafe { std::env::remove_var("NEXUS_LINK_CONFIG") };

    assert_eq!(loaded.node.node_id, "env-test-node");
    assert_eq!(loaded.api.base_url, "https://env.example.com");
}

#[test]
fn test_private_file_modes_by_directory() {
    use nexus_link_core::config::private_file_modes;
    assert_eq!(
        private_file_modes(std::path::Path::new("/etc/nexus-link")),
        (0o750, 0o640)
    );
    assert_eq!(
        private_file_modes(std::path::Path::new("/home/op/.nexus-link")),
        (0o700, 0o600)
    );
}

#[test]
fn test_parse_group_gid() {
    use nexus_link_core::config::parse_group_gid;
    let group = "root:x:0:\ndocker:x:988:nexus-link\nnexus-link:x:983:\n";
    assert_eq!(parse_group_gid(group, "nexus-link"), Some(983));
    assert_eq!(parse_group_gid(group, "docker"), Some(988));
    assert_eq!(parse_group_gid(group, "nexus"), None);
    assert_eq!(parse_group_gid("broken", "broken"), None);
}

#[cfg(unix)]
#[test]
fn test_user_config_written_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join(".nexus-link");
    let path = dir.join("config.toml");
    // A pre-existing world-readable file is tightened, not kept
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&path, "old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

    nexus_link_core::config::write_private_file(&path, b"secret = 1\n").unwrap();

    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "secret = 1\n");
}

// ---------------------------------------------------------------------------
// Signing keys at registration (ADR-0008)
// ---------------------------------------------------------------------------

fn compose_with_key(key: Option<&str>, keys: Option<&[&str]>) -> ComposeConfig {
    ComposeConfig {
        signing_public_key: key.map(str::to_string),
        signing_public_keys: keys.map(|k| k.iter().map(|s| s.to_string()).collect()),
        ..ComposeConfig::default()
    }
}

fn single(key: &str) -> RegisteredSigningKeys {
    RegisteredSigningKeys {
        signing_public_key: Some(key.to_string()),
        signing_public_keys: None,
        kept_existing: false,
    }
}

#[test]
fn test_register_takes_hub_key_on_fresh_profile() {
    assert_eq!(
        registered_signing_keys(None, Some("HUB"), false),
        single("HUB")
    );
    let empty = compose_with_key(None, None);
    assert_eq!(
        registered_signing_keys(Some(&empty), Some("HUB"), false),
        single("HUB")
    );
}

#[test]
fn test_register_keeps_differing_profile_key() {
    let existing = compose_with_key(Some("PROD"), None);
    let r = registered_signing_keys(Some(&existing), Some("HUB"), false);
    assert_eq!(r.signing_public_key.as_deref(), Some("PROD"));
    assert!(r.kept_existing);

    // --replace-signing-key takes the hub's key
    assert_eq!(
        registered_signing_keys(Some(&existing), Some("HUB"), true),
        single("HUB")
    );
}

#[test]
fn test_register_keeps_matching_rotation_list() {
    let existing = compose_with_key(None, Some(&["NEW", "HUB"]));
    let r = registered_signing_keys(Some(&existing), Some("HUB"), false);
    assert_eq!(
        r.signing_public_keys,
        Some(vec!["NEW".into(), "HUB".into()])
    );
    assert!(!r.kept_existing);
}

#[test]
fn test_register_without_hub_key_keeps_configured_key() {
    let existing = compose_with_key(Some("PROD"), None);
    let r = registered_signing_keys(Some(&existing), None, true);
    assert_eq!(r.signing_public_key.as_deref(), Some("PROD"));
    assert!(!r.kept_existing);
}

#[test]
fn test_signing_public_keys_roundtrip_and_omitted_when_unset() {
    let unset = toml::to_string(&ComposeConfig::default()).unwrap();
    assert!(!unset.contains("signing_public_keys"));
    let set = compose_with_key(None, Some(&["A", "B"]));
    let text = toml::to_string(&set).unwrap();
    let back: ComposeConfig = toml::from_str(&text).unwrap();
    assert_eq!(back.signing_public_keys, Some(vec!["A".into(), "B".into()]));
}

#[test]
fn test_require_signatures_false_when_key_or_section_missing() {
    // Upgrades must not switch existing nodes to enforcement.
    let old: ComposeConfig = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(!old.require_signatures);
    assert!(!ComposeConfig::default().require_signatures);
    let on: ComposeConfig =
        serde_json::from_value(serde_json::json!({ "require_signatures": true })).unwrap();
    assert!(on.require_signatures);
}

#[test]
fn test_register_enforces_signatures_on_fresh_profile_only() {
    assert_eq!(
        registered_require_signatures(None),
        FRESH_INSTALL_REQUIRE_SIGNATURES
    );
    assert!(registered_require_signatures(None));

    // An existing profile keeps its value, including an implicit false.
    let off = ComposeConfig::default();
    assert!(!registered_require_signatures(Some(&off)));
    let on = ComposeConfig {
        require_signatures: true,
        ..ComposeConfig::default()
    };
    assert!(registered_require_signatures(Some(&on)));
}

fn registered_config(agent: AgentConfig, service: ServiceConfig, compose: ComposeConfig) -> Config {
    Config {
        node: NodeConfig {
            node_id: "node-1".to_string(),
            name: "spark".to_string(),
            token: "nxs_node_test".to_string(),
            tags: vec![],
        },
        api: make_api_config("https://nexus.example"),
        agent,
        service,
        compose,
    }
}

#[test]
fn test_registration_base_fresh_profile_uses_defaults() {
    let base = registration_base(None);
    assert_eq!(base.compose.dir, ComposeConfig::default().dir);
    assert!(base.compose.writable);
    assert_eq!(base.agent.push_sec, AgentConfig::default().push_sec);
    assert_eq!(base.service.port, ServiceConfig::default().port);
    assert!(base.kept_non_default.is_empty());
}

#[test]
fn test_registration_base_keeps_local_settings_on_reregister() {
    let existing = registered_config(
        AgentConfig {
            heartbeat_sec: 30,
            models_url: Some("http://127.0.0.1:4000".to_string()),
            ..AgentConfig::default()
        },
        ServiceConfig {
            listen_addr: "0.0.0.0".to_string(),
            port: 9443,
        },
        ComposeConfig {
            dir: "/opt/staging-stack".into(),
            extra_extensions: vec![".env".to_string()],
            writable: false,
            ..ComposeConfig::default()
        },
    );
    let base = registration_base(Some(&existing));

    assert_eq!(base.compose.dir.to_str(), Some("/opt/staging-stack"));
    assert_eq!(base.compose.extra_extensions, vec![".env".to_string()]);
    assert!(
        !base.compose.writable,
        "read-only profile must stay read-only"
    );
    assert_eq!(base.agent.heartbeat_sec, 30);
    assert_eq!(
        base.agent.models_url.as_deref(),
        Some("http://127.0.0.1:4000")
    );
    assert_eq!(base.service.listen_addr, "0.0.0.0");
    assert_eq!(base.service.port, 9443);
    assert_eq!(
        base.kept_non_default,
        vec![
            "agent.heartbeat_sec",
            "agent.models_url",
            "service.listen_addr",
            "service.port",
            "compose.dir",
            "compose.extra_extensions",
            "compose.writable",
        ]
    );
}

#[test]
fn test_registration_base_reports_nothing_for_default_existing_config() {
    let existing = registered_config(
        AgentConfig::default(),
        ServiceConfig::default(),
        ComposeConfig::default(),
    );
    assert!(
        registration_base(Some(&existing))
            .kept_non_default
            .is_empty()
    );
}

#[test]
fn profile_names_are_safe_for_paths_and_units() {
    use nexus_link_core::config::is_valid_profile_name;
    for ok in ["default", "qa", "staging-2", "a_b", "v1.2"] {
        assert!(is_valid_profile_name(ok), "{ok}");
    }
    for bad in ["", ".", "..", "../x", "a/b", "-rf", ".hidden", "a b", "a@b"] {
        assert!(!is_valid_profile_name(bad), "{bad}");
    }
}

#[test]
fn named_profile_is_read_from_config_and_unit_files() {
    use nexus_link_core::config::named_profile_of_file;
    for file in [
        "config.qa.toml",
        "nexus-link-agent@qa.service",
        "nexus-link-service@qa.service",
    ] {
        assert_eq!(named_profile_of_file(file), Some("qa"), "{file}");
    }
    for file in [
        "config.toml",
        "signing_key.pub",
        "nexus-link-agent.service",
        "nexus-link-agent@.service",
        "other@qa.service",
    ] {
        assert_eq!(named_profile_of_file(file), None, "{file}");
    }
}

const REGISTERED_TOML: &str = r#"
[node]
node_id = "rot-node"
name    = "spark"
token   = "nxs_node_nodetoken"

[api]
base_url = "https://nexus.gatewarden.eu"

[api.tokens]
command = { token = "nxs_cmd_oldtoken", scope = "read_write" }

[compose]
cmd_token = "nxs_cmd_oldtoken"
"#;

#[test]
fn test_set_cmd_token_replaces_both_locations() {
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");
    std::fs::write(&config_path, REGISTERED_TOML).unwrap();

    let mut config = Config::load_from(config_path.clone()).unwrap();
    config.set_cmd_token(Some("nxs_cmd_newtoken".to_string()));
    config.save_to(config_path.clone()).unwrap();

    let loaded = Config::load_from(config_path).unwrap();
    assert_eq!(loaded.cmd_token(), Some("nxs_cmd_newtoken"));
    assert_eq!(
        loaded.compose.cmd_token.as_deref(),
        Some("nxs_cmd_newtoken")
    );
    assert_eq!(
        loaded.api.tokens.command.as_ref().unwrap().token,
        "nxs_cmd_newtoken"
    );
}

#[test]
fn test_set_cmd_token_none_disables_channel() {
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");
    std::fs::write(&config_path, REGISTERED_TOML).unwrap();

    let mut config = Config::load_from(config_path.clone()).unwrap();
    config.set_cmd_token(None);
    config.save_to(config_path.clone()).unwrap();

    let loaded = Config::load_from(config_path).unwrap();
    assert_eq!(loaded.cmd_token(), None);
}

#[test]
fn test_rotated_compose_cmd_token_overrides_stale_command_entry() {
    // Releases before 0.21.11 rotated by writing only compose.cmd_token; the
    // stale api.tokens.command entry must not stay the effective token.
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");
    let stale = REGISTERED_TOML.replace(
        "[compose]\ncmd_token = \"nxs_cmd_oldtoken\"",
        "[compose]\ncmd_token = \"nxs_cmd_rotated\"",
    );
    std::fs::write(&config_path, stale).unwrap();

    let loaded = Config::load_from(config_path).unwrap();
    assert_eq!(loaded.cmd_token(), Some("nxs_cmd_rotated"));
}

#[test]
fn test_command_entry_without_legacy_field_is_effective() {
    let tmp = TempDir::new().unwrap();
    let config_path = tmp.path().join("config.toml");
    let only_new = REGISTERED_TOML.replace("[compose]\ncmd_token = \"nxs_cmd_oldtoken\"\n", "");
    std::fs::write(&config_path, only_new).unwrap();

    let loaded = Config::load_from(config_path).unwrap();
    assert_eq!(loaded.cmd_token(), Some("nxs_cmd_oldtoken"));
}

#[test]
fn test_validate_api_url_requires_https_except_loopback() {
    use nexus_link_core::config::validate_api_url;
    for ok in [
        "https://nexus.gatewarden.eu",
        "http://localhost:3000",
        "http://127.0.0.1",
        "http://[::1]:8080/api",
    ] {
        assert!(validate_api_url(ok).is_ok(), "{ok}");
    }
    for bad in [
        "http://nexus.gatewarden.eu",
        "http://localhost.evil.example",
        "http://127.0.0.1.evil.example",
        "ftp://nexus.gatewarden.eu",
        "nexus.gatewarden.eu",
    ] {
        assert!(validate_api_url(bad).is_err(), "{bad}");
    }
}
