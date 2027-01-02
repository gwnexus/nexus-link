//! The HTTP router of nexus-link-service.

use std::sync::Arc;

use axum::{Router, extract::DefaultBodyLimit, middleware as axum_mw};
use tower_http::trace::TraceLayer;

use crate::handlers;
use crate::middleware::auth::require_auth;
use crate::middleware::cmd_auth::require_cmd_auth;
use crate::state::SharedState;

/// Largest accepted request body.
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// All routes under `/api`: `/health` is public, `/commands` needs the node
/// token, `/compose/*` the command token (and signatures for writes).
pub fn router(state: SharedState) -> Router {
    let command_routes = handlers::command_routes().layer(axum_mw::from_fn_with_state(
        Arc::clone(&state),
        require_auth,
    ));

    let compose_routes = handlers::compose_routes().layer(axum_mw::from_fn_with_state(
        Arc::clone(&state),
        require_cmd_auth,
    ));

    Router::new()
        .nest(
            "/api",
            handlers::public_routes()
                .merge(command_routes)
                .merge(compose_routes),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use chrono::Utc;
    use ed25519_dalek::{Signer, SigningKey};
    use nexus_link_core::config::Config;
    use sha2::{Digest, Sha256};
    use tower::ServiceExt;

    const NODE_TOKEN: &str = "nxs_node_testnodetoken0123456789";
    const CMD_TOKEN: &str = "nxs_cmd_testcmdtoken0123456789";

    struct Node {
        app: Router,
        _dir: tempfile::TempDir,
        compose_dir: std::path::PathBuf,
    }

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    /// A node with a temp compose dir; `signatures` sets require_signatures.
    fn node(signatures: bool, cmd_token: bool) -> Node {
        let dir = tempfile::tempdir().unwrap();
        let compose_dir = dir.path().join("stack");
        let cmd = if cmd_token {
            format!(
                "[api.tokens]\ncommand = {{ token = \"{CMD_TOKEN}\", scope = \"read_write\" }}\n"
            )
        } else {
            String::new()
        };
        let toml = format!(
            "[node]\nnode_id = \"n1\"\nname = \"test\"\ntoken = \"{NODE_TOKEN}\"\n\n\
             [api]\nbase_url = \"https://nexus.example\"\n{cmd}\n\
             [compose]\ndir = \"{}\"\nrequire_signatures = {signatures}\nwritable = true\n",
            compose_dir.display()
        );
        let path = dir.path().join("config.toml");
        std::fs::write(&path, toml).unwrap();
        let config = Config::load_from(path).unwrap();
        let mut state = AppState::new(config).unwrap();
        state.signing_pubkeys = vec![key().verifying_key()];
        Node {
            app: router(Arc::new(state)),
            _dir: dir,
            compose_dir,
        }
    }

    async fn status(app: &Router, req: Request<Body>) -> StatusCode {
        app.clone().oneshot(req).await.unwrap().status()
    }

    fn get(path: &str, token: Option<&str>) -> Request<Body> {
        let mut b = Request::builder().method(Method::GET).uri(path);
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        b.body(Body::empty()).unwrap()
    }

    /// A signed `PUT /api/compose/file`. The middleware sees the path without
    /// the `/api` prefix of the nested router, so that is what is signed.
    fn signed_put(
        body: &str,
        ts: chrono::DateTime<Utc>,
        nonce: &str,
        key: &SigningKey,
    ) -> Request<Body> {
        let ts = ts.to_rfc3339();
        let body_hash = hex::encode(Sha256::digest(body.as_bytes()));
        let canonical = format!("PUT\n/compose/file\n{ts}\n{nonce}\n{body_hash}");
        let sig = hex::encode(key.sign(canonical.as_bytes()).to_bytes());
        Request::builder()
            .method(Method::PUT)
            .uri("/api/compose/file")
            .header("authorization", format!("Bearer {CMD_TOKEN}"))
            .header("content-type", "application/json")
            .header("x-nexus-signature", sig)
            .header("x-nexus-timestamp", ts)
            .header("x-nexus-nonce", nonce)
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    const BODY: &str = r#"{"content":"services:\n  web:\n    image: busybox\n"}"#;

    #[tokio::test]
    async fn health_is_public() {
        let n = node(true, true);
        assert_eq!(
            status(&n.app, get("/api/health", None)).await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn compose_routes_need_the_cmd_token() {
        let n = node(true, true);
        for token in [None, Some("nxs_cmd_wrong0123456789"), Some(NODE_TOKEN)] {
            assert_eq!(
                status(&n.app, get("/api/compose/file", token)).await,
                StatusCode::UNAUTHORIZED,
                "{token:?}"
            );
        }
        let ok = status(&n.app, get("/api/compose/file", Some(CMD_TOKEN))).await;
        assert!(
            ok != StatusCode::UNAUTHORIZED && ok != StatusCode::FORBIDDEN,
            "{ok}"
        );
    }

    #[tokio::test]
    async fn compose_routes_closed_without_cmd_token() {
        let n = node(true, false);
        assert_eq!(
            status(&n.app, get("/api/compose/file", Some(CMD_TOKEN))).await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn commands_need_the_node_token() {
        let n = node(true, true);
        let req = |token: &str| {
            Request::builder()
                .method(Method::POST)
                .uri("/api/commands")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"type":"compose_restart","payload":{}}"#))
                .unwrap()
        };
        assert_eq!(
            status(&n.app, req(CMD_TOKEN)).await,
            StatusCode::UNAUTHORIZED
        );
        assert_ne!(
            status(&n.app, req(NODE_TOKEN)).await,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn signed_write_is_accepted_once() {
        let n = node(true, true);
        let now = Utc::now();
        assert_eq!(
            status(&n.app, signed_put(BODY, now, "nonce-1", &key())).await,
            StatusCode::OK
        );
        assert!(n.compose_dir.join("docker-compose.yaml").exists());
        // Same nonce again: replay.
        assert_eq!(
            status(&n.app, signed_put(BODY, now, "nonce-1", &key())).await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn write_without_valid_signature_is_refused() {
        let n = node(true, true);
        let unsigned = Request::builder()
            .method(Method::PUT)
            .uri("/api/compose/file")
            .header("authorization", format!("Bearer {CMD_TOKEN}"))
            .header("content-type", "application/json")
            .body(Body::from(BODY))
            .unwrap();
        assert_eq!(status(&n.app, unsigned).await, StatusCode::FORBIDDEN);

        let other_key = SigningKey::from_bytes(&[9u8; 32]);
        assert_eq!(
            status(&n.app, signed_put(BODY, Utc::now(), "nonce-2", &other_key)).await,
            StatusCode::FORBIDDEN
        );

        let stale = Utc::now() - chrono::Duration::minutes(6);
        assert_eq!(
            status(&n.app, signed_put(BODY, stale, "nonce-3", &key())).await,
            StatusCode::FORBIDDEN
        );
        assert!(!n.compose_dir.join("docker-compose.yaml").exists());
    }

    #[tokio::test]
    async fn unsigned_write_allowed_when_signatures_are_off() {
        let n = node(false, true);
        let unsigned = Request::builder()
            .method(Method::PUT)
            .uri("/api/compose/file")
            .header("authorization", format!("Bearer {CMD_TOKEN}"))
            .header("content-type", "application/json")
            .body(Body::from(BODY))
            .unwrap();
        assert_eq!(status(&n.app, unsigned).await, StatusCode::OK);
    }
}
