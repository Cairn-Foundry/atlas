// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The HTTP API and the WebSockets, as a client meets them.

use std::sync::Mutex;
use std::time::Duration;

use axum::body::Body;
use axum::http::Method;
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_REQUEST_METHOD, AUTHORIZATION,
    CONTENT_TYPE, HOST, ORIGIN,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tower::ServiceExt;

use super::access::{hostname, is_same_secret};
use super::sockets::to_server_event;
use super::*;
use crate::clock::iso;
use crate::contract::{
    AgentStatus, CardAnswerInput, CardKind, CreateAgentInput, MessageKind, RepoInput, StepState, StepUsage,
    ThreadActivity, ToolId, ToolState, ToolView,
};
use crate::orchestrator::{ClaudeResult, ClaudeRun, ClaudeRunner};
use crate::service::Event;
use crate::store::{AgentRecord, ExtraWorkspace, OrchestratorRun, OrchestratorRunKind, StepPatch};
use crate::testing::{Env, TOKEN, git, ids, init_repository, settle};

const HOST_HEADER: &str = "127.0.0.1:4317";

struct Factory {
    env: Env,
    router: Router,
    stop: Arc<Notify>,
    /// Prompts the orchestrator's model was run with.
    runs: Arc<Mutex<Vec<ClaudeRun>>>,
}

fn factory() -> Factory {
    factory_whose_runs_wait_for(None)
}

/// Serves the factory on a free port, as the daemon does.
async fn served(factory: &Factory) -> u16 {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind");
    let port = listener.local_addr().expect("address").port();
    let router = factory.router.clone();
    tokio::spawn(async move { axum::serve(listener, router).await });
    port
}

/// A factory that answers over HTTP, and its address.
pub(crate) async fn served_factory() -> (Env, String) {
    let factory = factory();
    let port = served(&factory).await;
    (factory.env, format!("http://127.0.0.1:{port}"))
}

/// With a gate, a run of the orchestrator only ends once the test lets it go.
fn factory_whose_runs_wait_for(gate: Option<Arc<Semaphore>>) -> Factory {
    let env = Env::new();
    let runs: Arc<Mutex<Vec<ClaudeRun>>> = Arc::default();
    let recorded = Arc::clone(&runs);
    let runner: ClaudeRunner = Arc::new(move |run| {
        recorded.lock().expect("runs").push(run);
        let gate = gate.clone();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.acquire().await.expect("gate").forget();
            }
            Ok(ClaudeResult {
                text: "Agent lancé.".to_owned(),
                session_id: Some("orch-1".to_owned()),
                ..ClaudeResult::default()
            })
        })
    });
    let orchestrator = Orchestrator::new(
        env.store.clone(),
        env.service.clone(),
        runner,
        &env.config,
        env.clock.clock(),
    );
    let stop = Arc::new(Notify::new());
    let router = build_router(ServerDeps {
        store: env.store.clone(),
        service: env.service.clone(),
        orchestrator,
        token: TOKEN.to_owned(),
        stop: Arc::clone(&stop),
        tools: Arc::new(FakeTools),
    });
    Factory {
        env,
        router,
        stop,
        runs,
    }
}

/// Claude Code and gh are set up, glab is signed out, caffeinate is missing.
struct FakeTools;

impl ToolsProbe for FakeTools {
    fn check(&self) -> crate::tools::ToolsFuture {
        Box::pin(async {
            vec![
                ToolView {
                    id: ToolId::Claude,
                    state: ToolState::Ready,
                    detail: Some("2.1.0 (Claude Code)".to_owned()),
                },
                ToolView {
                    id: ToolId::Caffeinate,
                    state: ToolState::Unavailable,
                    detail: None,
                },
                ToolView {
                    id: ToolId::Gh,
                    state: ToolState::Ready,
                    detail: Some("github.com (octocat)".to_owned()),
                },
                ToolView {
                    id: ToolId::Glab,
                    state: ToolState::SignedOut,
                    detail: None,
                },
            ]
        })
    }
}

struct Answer {
    status: StatusCode,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.body))
    }
}

impl Factory {
    async fn request(&self, method: Method, path: &str, host: &str, has_token: bool, body: Option<Value>) -> Answer {
        let mut request = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, host);
        if has_token {
            request = request.header(AUTHORIZATION, format!("Bearer {TOKEN}"));
        }
        let body = match body {
            Some(body) => {
                request = request.header(CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = self
            .router
            .clone()
            .oneshot(request.body(body).expect("request"))
            .await
            .expect("response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        Answer {
            status,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    async fn get(&self, path: &str) -> Answer {
        self.request(Method::GET, path, HOST_HEADER, true, None).await
    }

    async fn post(&self, path: &str, body: Option<Value>) -> Answer {
        self.request(Method::POST, path, HOST_HEADER, true, body).await
    }

    /// What a local program that does not hold the shared secret gets.
    async fn without_token(&self, method: Method, path: &str) -> Answer {
        self.request(method, path, HOST_HEADER, false, Some(json!({}))).await
    }

    async fn rpc(&self, path: &str, method: &str, params: Value) -> Value {
        let answer = self
            .post(
                path,
                Some(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })),
            )
            .await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        answer.json()
    }

    /// The text a tool answered, and whether it is an error the model must read.
    async fn call_tool(&self, path: &str, tool: &str, arguments: Value) -> (String, bool) {
        let answer = self
            .rpc(path, "tools/call", json!({ "name": tool, "arguments": arguments }))
            .await;
        let result = &answer["result"];
        (
            result["content"][0]["text"].as_str().expect("text").to_owned(),
            result["isError"] == true,
        )
    }

    async fn launched(&self) -> AgentRecord {
        self.env.launch_default().await
    }

    fn prompts(&self) -> Vec<String> {
        self.runs
            .lock()
            .expect("runs")
            .iter()
            .map(|run| run.prompt.clone())
            .collect()
    }
}

mod rest_api {
    use super::*;

    #[tokio::test]
    async fn reports_the_usage_of_the_period_asked_for_and_refuses_any_other() {
        let factory = factory();
        let empty = factory.get("/api/usage").await;
        assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
        assert_eq!(empty.json()["since"], Value::Null);
        assert_eq!(empty.json()["days"], json!([]));
        let run = OrchestratorRun {
            kind: OrchestratorRunKind::Chat,
            model: "haiku".to_owned(),
            usage: StepUsage {
                input_tokens: 5,
                ..StepUsage::default()
            },
            turns: 1,
            duration_ms: 500,
        };
        factory.env.store.add_orchestrator_run(&run).expect("run");
        factory.env.clock.advance_minutes(10 * 24 * 60);
        let runs = async |path: &str| {
            let answer = factory.get(path).await;
            assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
            answer.json()["orchestrator"]["runCount"].clone()
        };
        assert_eq!(runs("/api/usage").await, 1);
        assert_eq!(runs("/api/usage?days=7").await, 0);
        assert_eq!(runs("/api/usage?days=30").await, 1);
        assert_eq!(runs("/api/usage?days=90").await, 1);
        for path in ["/api/usage?days=0", "/api/usage?days=8", "/api/usage?days=week"] {
            assert_eq!(factory.get(path).await.status, StatusCode::BAD_REQUEST, "{path}");
        }
    }

    #[tokio::test]
    async fn counts_in_the_usage_report_the_steps_closed_during_the_period() {
        let factory = factory();
        let agent = factory.launched().await;
        let patch = StepPatch {
            state: Some(StepState::Done),
            ended_at: Some(Some(iso(factory.env.store.now()))),
            usage: Some(Some(StepUsage {
                output_tokens: 7,
                ..StepUsage::default()
            })),
            ..StepPatch::default()
        };
        factory.env.store.update_step(&agent.steps[0].id, patch).expect("close");
        let report = factory.get("/api/usage?days=7").await.json();
        assert_eq!(report["totals"]["tokens"]["outputTokens"], 7);
        assert_eq!(report["totals"]["agentCount"], 1);
        assert_eq!(report["topAgents"][0]["id"], agent.id.as_str());
        assert!(report["since"].is_string());
        factory.env.clock.advance_minutes(10 * 24 * 60);
        let later = factory.get("/api/usage?days=7").await.json();
        assert_eq!(later["totals"]["agentCount"], 0);
        assert_eq!(later["topAgents"], json!([]));
    }

    #[tokio::test]
    async fn returns_the_snapshot_of_bricks_agents_and_messages() {
        let factory = factory();
        factory.launched().await;
        let answer = factory.get("/api/state").await;
        assert_eq!(answer.status, StatusCode::OK);
        let body = answer.json();
        let bricks = body["bricks"].as_array().expect("bricks");
        let review = bricks.iter().find(|brick| brick["id"] == "review").expect("review");
        assert_eq!(
            (&review["name"], &review["isDisabled"], &review["maxPasses"]),
            (&json!("Revue"), &json!(false), &json!(null))
        );
        assert!(
            review["description"]
                .as_str()
                .is_some_and(|text| text.starts_with("Un agent neuf"))
        );
        let watch = bricks.iter().find(|brick| brick["id"] == "mr-watch").expect("mr-watch");
        assert_eq!(watch["isWatch"], true);
        // What the board gathers into one loop: a brick and the bricks that fix its passes.
        let ship = bricks.iter().find(|brick| brick["id"] == "ship").expect("ship");
        assert_eq!(
            (&review["fixedBy"], &watch["fixedBy"], &ship["fixedBy"]),
            (&json!(["correction"]), &json!(["address-threads", "ship"]), &json!([]))
        );
        let agent = &body["agents"][0];
        assert_eq!(
            (&agent["ticketRef"], &agent["title"], &agent["status"]),
            (&json!("PROJ-224"), &json!("Relances par e-mail"), &json!("working"))
        );
        assert_eq!(
            (&agent["steps"][0]["brickId"], &agent["steps"][0]["state"]),
            (&json!("qualification"), &json!("current"))
        );
        // The public view holds none of the daemon's bookkeeping.
        assert!(agent["steps"][0].get("output").is_none() && agent.get("stopBlocks").is_none());
        assert_eq!(agent["report"], Value::Null);
        // The launch is told in the channel it opened, not in the main thread.
        assert_eq!(body["messages"], json!([]));
        let channel = &body["channels"][0];
        assert_eq!(
            (&channel["id"], &channel["state"]),
            (&agent["channel"]["id"], &json!("working"))
        );
        let path = format!("/api/channels/{}/thread", channel["id"].as_str().expect("channel"));
        assert_eq!(factory.get(&path).await.json()["messages"][0]["kind"], "launch");
        assert_eq!(body["activities"], json!([]));
        assert_eq!(body["language"], "fr");
    }

    #[tokio::test]
    async fn carries_the_reasoning_effort_of_a_brick_and_of_its_steps() {
        let factory = factory();
        let path = factory.env.home.join("bricks/qualification.yml");
        let source = std::fs::read_to_string(&path).expect("brick");
        std::fs::write(&path, format!("{source}\neffort: xhigh\n")).expect("edit");
        factory.launched().await;
        let body = factory.get("/api/state").await.json();
        let bricks = body["bricks"].as_array().expect("bricks");
        let effort = |id: &str| bricks.iter().find(|brick| brick["id"] == id).expect(id)["effort"].clone();
        assert_eq!((effort("qualification"), effort("plan")), (json!("xhigh"), Value::Null));
        let steps = &body["agents"][0]["steps"];
        assert_eq!(
            (&steps[0]["effort"], &steps[1]["effort"]),
            (&json!("xhigh"), &Value::Null)
        );
    }

    #[tokio::test]
    async fn changes_the_language_of_the_factory_for_a_language_it_speaks() {
        let factory = factory();
        let unknown = factory.post("/api/language", Some(json!({ "language": "de" }))).await;
        assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
        assert_eq!(factory.get("/api/state").await.json()["language"], "fr");

        let changed = factory.post("/api/language", Some(json!({ "language": "en" }))).await;
        assert_eq!(changed.status, StatusCode::NO_CONTENT);
        assert_eq!(factory.get("/api/state").await.json()["language"], "en");
        // The refusals the page shows follow.
        let answer = factory.post("/api/agents/unknown/resume", None).await;
        assert_eq!(answer.json(), json!({ "error": "unknown agent" }));
    }

    #[tokio::test]
    async fn puts_a_brick_out_of_service_and_back_from_the_settings() {
        let factory = factory();
        let is_disabled = |state: Value, id: &str| {
            state["bricks"]
                .as_array()
                .expect("bricks")
                .iter()
                .find(|brick| brick["id"] == id)
                .expect("brick")["isDisabled"]
                .clone()
        };
        // A brick another one in service depends on stays: the master is told why.
        let refused = factory
            .post(
                "/api/bricks/address-threads/enabled",
                Some(json!({ "isEnabled": false })),
            )
            .await;
        assert_eq!(
            (refused.status, refused.json()),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({ "error": "la brique address-threads sert encore, désactivez d'abord mr-watch : mr-watch : fixedBy cite une brique désactivée (address-threads)" })
            )
        );
        let disabled = factory
            .post("/api/bricks/mr-watch/enabled", Some(json!({ "isEnabled": false })))
            .await;
        assert_eq!(disabled.status, StatusCode::NO_CONTENT);
        assert_eq!(is_disabled(factory.get("/api/state").await.json(), "mr-watch"), true);
        let enabled = factory
            .post("/api/bricks/mr-watch/enabled", Some(json!({ "isEnabled": true })))
            .await;
        assert_eq!(enabled.status, StatusCode::NO_CONTENT);
        assert_eq!(is_disabled(factory.get("/api/state").await.json(), "mr-watch"), false);
    }

    #[tokio::test]
    async fn adds_a_brick_the_master_describes_once() {
        let factory = factory();
        let input = json!({ "name": "Vérifier l'accessibilité", "description": "Après l'implémentation: \"écrans\" # modifiés",
            "instructions": "Vérifie:\n  - le contraste\n", "result": "Ce qui bloque", "model": "sonnet", "needsApproval": true });
        let created = factory.post("/api/bricks", Some(input.clone())).await;
        assert_eq!(created.status, StatusCode::NO_CONTENT);
        let state = factory.get("/api/state").await.json();
        let bricks = state["bricks"].as_array().expect("bricks");
        let added = bricks.iter().find(|brick| brick["id"] == "verifier-l-accessibilite");
        assert_eq!(
            added.expect("brick")["description"],
            "Après l'implémentation: \"écrans\" # modifiés"
        );
        let again = factory.post("/api/bricks", Some(input.clone())).await;
        assert_eq!(again.status, StatusCode::UNPROCESSABLE_ENTITY);
        let mut unnamed = input;
        unnamed["name"] = json!("42");
        let refused = factory.post("/api/bricks", Some(unnamed)).await;
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
        let anonymous = factory.without_token(Method::POST, "/api/bricks").await;
        assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn sets_the_cache_ttl_of_a_brick_from_the_settings() {
        let factory = factory();
        let cache_ttl = |state: Value, id: &str| {
            state["bricks"]
                .as_array()
                .expect("bricks")
                .iter()
                .find(|brick| brick["id"] == id)
                .expect("brick")["cacheTtl"]
                .clone()
        };
        let state = factory.get("/api/state").await.json();
        assert_eq!(cache_ttl(state.clone(), "plan"), "5m");
        assert_eq!(cache_ttl(state, "mr-watch"), Value::Null);

        let set = factory
            .post("/api/bricks/plan/cache-ttl", Some(json!({ "cacheTtl": "1h" })))
            .await;
        assert_eq!(set.status, StatusCode::NO_CONTENT);
        assert_eq!(cache_ttl(factory.get("/api/state").await.json(), "plan"), "1h");

        let unknown_value = factory
            .post("/api/bricks/plan/cache-ttl", Some(json!({ "cacheTtl": "30m" })))
            .await;
        assert_eq!(unknown_value.status, StatusCode::BAD_REQUEST);
        for (id, error) in [
            (
                "mr-watch",
                "la brique mr-watch n'ouvre pas de session : elle n'a pas de TTL de cache",
            ),
            ("ghost", "brique inconnue : ghost"),
        ] {
            let refused = factory
                .post(
                    &format!("/api/bricks/{id}/cache-ttl"),
                    Some(json!({ "cacheTtl": "5m" })),
                )
                .await;
            assert_eq!(
                (refused.status, refused.json()),
                (StatusCode::UNPROCESSABLE_ENTITY, json!({ "error": error }))
            );
        }
        let anonymous = factory.without_token(Method::POST, "/api/bricks/plan/cache-ttl").await;
        assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn refuses_requests_that_do_not_target_localhost() {
        let factory = factory();
        for path in ["/api/state", "/api/repos", "/api/notes"] {
            let answer = factory
                .request(Method::GET, path, "evil.example:4317", false, None)
                .await;
            assert_eq!(
                (answer.status, answer.json()),
                (StatusCode::FORBIDDEN, json!({ "error": "hôte refusé" }))
            );
        }
        for host in ["localhost:4317", "[::1]:4317", "127.0.0.1"] {
            assert_eq!(
                factory
                    .request(Method::GET, "/api/health", host, false, None)
                    .await
                    .status,
                StatusCode::OK
            );
        }
    }

    #[tokio::test]
    async fn refuses_what_a_page_of_another_website_sends() {
        let factory = factory();
        let agent = factory.launched().await;
        let from = |origin: &'static str, path: String| {
            let request = axum::http::Request::builder()
                .method(Method::POST)
                .uri(path)
                .header(HOST, HOST_HEADER)
                .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
                .header(ORIGIN, origin);
            // A browser sends such a body across sites without asking: no preflight for plain text.
            let request = request
                .header(CONTENT_TYPE, "text/plain")
                .body(Body::from(r#"{"text":"Lance un agent"}"#))
                .expect("request");
            let router = factory.router.clone();
            async move { router.oneshot(request).await.expect("response").status() }
        };
        for origin in ["https://evil.example", "null"] {
            assert_eq!(from(origin, "/api/messages".to_owned()).await, StatusCode::FORBIDDEN);
            for path in ["/api/orchestrator/runs/r1/stop", "/api/messages/m1/withdraw"] {
                assert_eq!(from(origin, path.to_owned()).await, StatusCode::FORBIDDEN, "{path}");
            }
            assert_eq!(
                from(origin, format!("/api/agents/{}/archive", agent.id)).await,
                StatusCode::FORBIDDEN
            );
        }
        for path in ["/api/repos", "/api/notes"] {
            let read = axum::http::Request::builder()
                .uri(path)
                .header(HOST, HOST_HEADER)
                .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
                .header(ORIGIN, "https://evil.example")
                .body(Body::empty())
                .expect("request");
            let response = factory.router.clone().oneshot(read).await.expect("response");
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        }
        settle().await;
        assert!(factory.prompts().is_empty());
        assert!(factory.env.agent(&agent.id).archived_at.is_none());
        // The page of the desktop shell, on each system and in development, is let through.
        for origin in ["tauri://localhost", "http://tauri.localhost", "http://localhost:5173"] {
            assert_eq!(
                from(origin, "/api/messages".to_owned()).await,
                StatusCode::ACCEPTED,
                "{origin}"
            );
        }
    }

    #[tokio::test]
    async fn answers_nothing_but_its_health_to_a_client_without_the_token() {
        let factory = factory();
        let agent = factory.launched().await;
        let id = &agent.id;
        let guarded = [
            (Method::GET, "/api/state".to_owned()),
            (Method::POST, "/api/agents".to_owned()),
            (Method::POST, "/api/language".to_owned()),
            (Method::GET, format!("/api/agents/{id}/sessions")),
            (Method::POST, format!("/api/agents/{id}/resume")),
            (Method::POST, format!("/api/agents/{id}/close")),
            (Method::POST, format!("/api/agents/{id}/skip-step")),
            (Method::POST, format!("/api/agents/{id}/archive")),
            (Method::POST, format!("/api/agents/{id}/restore")),
            (Method::GET, "/api/archived-workflows".to_owned()),
            (Method::POST, "/api/repos/app/notes".to_owned()),
            (Method::POST, "/api/notes".to_owned()),
            (Method::GET, "/api/notes".to_owned()),
            (Method::POST, "/api/orchestrator/reset".to_owned()),
            (Method::POST, "/api/orchestrator/runs/r1/stop".to_owned()),
            (Method::POST, "/api/messages/m1/withdraw".to_owned()),
            (Method::POST, "/mcp/orchestrator/queue".to_owned()),
            (Method::POST, "/api/messages".to_owned()),
            (Method::GET, "/api/tools".to_owned()),
            (Method::GET, "/api/usage".to_owned()),
            (Method::GET, "/api/repos".to_owned()),
            (Method::GET, "/ws".to_owned()),
            (Method::GET, format!("/ws/terminal/{id}")),
            // The token is read in the address of a socket only, and must be the right one.
            (Method::GET, format!("/api/state?token={TOKEN}")),
            (Method::GET, "/ws?token=guess".to_owned()),
        ];
        for (method, path) in guarded {
            let answer = factory.without_token(method, &path).await;
            assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{path}");
        }
        assert!(factory.env.agent(id).archived_at.is_none());
        assert_eq!(
            factory.without_token(Method::GET, "/api/health").await.status,
            StatusCode::OK
        );
        // No page is served: a browser opened on the daemon finds nothing.
        assert_eq!(factory.get("/").await.status, StatusCode::NOT_FOUND);
        assert_eq!(factory.get("/index.html").await.status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn lets_the_page_of_the_shell_call_it_from_its_own_origin() {
        let factory = factory();
        let send = |method: Method, has_token: bool| {
            let mut request = axum::http::Request::builder()
                .method(method.clone())
                .uri("/api/state")
                .header(HOST, HOST_HEADER)
                .header(ORIGIN, "tauri://localhost");
            if method == Method::OPTIONS {
                request = request
                    .header(ACCESS_CONTROL_REQUEST_METHOD, "GET")
                    .header("access-control-request-headers", "authorization");
            }
            if has_token {
                request = request.header(AUTHORIZATION, format!("Bearer {TOKEN}"));
            }
            let router = factory.router.clone();
            async move {
                let response = router
                    .oneshot(request.body(Body::empty()).expect("request"))
                    .await
                    .expect("response");
                (response.status(), response.headers().clone())
            }
        };
        // A webview asks first, without the token, whether it may send the header that carries it.
        let (status, headers) = send(Method::OPTIONS, false).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(headers[ACCESS_CONTROL_ALLOW_ORIGIN], "tauri://localhost");
        assert_eq!(headers[ACCESS_CONTROL_ALLOW_HEADERS], "authorization, content-type");
        let (status, headers) = send(Method::GET, true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[ACCESS_CONTROL_ALLOW_ORIGIN], "tauri://localhost");
        // A refusal is readable by the page too.
        let (status, headers) = send(Method::GET, false).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(headers[ACCESS_CONTROL_ALLOW_ORIGIN], "tauri://localhost");
    }

    #[tokio::test]
    async fn validates_agent_creation_and_launches_the_agent() {
        let factory = factory();
        let invalid = factory
            .post("/api/agents", Some(json!({ "ticketRef": "", "steps": [] })))
            .await;
        assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
        let issues = invalid.json();
        let paths: Vec<&str> = issues["error"]
            .as_array()
            .expect("issues")
            .iter()
            .filter_map(|issue| issue["path"].as_str())
            .collect();
        assert_eq!(paths, ["ticketRef", "steps"]);
        assert_eq!(factory.post("/api/agents", None).await.status, StatusCode::BAD_REQUEST);

        let unknown = factory
            .post("/api/agents", Some(json!({ "ticketRef": "NOPE-1" })))
            .await;
        assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            unknown.json()["error"]
                .as_str()
                .expect("error")
                .starts_with("aucun projet ne déclare le préfixe NOPE")
        );

        let created = factory
            .post(
                "/api/agents",
                Some(json!({ "ticketRef": "PROJ-9", "repoPath": factory.env.repo_path() })),
            )
            .await;
        assert_eq!(created.status, StatusCode::CREATED);
        assert_eq!(created.json()["ticketRef"], "PROJ-9");
        assert_eq!(factory.env.terminals.count(), 1);
    }

    #[tokio::test]
    async fn lists_the_projects_with_their_remote_and_the_agents_on_the_board() {
        let factory = factory();
        assert_eq!(factory.get("/api/repos").await.json(), json!([]));
        let other = factory.env.home.join("web");
        init_repository(&other);
        git(
            &factory.env.repo,
            &["remote", "add", "origin", "https://user:token@forge.test/team/shop.git"],
        );
        let projects = factory.env.service.projects();
        for (name, path, base_branch) in [
            ("shop", factory.env.repo_path(), Some("main".to_owned())),
            ("web", other.to_string_lossy().into_owned(), None),
        ] {
            let project = RepoInput {
                name: name.to_owned(),
                path,
                base_branch,
                notes: if name == "shop" {
                    vec!["API on api.test".to_owned(), "pnpm only".to_owned()]
                } else {
                    Vec::new()
                },
                ..RepoInput::default()
            };
            projects.add(project).await.expect("project");
        }
        let web = projects.require("web").expect("web");
        let shop = projects.require("shop").expect("shop");
        let agent = factory.launched().await;
        factory
            .env
            .store
            .add_workspace(
                &agent.id,
                &ExtraWorkspace {
                    repo_name: web.name,
                    repo_path: web.path.clone(),
                    worktree_path: "/worktrees/web".to_owned(),
                    branch: agent.branch.clone(),
                    base_branch: "main".to_owned(),
                },
            )
            .expect("workspace");
        let archived = factory
            .env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-2".to_owned(),
                ..factory.env.launch_input()
            })
            .await;
        let path = format!("/api/agents/{}/archive", archived.id);
        assert_eq!(factory.post(&path, None).await.status, StatusCode::NO_CONTENT);

        let listed = factory.get("/api/repos").await;
        assert_eq!(listed.status, StatusCode::OK);
        assert_eq!(
            listed.json(),
            json!([
                {
                    "name": "shop",
                    "path": shop.path,
                    "remoteUrl": "https://forge.test/team/shop.git",
                    "baseBranch": "main",
                    "agentCount": 1,
                    "notes": ["API on api.test", "pnpm only"],
                },
                {
                    "name": "web",
                    "path": web.path,
                    "remoteUrl": null,
                    "baseBranch": null,
                    "agentCount": 1,
                    "notes": [],
                },
            ])
        );

        // A folder gone from the disk leaves its project listed.
        std::fs::remove_dir_all(&other).expect("removed");
        assert_eq!(factory.get("/api/repos").await.json()[1]["name"], "web");
    }

    #[tokio::test]
    async fn keeps_a_note_in_the_memory_of_a_project_when_the_master_accepts_it() {
        let factory = factory();
        let project = RepoInput {
            name: "shop".to_owned(),
            path: factory.env.repo_path(),
            ..RepoInput::default()
        };
        factory.env.service.projects().add(project).await.expect("project");
        let note = json!({ "note": "L'API tourne sur api.test" });
        assert_eq!(
            factory.post("/api/repos/shop/notes", Some(note.clone())).await.status,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            factory.env.service.projects().require("shop").expect("project").notes,
            ["L'API tourne sur api.test"]
        );
        assert_eq!(
            factory.post("/api/repos/ghost/notes", Some(note.clone())).await.status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            factory
                .post("/api/repos/shop/notes", Some(json!({ "note": "a\nb" })))
                .await
                .status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            factory.post("/api/notes", Some(note)).await.status,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            factory.env.service.projects().list_global_notes().expect("notes"),
            ["L'API tourne sur api.test"]
        );
    }

    #[tokio::test]
    async fn lists_the_global_notes_in_the_order_they_were_kept() {
        let factory = factory();
        let empty = factory.get("/api/notes").await;
        assert_eq!((empty.status, empty.json()), (StatusCode::OK, json!([])));
        for note in ["second brain", "always sign off"] {
            let added = factory.post("/api/notes", Some(json!({ "note": note }))).await;
            assert_eq!(added.status, StatusCode::NO_CONTENT);
        }
        assert_eq!(
            factory.get("/api/notes").await.json(),
            json!(["second brain", "always sign off"])
        );
        // The settings only read the memory: nothing rewrites or removes a note over HTTP.
        for method in [Method::PUT, Method::PATCH, Method::DELETE] {
            let answer = factory
                .request(method.clone(), "/api/notes", HOST_HEADER, true, None)
                .await;
            assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED, "{method}");
        }
    }

    #[tokio::test]
    async fn takes_the_decision_of_the_master_on_a_pending_plan_and_says_why_it_refuses_one() {
        let factory = factory();
        let agent = factory.launched().await;
        factory.env.walk_to(&agent.id, "plan").await;
        // The plan reaches the daemon the way an agent sends it: a call of its MCP tool.
        let (reply, is_error) = factory
            .call_tool(
                &format!("/mcp/agent/{}", agent.id),
                "complete_step",
                json!({ "fields": { "goal": "Des relances.", "steps": ["un"], "choices": "none", "notes": "none" } }),
            )
            .await;
        assert!(
            !is_error && reply.starts_with("Plan submitted to the master"),
            "{reply}"
        );
        let path = format!("/api/agents/{}/plan-decision", agent.id);
        let plan = factory.get("/api/state").await.json()["agents"][0]["pendingPlan"].clone();
        assert_eq!(
            (&plan["version"], &plan["fields"][0]["name"]),
            (&json!(1), &json!("goal"))
        );
        let decision = json!({ "stepId": plan["stepId"], "version": 1, "decision": { "type": "approve" } });

        let unsigned = factory.without_token(Method::POST, &path).await;
        assert_eq!(unsigned.status, StatusCode::UNAUTHORIZED);
        let foreign = axum::http::Request::builder()
            .method(Method::POST)
            .uri(&path)
            .header(HOST, HOST_HEADER)
            .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(ORIGIN, "https://evil.example")
            .body(Body::from(decision.to_string()))
            .expect("request");
        let answer = factory.router.clone().oneshot(foreign).await.expect("response");
        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
        // An agent cannot decide on its own plan with the secret of its sessions.
        let by_the_agent = axum::http::Request::builder()
            .method(Method::POST)
            .uri(&path)
            .header(HOST, HOST_HEADER)
            .header(AUTHORIZATION, format!("Bearer {}", agent_token(TOKEN, &agent.id)))
            .body(Body::from(decision.to_string()))
            .expect("request");
        let answer = factory.router.clone().oneshot(by_the_agent).await.expect("response");
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
        let unknown = "/api/agents/ghost/plan-decision";
        assert_eq!(
            factory.post(unknown, Some(decision.clone())).await.status,
            StatusCode::NOT_FOUND
        );
        let unreadable = factory.post(&path, Some(json!({ "version": 1 }))).await;
        assert_eq!(unreadable.status, StatusCode::BAD_REQUEST);
        assert_eq!(factory.env.agent(&agent.id).step_id, "plan");

        assert_eq!(
            factory.post(&path, Some(decision.clone())).await.status,
            StatusCode::NO_CONTENT
        );
        settle().await;
        assert_eq!(factory.env.agent(&agent.id).step_id, "implementation");
        let repeated = factory.post(&path, Some(decision)).await;
        assert_eq!(
            (repeated.status, repeated.json()),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({ "error": "aucun plan de PROJ-224 n'attend de décision" })
            )
        );
    }

    #[tokio::test]
    async fn refuses_to_force_a_step_which_is_not_a_feedback_step() {
        let factory = factory();
        let agent = factory.launched().await;
        assert_eq!(
            factory.post("/api/agents/ghost/skip-step", None).await.status,
            StatusCode::NOT_FOUND
        );
        let refused = factory.post(&format!("/api/agents/{}/skip-step", agent.id), None).await;
        assert_eq!(refused.status, StatusCode::CONFLICT);
        assert_eq!(factory.env.agent(&agent.id).step_id, "qualification");
    }

    #[tokio::test]
    async fn archives_an_agent_which_leaves_the_snapshot() {
        let factory = factory();
        let agent = factory.launched().await;
        assert_eq!(
            factory
                .post(&format!("/api/agents/{}/archive", agent.id), None)
                .await
                .status,
            StatusCode::NO_CONTENT
        );
        assert_eq!(factory.get("/api/state").await.json()["agents"], json!([]));
    }

    #[tokio::test]
    async fn lists_the_archived_workflows_newest_first() {
        let factory = factory();
        assert_eq!(factory.get("/api/archived-workflows").await.json(), json!([]));

        let first = factory.launched().await;
        let second = factory
            .env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-2".to_owned(),
                ..factory.env.launch_input()
            })
            .await;
        let active = factory
            .env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-3".to_owned(),
                ..factory.env.launch_input()
            })
            .await;
        let archived_first_at = iso(factory.env.clock.clock()());
        factory.env.service.archive(&first.id).expect("archive");
        factory.env.clock.advance_minutes(5);
        let archived_second_at = iso(factory.env.clock.clock()());
        factory.env.service.archive(&second.id).expect("archive");

        let listed = factory.get("/api/archived-workflows").await;
        assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
        let entry = |agent: &AgentRecord, archived_at: &str| {
            json!({
                "id": agent.id,
                "ticketRef": agent.ticket_ref,
                "title": agent.title,
                "repoName": agent.repo_name,
                "branch": agent.branch,
                "archivedAt": archived_at,
            })
        };
        assert_eq!(
            listed.json(),
            json!([entry(&second, &archived_second_at), entry(&first, &archived_first_at)])
        );
        assert!(!listed.body.contains(&active.id));
        assert_eq!(
            factory
                .without_token(Method::GET, "/api/archived-workflows")
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn restores_an_archived_agent_onto_the_board() {
        let factory = factory();
        let agent = factory.launched().await;
        let restore = format!("/api/agents/{}/restore", agent.id);
        assert_eq!(factory.post(&restore, None).await.status, StatusCode::CONFLICT);

        factory.env.service.archive(&agent.id).expect("archive");
        assert_eq!(factory.get("/api/state").await.json()["agents"], json!([]));
        assert_eq!(factory.post(&restore, None).await.status, StatusCode::NO_CONTENT);

        let agents = factory.get("/api/state").await.json()["agents"].clone();
        assert_eq!(agents[0]["id"], json!(agent.id));
        assert_eq!(factory.get("/api/archived-workflows").await.json(), json!([]));
        assert_eq!(factory.post(&restore, None).await.status, StatusCode::CONFLICT);
        assert_eq!(
            factory.post("/api/agents/ghost/restore", None).await.status,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn resumes_and_closes_sessions_with_404_and_409_on_misuse() {
        let factory = factory();
        let agent = factory.launched().await;
        let path = |action: &str| format!("/api/agents/{}/{action}", agent.id);
        assert_eq!(
            factory.post("/api/agents/ghost/resume", None).await.status,
            StatusCode::NOT_FOUND
        );
        let busy = factory.post(&path("resume"), None).await;
        assert_eq!(
            (busy.status, busy.json()),
            (
                StatusCode::CONFLICT,
                json!({ "error": "l'agent PROJ-224 a déjà une session ouverte" })
            )
        );
        assert_eq!(factory.post(&path("close"), None).await.status, StatusCode::NO_CONTENT);
        assert_eq!(factory.post(&path("resume"), None).await.status, StatusCode::NO_CONTENT);
        assert_eq!(factory.env.terminals.count(), 2);

        let sessions = factory.get(&path("sessions")).await.json();
        assert_eq!(
            (&sessions[0]["agentId"], &sessions[0]["group"], &sessions[0]["stepId"]),
            (&json!(agent.id), &json!("cadrage"), &json!("qualification"))
        );
        assert_eq!(
            factory.get("/api/agents/ghost/sessions").await.status,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn sends_chat_messages_to_the_orchestrator_and_answers_broadcasts_without_it() {
        let factory = factory();
        let agent = factory.launched().await;
        let chat = json!({ "text": "  Où en est PROJ-224 ?  ", "mentions": [agent.id] });
        assert_eq!(
            factory.post("/api/messages", Some(chat)).await.status,
            StatusCode::ACCEPTED
        );
        settle().await;
        assert!(factory.prompts()[0].starts_with("Où en est PROJ-224 ?\n\nAgents mentioned:\n- PROJ-224"));
        assert_eq!(factory.env.last_message().text, "Agent lancé.");

        let broadcast = json!({ "text": "Ne poussez rien.", "broadcast": true });
        assert_eq!(
            factory.post("/api/messages", Some(broadcast)).await.status,
            StatusCode::ACCEPTED
        );
        settle().await;
        assert_eq!(factory.env.last_message().text, "Message diffusé à 1 agent.");
        assert_eq!(factory.env.last_message().kind, MessageKind::Broadcast);
        assert_eq!(factory.prompts().len(), 1);
        assert_eq!(
            factory.post("/api/messages", Some(json!({ "text": " " }))).await.status,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn snapshot_carries_the_queued_messages() {
        let gate = Arc::new(Semaphore::new(0));
        let factory = factory_whose_runs_wait_for(Some(Arc::clone(&gate)));
        for text in ["un", "deux"] {
            factory.post("/api/messages", Some(json!({ "text": text }))).await;
        }
        settle().await;
        let second = factory.env.last_message();
        assert_eq!(second.text, "deux");
        assert_eq!(
            factory.get("/api/state").await.json()["activities"][0]["queuedMessageIds"],
            json!([second.id])
        );
        gate.add_permits(2);
        settle().await;
        assert_eq!(factory.get("/api/state").await.json()["activities"], json!([]));
    }

    #[tokio::test]
    async fn a_broadcast_message_is_never_queued() {
        let gate = Arc::new(Semaphore::new(0));
        let factory = factory_whose_runs_wait_for(Some(gate));
        factory.launched().await;
        factory.post("/api/messages", Some(json!({ "text": "un" }))).await;
        let broadcast = json!({ "text": "Ne poussez rien.", "broadcast": true });
        factory.post("/api/messages", Some(broadcast)).await;
        settle().await;
        assert_eq!(factory.env.last_message().text, "Message diffusé à 1 agent.");
        assert_eq!(
            factory.get("/api/state").await.json()["activities"][0]["queuedMessageIds"],
            json!([])
        );
    }

    #[tokio::test]
    async fn gives_the_orchestrator_the_projects_a_message_mentions() {
        let factory = factory();
        let project = RepoInput {
            name: "shop".into(),
            path: factory.env.repo_path(),
            ..RepoInput::default()
        };
        let declared = factory.env.service.projects().add(project).await.expect("project");
        let chat = json!({ "text": "Regarde @shop", "projects": ["shop"] });
        assert_eq!(
            factory.post("/api/messages", Some(chat)).await.status,
            StatusCode::ACCEPTED
        );
        settle().await;
        assert_eq!(
            factory.prompts(),
            [format!(
                "Regarde @shop\n\nProjects mentioned:\n- shop: {}, no ticket prefix",
                declared.path
            )]
        );
        let unnamed = json!({ "text": "Bonjour", "projects": [""] });
        assert_eq!(
            factory.post("/api/messages", Some(unnamed)).await.status,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn sends_to_the_orchestrator_a_broadcast_no_active_agent_would_receive() {
        let factory = factory();
        let broadcast = json!({ "text": "Oui, lance-le.", "broadcast": true });
        assert_eq!(
            factory.post("/api/messages", Some(broadcast)).await.status,
            StatusCode::ACCEPTED
        );
        settle().await;
        let texts: Vec<String> = factory.env.messages().into_iter().map(|message| message.text).collect();
        assert_eq!(
            texts,
            [
                "Oui, lance-le.",
                "Aucun agent actif à qui diffuser : le message part à l'orchestrateur.",
                "Agent lancé."
            ]
        );
        assert_eq!(factory.prompts(), ["Oui, lance-le."]);
    }

    #[tokio::test]
    async fn stops_the_current_request_and_withdraws_a_waiting_one_each_only_in_time() {
        let factory = factory_whose_runs_wait_for(Some(Arc::new(Semaphore::new(0))));
        for text in ["un", "deux"] {
            factory.post("/api/messages", Some(json!({ "text": text }))).await;
            settle().await;
        }
        let state = factory.get("/api/state").await.json();
        let activity = &state["activities"][0];
        assert_eq!(activity["channelId"], Value::Null);
        let run_id = activity["stoppableRunId"].as_str().expect("run").to_owned();
        let waiting = activity["queuedMessageIds"][0].as_str().expect("waiting").to_owned();
        let withdraw = format!("/api/messages/{waiting}/withdraw");
        assert_eq!(factory.post(&withdraw, None).await.status, StatusCode::NO_CONTENT);
        assert_eq!(factory.post(&withdraw, None).await.status, StatusCode::CONFLICT);

        // What the queued run does through its own route is told; a validation's calls are not.
        let warning = json!({ "text": "Attention." });
        factory
            .call_tool("/mcp/orchestrator/queue", "notify_master", warning)
            .await;
        let channel = json!({ "title": "Panier" });
        factory.call_tool("/mcp/orchestrator", "create_channel", channel).await;
        let stop = format!("/api/orchestrator/runs/{run_id}/stop");
        assert_eq!(factory.post(&stop, None).await.status, StatusCode::NO_CONTENT);
        settle().await;
        assert_eq!(
            factory.post(&stop, None).await.json(),
            json!({ "error": "cette requête est déjà terminée" })
        );

        assert_eq!(
            factory.env.last_message().text,
            "Déjà fait avant l'arrêt :\n\n- Avertissement posté dans le fil"
        );
        let state = factory.get("/api/state").await.json();
        assert_eq!(state["activities"], json!([]));
        assert_eq!(factory.prompts(), ["un"]);
    }

    #[tokio::test]
    async fn shows_a_generated_content_to_copy_and_refuses_an_empty_one() {
        let factory = factory_whose_runs_wait_for(None);
        let show = |body: &str| {
            let card = json!({ "kind": "content", "title": "Mail", "body": body, "language": "text" });
            factory.call_tool("/mcp/orchestrator", "show_card", card)
        };
        show("  ").await;
        assert!(factory.env.store.open_cards().expect("cards").is_empty());
        show("Bonjour,\nTout est prêt.").await;
        let cards = factory.env.store.open_cards().expect("cards");
        let [card] = cards.as_slice() else {
            panic!("one card: {cards:?}")
        };
        assert_eq!(card.kind, CardKind::Content);
        assert_eq!(card.content.body.as_deref(), Some("Bonjour,\nTout est prêt."));
        assert_eq!(card.content.language.as_deref(), Some("text"));
    }

    #[tokio::test]
    async fn finishes_a_tool_call_whose_connection_is_cut_by_the_stop_of_its_run() {
        let factory = factory_whose_runs_wait_for(Some(Arc::new(Semaphore::new(0))));
        factory.post("/api/messages", Some(json!({ "text": "un" }))).await;
        settle().await;
        let launch = json!({
            "ticketRef": "PROJ-12", "repoPath": factory.env.repo_path(),
            "steps": ["qualification", "implementation"], "reason": "Demandé.",
            "branchType": "fix", "branchName": "export total",
        });
        let call = factory.call_tool("/mcp/orchestrator/queue", "launch_agent", launch);
        // Polled once, then dropped, as hyper does with the handler of a connection that closes.
        let early = tokio::time::timeout(Duration::ZERO, call).await;
        assert!(early.is_err(), "{early:?}");
        for _ in 0..500 {
            if !factory.env.store.list_agents(false).expect("agents").is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the launch was cut halfway");
    }

    #[tokio::test]
    async fn refuses_the_tools_of_the_queued_route_once_no_run_holds_it() {
        let factory = factory();
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "notify_master", "arguments": { "text": "Attention." } },
        });
        let answer = factory.post("/mcp/orchestrator/queue", Some(call)).await;
        assert_eq!(answer.status, StatusCode::CONFLICT);
        assert!(factory.env.messages().is_empty());
    }

    #[tokio::test]
    async fn tells_the_clients_the_stoppable_run_and_the_withdrawn_messages() {
        let env = Env::new();
        let told = |event: Event| {
            let event = to_server_event(event, &env.service).expect("event").expect("told");
            serde_json::to_value(event).expect("json")
        };
        let activity = |stoppable_run_id: Option<&str>| ThreadActivity {
            is_busy: true,
            stoppable_run_id: stoppable_run_id.map(str::to_owned),
            ..ThreadActivity::default()
        };
        for run_id in [Some("r1"), None] {
            assert_eq!(
                told(Event::Activity(activity(run_id))),
                json!({ "type": "activity", "activity": {
                    "channelId": null, "isBusy": true, "queuedMessageIds": [], "stoppableRunId": run_id,
                } })
            );
        }
        assert_eq!(
            told(Event::Withdrawn(vec!["m1".to_owned()])),
            json!({ "type": "messagesRemoved", "messageIds": ["m1"] })
        );
    }

    #[tokio::test]
    async fn empties_the_thread_of_the_snapshot_on_a_reset() {
        let factory = factory();
        factory.post("/api/messages", Some(json!({ "text": "Bonjour" }))).await;
        settle().await;
        factory.env.clock.advance_minutes(1);
        assert_eq!(
            factory.post("/api/orchestrator/reset", None).await.status,
            StatusCode::NO_CONTENT
        );
        assert_eq!(factory.get("/api/state").await.json()["messages"], json!([]));
    }
}

mod daemon_lifecycle {
    use super::*;

    #[tokio::test]
    async fn names_itself_on_the_health_endpoint() {
        let answer = factory().get("/api/health").await;
        assert_eq!(answer.json(), json!({ "name": "atlas", "version": DAEMON_VERSION }));
    }

    #[tokio::test]
    async fn tells_the_state_of_the_tools_it_relies_on() {
        let answer = factory().get("/api/tools").await;
        assert_eq!(
            answer.json(),
            json!([
                { "id": "claude", "state": "ready", "detail": "2.1.0 (Claude Code)" },
                { "id": "caffeinate", "state": "unavailable", "detail": null },
                { "id": "gh", "state": "ready", "detail": "github.com (octocat)" },
                { "id": "glab", "state": "signed-out", "detail": null },
            ])
        );
    }

    #[tokio::test]
    async fn stops_only_for_a_client_that_holds_the_token() {
        let factory = factory();
        let stopped = Arc::clone(&factory.stop);
        let waiting = tokio::spawn(async move { stopped.notified().await });
        assert_eq!(
            factory.without_token(Method::POST, "/api/daemon/stop").await.status,
            StatusCode::UNAUTHORIZED
        );
        settle().await;
        assert!(!waiting.is_finished());
        assert_eq!(
            factory.post("/api/daemon/stop", None).await.status,
            StatusCode::ACCEPTED
        );
        waiting.await.expect("stop requested");
    }

    #[tokio::test]
    async fn ignores_the_hooks_and_tools_of_a_session_atlas_closed() {
        let factory = factory();
        let agent = factory.launched().await;
        let live = agent.live_session_id.clone().expect("session");
        let send = |path: String, session: &str, body: Value| {
            let request = axum::http::Request::builder()
                .method(Method::POST)
                .uri(path)
                .header(HOST, HOST_HEADER)
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
                .header("x-atlas-agent", agent.id.clone())
                .header("x-atlas-session", session.to_owned());
            let router = factory.router.clone();
            async move {
                let response = router
                    .oneshot(request.body(Body::from(body.to_string())).expect("request"))
                    .await
                    .expect("response");
                let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("body");
                serde_json::from_slice::<Value>(&bytes).expect("json")
            }
        };
        assert_eq!(
            send("/hooks/stop".to_owned(), "closed", json!({})).await,
            json!({ "output": null })
        );
        assert!(!send("/hooks/stop".to_owned(), &live, json!({})).await["output"].is_null());
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "next_step", "arguments": {} } });
        let stale = send(
            format!("/mcp/agent/{}?session=closed", agent.id),
            "closed",
            call.clone(),
        )
        .await;
        assert_eq!(stale["result"]["isError"], true);
        assert!(
            stale["result"]["content"][0]["text"]
                .as_str()
                .expect("text")
                .starts_with("Atlas closed this session")
        );
        let current = send(format!("/mcp/agent/{}?session={live}", agent.id), &live, call).await;
        assert_ne!(current["result"]["isError"], true);
    }

    #[tokio::test]
    async fn lets_an_agent_reach_its_own_routes_and_nothing_else() {
        let factory = factory();
        let agent = factory.launched().await;
        let other = factory
            .env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-225".to_owned(),
                ..factory.env.launch_input()
            })
            .await;
        let send = |path: String, agent_header: Option<String>, secret: String| {
            let mut request = axum::http::Request::builder()
                .method(Method::POST)
                .uri(path)
                .header(HOST, HOST_HEADER)
                .header(CONTENT_TYPE, "application/json")
                .header(AUTHORIZATION, format!("Bearer {secret}"));
            if let Some(agent_id) = agent_header {
                request = request.header("x-atlas-agent", agent_id);
            }
            let router = factory.router.clone();
            let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string();
            async move {
                router
                    .oneshot(request.body(Body::from(ping)).expect("request"))
                    .await
                    .expect("response")
                    .status()
            }
        };
        let secret = crate::server::agent_token(TOKEN, &agent.id);
        assert_eq!(
            send(format!("/mcp/agent/{}", agent.id), None, secret.clone()).await,
            StatusCode::OK
        );
        assert_eq!(
            send("/hooks/notification".to_owned(), Some(agent.id.clone()), secret.clone()).await,
            StatusCode::OK
        );
        assert_eq!(
            send(format!("/mcp/agent/{}", other.id), None, secret.clone()).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send("/hooks/notification".to_owned(), Some(other.id.clone()), secret.clone()).await,
            StatusCode::UNAUTHORIZED
        );
        for path in ["/mcp/orchestrator", "/api/daemon/stop", "/api/messages"] {
            assert_eq!(
                send(path.to_owned(), None, secret.clone()).await,
                StatusCode::UNAUTHORIZED,
                "{path}"
            );
        }
    }
}

mod the_limited_secret_of_the_orchestrator {
    use super::*;

    async fn send(factory: &Factory, path: &str, headers: &[(&str, &str)], body: Value) -> (StatusCode, Value) {
        let secret = orchestrator_token(TOKEN);
        let mut request = axum::http::Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(HOST, HOST_HEADER)
            .header(CONTENT_TYPE, "application/json")
            .header(AUTHORIZATION, format!("Bearer {secret}"));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = factory
            .router
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).expect("request"))
            .await
            .expect("response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn opens_its_tools_and_none_of_the_routes_of_the_master() {
        let factory = factory();
        let agent = factory.launched().await;
        let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        assert_eq!(
            send(&factory, "/mcp/orchestrator", &[], ping.clone()).await.0,
            StatusCode::OK
        );
        let agent_route = format!("/mcp/agent/{}", agent.id);
        for path in [
            "/api/settings",
            "/api/cards/x/answer",
            "/api/messages",
            "/api/channels",
            &agent_route,
        ] {
            assert_eq!(
                send(&factory, path, &[], ping.clone()).await.0,
                StatusCode::UNAUTHORIZED,
                "{path}"
            );
        }
        // Nor does it speak for an agent.
        let headers = [("x-atlas-thread", "main"), ("x-atlas-agent", agent.id.as_str())];
        assert_eq!(
            send(&factory, "/hooks/pre-tool-use", &headers, json!({})).await.0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn holds_a_sensitive_action_until_the_master_decides() {
        let factory = factory();
        let main = [("x-atlas-thread", "main")];
        let call = |command: &str| json!({ "tool_name": "Bash", "tool_input": { "command": command }, "cwd": "/work" });
        let (status, answer) = send(&factory, "/hooks/pre-tool-use", &main, call("ls")).await;
        assert_eq!((status, answer), (StatusCode::OK, json!({ "output": null })));

        for (input, is_allowed) in [(CardAnswerInput::Approve, true), (CardAnswerInput::Refuse, false)] {
            let service = factory.env.service.clone();
            let store = factory.env.store.clone();
            let decide = async move {
                settle().await;
                let card = store.open_cards().expect("cards").remove(0);
                assert_eq!(card.content.command.as_deref(), Some("gh pr merge 4"));
                service.answer_card(&card.id, input).await.expect("answer");
            };
            let held = send(&factory, "/hooks/pre-tool-use", &main, call("gh pr merge 4"));
            let ((_, answer), ()) = tokio::join!(held, decide);
            let decision = &answer["output"]["hookSpecificOutput"]["permissionDecision"];
            assert_eq!(answer["output"].is_null(), is_allowed, "{answer}");
            assert_eq!(decision == "deny", !is_allowed, "{answer}");
        }
    }
}

mod channels_over_http {
    use super::*;

    #[tokio::test]
    async fn opens_reads_archives_and_deletes_a_channel() {
        let factory = factory();
        let body = json!({ "title": "Panier" });
        let opened = factory.post("/api/channels", Some(body)).await;
        assert_eq!(opened.status, StatusCode::CREATED, "{}", opened.body);
        let id = opened.json()["id"].as_str().expect("id").to_owned();
        let message = json!({ "text": "Bonjour", "channelId": id });
        assert_eq!(
            factory.post("/api/messages", Some(message)).await.status,
            StatusCode::ACCEPTED
        );
        settle().await;
        let thread = factory.get(&format!("/api/channels/{id}/thread")).await.json();
        assert_eq!(thread["messages"][0]["text"], "Bonjour");
        assert_eq!(thread["messages"][1]["text"], "Agent lancé.");
        assert_eq!(factory.get("/api/threads/main").await.json()["messages"], json!([]));

        let archived = factory.post(&format!("/api/channels/{id}/archive"), None).await;
        assert_eq!(archived.status, StatusCode::NO_CONTENT, "{}", archived.body);
        assert_eq!(factory.get("/api/archived-channels").await.json()[0]["id"], id.as_str());
        assert_eq!(factory.get("/api/state").await.json()["archivedChannelCount"], 1);

        let deleted = factory
            .request(Method::DELETE, &format!("/api/channels/{id}"), HOST_HEADER, true, None)
            .await;
        assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.body);
        let gone = factory.get(&format!("/api/channels/{id}/thread")).await;
        assert_eq!(gone.status, StatusCode::NOT_FOUND);
    }
}

mod hooks_endpoint {
    use super::*;

    #[tokio::test]
    async fn requires_the_token_and_a_known_agent() {
        let factory = factory();
        let agent = factory.launched().await;
        let hook = |event: &'static str, agent_id: Option<String>, has_token: bool| {
            let mut request = axum::http::Request::builder()
                .method(Method::POST)
                .uri(format!("/hooks/{event}"))
                .header(HOST, HOST_HEADER);
            if has_token {
                request = request.header(AUTHORIZATION, format!("Bearer {TOKEN}"));
            }
            if let Some(agent_id) = agent_id {
                request = request.header("x-atlas-agent", agent_id);
            }
            let router = factory.router.clone();
            async move {
                let response = router
                    .oneshot(request.body(Body::from("{\"prompt\":\"réponse\"}")).expect("request"))
                    .await
                    .expect("response");
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("body");
                (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
            }
        };
        assert_eq!(
            hook("stop", Some(agent.id.clone()), false).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            hook("stop", Some("ghost".to_owned()), true).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(hook("stop", None, true).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(
            hook("unknown", Some(agent.id.clone()), true).await.0,
            StatusCode::BAD_REQUEST
        );

        let (status, stop) = hook("stop", Some(agent.id.clone()), true).await;
        assert_eq!((status, &stop["output"]["decision"]), (StatusCode::OK, &json!("block")));
        let (_, start) = hook("session-start", Some(agent.id.clone()), true).await;
        assert_eq!(start["output"]["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert!(
            start["output"]["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .expect("context")
                .contains("PROJ-224")
        );
        assert_eq!(
            hook("post-tool-use", Some(agent.id.clone()), true).await.1,
            json!({ "output": null })
        );
        assert_eq!(
            hook("notification", Some(agent.id.clone()), true).await.1,
            json!({ "output": null })
        );

        factory.env.service.ask_user(&agent.id, "Question").expect("ask");
        assert_eq!(
            hook("user-prompt-submit", Some(agent.id.clone()), true).await.1,
            json!({ "output": null })
        );
        assert_eq!(factory.env.agent(&agent.id).status, AgentStatus::Working);
    }
}

mod mcp_servers {
    use super::*;

    #[tokio::test]
    async fn serves_the_workflow_tools_to_the_agent_bound_by_url() {
        let factory = factory();
        let agent = factory.launched().await;
        let path = format!("/mcp/agent/{}", agent.id);
        let initialized =
            factory.rpc(&path, "initialize", json!({ "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "claude", "version": "2" } })).await;
        assert_eq!(initialized["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(
            initialized["result"]["serverInfo"],
            json!({ "name": "atlas", "version": DAEMON_VERSION })
        );
        assert_eq!(
            initialized["result"]["capabilities"],
            json!({ "tools": { "listChanged": true } })
        );

        let listed = factory.rpc(&path, "tools/list", json!({})).await;
        let names: Vec<&str> = listed["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|tool| tool["name"].as_str().expect("name"))
            .collect();
        assert_eq!(
            names,
            [
                "next_step",
                "complete_step",
                "work_on_branch",
                "request_repo",
                "propose_note",
                "ask_user",
                "record_decision",
                "propose_task",
                "reply_to_thread",
                "show_report",
                "add_capture",
                "block"
            ]
        );

        let (brief, is_error) = factory.call_tool(&path, "next_step", json!({})).await;
        assert!(brief.starts_with("Step: Qualification") && !is_error);
        let (refused, is_error) = factory
            .call_tool(&path, "complete_step", json!({ "fields": { "need": "x" } }))
            .await;
        assert!(refused.starts_with("champs manquants dans fields : ticket") && is_error);
        let (invalid, is_error) = factory.call_tool(&path, "block", json!({})).await;
        assert!(invalid.starts_with("Invalid arguments for tool block") && is_error);
        let (unknown, is_error) = factory.call_tool(&path, "launch_agent", json!({})).await;
        assert_eq!(
            (unknown.as_str(), is_error),
            ("MCP error -32602: Tool launch_agent not found", true)
        );

        // Without a body, the call gets past the arguments and only misses the thread.
        let (silent, _) = factory
            .call_tool(&path, "reply_to_thread", json!({ "threadId": "ghost" }))
            .await;
        assert!(silent.starts_with("thread inconnu : ghost"), "{silent}");
        let (empty, is_error) = factory
            .call_tool(&path, "reply_to_thread", json!({ "threadId": "ghost", "body": "" }))
            .await;
        assert!(empty.starts_with("body : texte vide") && is_error, "{empty}");

        let (asked, _) = factory
            .call_tool(&path, "ask_user", json!({ "question": "Quel délai ?" }))
            .await;
        assert!(asked.starts_with("The master sees your question on a card"));
        assert_eq!(factory.env.agent(&agent.id).status, AgentStatus::Waiting);
    }

    #[tokio::test]
    async fn speaks_json_rpc_notifications_batches_and_unknown_methods() {
        let factory = factory();
        let path = "/mcp/orchestrator";
        let notification = factory
            .post(
                path,
                Some(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
            )
            .await;
        assert_eq!(
            (notification.status, notification.body.as_str()),
            (StatusCode::ACCEPTED, "")
        );
        assert_eq!(
            factory.rpc(path, "ping", json!({})).await,
            json!({ "jsonrpc": "2.0", "id": 1, "result": {} })
        );
        let unknown = factory.rpc(path, "resources/list", json!({})).await;
        assert_eq!(unknown["error"]["code"], -32601);

        let batch = json!([
            { "jsonrpc": "2.0", "id": "a", "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/initialized" },
            { "jsonrpc": "2.0", "id": "b", "method": "tools/list" }
        ]);
        let answers = factory.post(path, Some(batch)).await.json();
        let ids: Vec<&str> = answers
            .as_array()
            .expect("batch")
            .iter()
            .map(|answer| answer["id"].as_str().expect("id"))
            .collect();
        assert_eq!(ids, ["a", "b"]);

        let request = axum::http::Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(HOST, HOST_HEADER);
        let request = request
            .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::from("not json"))
            .expect("request");
        assert_eq!(
            factory
                .router
                .clone()
                .oneshot(request)
                .await
                .expect("response")
                .status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn keeps_other_local_programs_out() {
        let factory = factory();
        let agent = factory.launched().await;
        let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        assert_eq!(
            factory.without_token(Method::POST, "/mcp/orchestrator").await.status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            factory
                .without_token(Method::POST, &format!("/mcp/agent/{}", agent.id))
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            factory.post("/mcp/agent/ghost", Some(ping)).await.status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            factory.get("/mcp/orchestrator").await.status,
            StatusCode::METHOD_NOT_ALLOWED
        );
        let delete = factory
            .request(
                Method::DELETE,
                &format!("/mcp/agent/{}", agent.id),
                HOST_HEADER,
                true,
                None,
            )
            .await;
        assert_eq!(delete.status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn lets_the_orchestrator_compose_follow_and_change_a_workflow_in_a_few_short_lines() {
        let factory = factory();
        let path = "/mcp/orchestrator";
        let (none, _) = factory.call_tool(path, "list_agents", json!({})).await;
        assert_eq!(none, "No agent.");

        let project = json!({ "name": "shop", "path": factory.env.repo_path(), "ticketPrefixes": ["proj"] });
        let (added, is_error) = factory.call_tool(path, "add_repo", project).await;
        assert!(!is_error, "{added}");
        assert_eq!(
            serde_json::from_str::<Value>(&added).expect("json")["ticketPrefixes"],
            json!(["PROJ"])
        );

        let mut launch = json!({ "ticketRef": "PROJ-7", "title": "Corriger l'export", "steps": ["qualification", "implementation", "tests"], "reason": "Petit correctif." });
        // A new branch is named by who launches, in English: its title is in the language of the master.
        for name in [None, Some("corrigé l'export")] {
            launch["branchType"] = json!("fix");
            launch["branchName"] = json!(name);
            let (refused, is_error) = factory.call_tool(path, "launch_agent", launch.clone()).await;
            assert!(is_error && refused.contains("branchName"), "{refused}");
        }
        launch["branchName"] = json!("fix export");
        let (launched, is_error) = factory.call_tool(path, "launch_agent", launch).await;
        assert!(!is_error, "{launched}");
        let agent = factory.env.store.list_agents(false).expect("agents").remove(0);
        assert_eq!(agent.branch, "fix/PROJ-7/fixExport");
        assert_eq!(
            launched,
            format!(
                "Launched. PROJ-7 | Corriger l'export | project shop | channel Corriger l'export (channelId {}) | working | session open | [qualification] > implementation > tests | agentId {}",
                agent.channel.as_ref().expect("channel").id,
                agent.id
            )
        );
        assert_eq!(factory.env.last_message().text, "Petit correctif.");
        let (incomplete, is_error) = factory
            .call_tool(
                path,
                "launch_agent",
                json!({ "ticketRef": "PROJ-8", "steps": ["tache"] }),
            )
            .await;
        assert_eq!(
            (incomplete.as_str(), is_error),
            ("reason : la raison du parcours est requise", true)
        );

        let (detail, _) = factory
            .call_tool(path, "get_agent", json!({ "agentId": agent.id }))
            .await;
        let detail: Value = serde_json::from_str(&detail).expect("json");
        assert_eq!(detail["sessions"].as_array().expect("sessions").len(), 1);
        assert!(detail.get("report").is_none() && detail.get("note").is_some());
        assert!(detail.get("summary").is_none() && detail.get("steps").is_some());

        let change = json!({ "agentId": agent.id, "steps": ["implementation", "tests", "review", "ship"], "reason": "Le maître veut une MR." });
        let (changed, _) = factory.call_tool(path, "set_workflow", change).await;
        assert!(
            changed.starts_with("Workflow changed. PROJ-7")
                && changed.contains("[qualification] > implementation > tests > review > ship")
        );

        let (screen, _) = factory
            .call_tool(path, "read_agent_terminal", json!({ "agentId": agent.id }))
            .await;
        assert!(
            screen.starts_with("Launch command:\nclaude --session-id")
                && screen.ends_with("End of the screen:\n(empty screen)")
        );
        let (stopped, _) = factory
            .call_tool(path, "stop_agent", json!({ "agentId": agent.id, "reason": "pause" }))
            .await;
        assert!(
            stopped.starts_with("Agent stopped. PROJ-7")
                && stopped.contains("blocked (arrêté : pause) | session closed")
        );
        let (resumed, _) = factory
            .call_tool(path, "resume_agent", json!({ "agentId": agent.id }))
            .await;
        assert!(resumed.starts_with("Session reopened. PROJ-7"));
        let (ghost, is_error) = factory
            .call_tool(path, "archive_agent", json!({ "agentId": "ghost" }))
            .await;
        assert_eq!((ghost.as_str(), is_error), ("agent inconnu : ghost", true));
        for (tool, arguments) in [
            (
                "set_workflow",
                json!({ "agentId": "ghost", "steps": ["ship"], "reason": "x" }),
            ),
            (
                "approve_step",
                json!({ "agentId": "ghost", "approved": true, "reason": "x" }),
            ),
        ] {
            let (refused, is_error) = factory.call_tool(path, tool, arguments).await;
            assert_eq!((refused.as_str(), is_error), ("agent inconnu : ghost", true), "{tool}");
        }
        let (told, _) = factory
            .call_tool(path, "broadcast", json!({ "text": "Pause à midi." }))
            .await;
        assert_eq!(told, "Message broadcast to 1 agent(s).");
        let (repos, _) = factory.call_tool(path, "list_repos", json!({})).await;
        assert_eq!(
            serde_json::from_str::<Value>(&repos).expect("json")["repos"][0]["name"],
            "shop"
        );
    }

    #[tokio::test]
    async fn lets_the_orchestrator_decide_on_a_step_waiting_for_it() {
        let factory = factory();
        let mut wakeups = factory.env.wakeups();
        let agent = factory.launched().await;
        let (service, agent_id, input) = (
            factory.env.service.clone(),
            agent.id.clone(),
            factory.env.fields_for("qualification", &[]),
        );
        let closing = tokio::spawn(async move { service.complete_step(&agent_id, input).await });
        wakeups.recv().await.expect("approval request");
        let decision =
            json!({ "agentId": agent.id, "reason": "Plan gardé.", "steps": ids(&["plan", "implementation"]) });
        let (decided, is_error) = factory.call_tool("/mcp/orchestrator", "approve_step", decision).await;
        assert!(
            decided.starts_with("Decision recorded. PROJ-224") && !is_error,
            "{decided}"
        );
        closing.await.expect("join").expect("reply");
        assert_eq!(
            factory.env.path(&agent.id),
            [
                "qualification:done",
                "tests:skipped",
                "review:skipped",
                "correction:skipped",
                "ship:skipped",
                "plan:current",
                "implementation:upcoming"
            ]
        );
    }
}

mod websockets {
    use super::*;

    type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    async fn next_event(socket: &mut Socket) -> Value {
        loop {
            match socket.next().await.expect("an event").expect("a frame") {
                WsMessage::Text(text) => return serde_json::from_str(text.as_str()).expect("json"),
                WsMessage::Close(_) => panic!("socket closed"),
                _ => {}
            }
        }
    }

    /// The next event but the updates of the channels, which follow every other one.
    async fn next_besides_channels(socket: &mut Socket) -> Value {
        loop {
            let event = next_event(socket).await;
            if event["type"] != "channel" {
                return event;
            }
        }
    }

    async fn send(socket: &mut Socket, event: Value) {
        socket
            .send(WsMessage::Text(event.to_string().into()))
            .await
            .expect("send");
    }

    #[tokio::test]
    async fn pushes_the_snapshot_then_what_happens_in_the_factory() {
        let factory = factory();
        let agent = factory.launched().await;
        let port = served(&factory).await;
        let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws?token={TOKEN}"))
            .await
            .expect("connect");
        let snapshot = next_event(&mut socket).await;
        assert_eq!(
            (&snapshot["type"], &snapshot["snapshot"]["agents"][0]["id"]),
            (&json!("snapshot"), &json!(agent.id))
        );

        factory.env.service.ask_user(&agent.id, "Question").expect("ask");
        let updated = next_event(&mut socket).await;
        assert_eq!(
            (&updated["type"], &updated["agent"]["status"]),
            (&json!("agent"), &json!("waiting"))
        );
        let channel = next_event(&mut socket).await;
        assert_eq!(
            (&channel["type"], &channel["channel"]["state"]),
            (&json!("channel"), &json!("question"))
        );
        let card = next_besides_channels(&mut socket).await;
        assert_eq!(
            (&card["card"]["kind"], &card["card"]["content"]["title"]),
            (&json!("question"), &json!("Question"))
        );
        assert_eq!(
            next_besides_channels(&mut socket).await["message"]["text"],
            "L'agent qui travaille sur PROJ-224 a besoin de votre aide."
        );

        factory.env.service.archive(&agent.id).expect("archive");
        let closed = next_besides_channels(&mut socket).await;
        assert_eq!(
            (&closed["type"], &closed["agent"]["liveSessionId"]),
            (&json!("agent"), &Value::Null)
        );
        let card = next_besides_channels(&mut socket).await;
        assert_eq!(card["card"]["state"], "closed", "nobody is left to read the answer");
        // The last update of an archived agent must not bring it back on the board: only its leaving is told.
        let left = next_besides_channels(&mut socket).await;
        assert_eq!(left, json!({ "type": "archived", "agentId": agent.id }));

        // A change of language is told with the whole state, which carries it.
        factory
            .env
            .service
            .set_language(crate::contract::Language::En)
            .expect("language");
        let spoken = next_besides_channels(&mut socket).await;
        assert_eq!(
            (&spoken["type"], &spoken["snapshot"]["language"]),
            (&json!("snapshot"), &json!("en"))
        );
    }

    #[tokio::test]
    async fn sends_the_projects_again_when_one_is_declared_or_removed() {
        let factory = factory();
        let port = served(&factory).await;
        let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws?token={TOKEN}"))
            .await
            .expect("connect");
        assert_eq!(next_event(&mut socket).await["snapshot"]["projects"], json!([]));

        let project = json!({ "name": "shop", "path": factory.env.repo_path() });
        let (added, is_error) = factory.call_tool("/mcp/orchestrator", "add_repo", project).await;
        assert!(!is_error, "{added}");
        let declared = factory.env.service.projects().require("shop").expect("project");
        assert_eq!(
            next_event(&mut socket).await["snapshot"]["projects"],
            json!([{ "name": "shop", "path": declared.path }])
        );

        factory
            .call_tool("/mcp/orchestrator", "remove_repo", json!({ "name": "shop" }))
            .await;
        assert_eq!(next_event(&mut socket).await["snapshot"]["projects"], json!([]));
    }

    #[tokio::test]
    async fn refuses_a_socket_opened_from_another_website() {
        let factory = factory();
        let agent = factory.launched().await;
        let port = served(&factory).await;
        let mut request = format!("ws://127.0.0.1:{port}/ws?token={TOKEN}")
            .into_client_request()
            .expect("request");
        request
            .headers_mut()
            .insert("Origin", "https://evil.example".parse().expect("origin"));
        assert!(tokio_tungstenite::connect_async(request).await.is_err());
        // The terminal of an agent has no other guard: typing into it is driving the agent.
        let mut terminal = format!("ws://127.0.0.1:{port}/ws/terminal/{}?token={TOKEN}", agent.id)
            .into_client_request()
            .expect("request");
        terminal
            .headers_mut()
            .insert("Origin", "https://evil.example".parse().expect("origin"));
        assert!(tokio_tungstenite::connect_async(terminal).await.is_err());
        let mut local = format!("ws://127.0.0.1:{port}/ws?token={TOKEN}")
            .into_client_request()
            .expect("request");
        local
            .headers_mut()
            .insert("Origin", "tauri://localhost".parse().expect("origin"));
        assert!(tokio_tungstenite::connect_async(local).await.is_ok());
    }

    #[tokio::test]
    async fn redraws_the_terminal_at_the_size_of_the_browser_then_follows_the_session() {
        let factory = factory();
        let agent = factory.launched().await;
        let session = factory.env.terminals.last();
        session.print("déjà affiché\r\n");
        let port = served(&factory).await;
        let url = format!("ws://127.0.0.1:{port}/ws/terminal/{}?token={TOKEN}", agent.id);
        let (mut socket, _) = tokio_tungstenite::connect_async(&url).await.expect("connect");

        // Nothing is sent before the browser gives its size.
        session.print("avant la taille\r\n");
        send(&mut socket, json!({ "type": "resize", "cols": 100, "rows": 30 })).await;
        let screen = next_event(&mut socket).await;
        let drawn = screen["data"].as_str().expect("screen");
        assert_eq!(screen["type"], "output");
        assert!(drawn.contains("déjà affiché") && drawn.contains("avant la taille"));

        session.print("ensuite");
        assert_eq!(
            next_event(&mut socket).await,
            json!({ "type": "output", "data": "ensuite" })
        );
        send(&mut socket, json!({ "type": "input", "data": "oui\r" })).await;
        send(&mut socket, json!({ "type": "nonsense" })).await;
        settle().await;
        assert_eq!(session.written(), "oui\r");

        session.exit(Some(0));
        assert_eq!(next_event(&mut socket).await, json!({ "type": "exit", "code": 0 }));
    }

    #[tokio::test]
    async fn tells_at_once_that_an_agent_has_no_open_session() {
        let factory = factory();
        let agent = factory.launched().await;
        factory.env.service.close(&agent.id).expect("close");
        let port = served(&factory).await;
        let url = format!("ws://127.0.0.1:{port}/ws/terminal/{}?token={TOKEN}", agent.id);
        let (mut socket, _) = tokio_tungstenite::connect_async(&url).await.expect("connect");
        assert_eq!(next_event(&mut socket).await, json!({ "type": "exit", "code": null }));
    }
}

#[test]
fn reads_the_host_of_a_header_with_or_without_a_port() {
    assert_eq!(hostname("127.0.0.1:4317"), "127.0.0.1");
    assert_eq!(hostname("[::1]:4317"), "[::1]");
    assert_eq!(hostname("localhost"), "localhost");
}

#[test]
fn launches_from_the_api_with_the_same_input_as_the_orchestrator() {
    let input: CreateAgentInput =
        serde_json::from_value(json!({ "ticketRef": "PROJ-1", "inPlace": true, "branchType": "fix" })).expect("input");
    assert_eq!(
        (input.in_place, input.branch_type.as_deref()),
        (Some(true), Some("fix"))
    );
}

#[test]
fn tells_a_secret_from_a_guess_of_any_length() {
    assert!(is_same_secret("abc", "abc"));
    for guess in ["abd", "ab", "abcd", ""] {
        assert!(!is_same_secret(guess, "abc"), "{guess}");
    }
}
