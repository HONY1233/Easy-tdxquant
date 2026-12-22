use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use etdx::market::MarketClient;
use etdx::news::{ClsClient, SinaClient};
use etdx::TdxClient;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::rpc;
#[path = "ws.rs"]
mod ws;

const TITLE: &str = "etdx HTTP/WebSocket gateway";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const WS_ONLY: [&str; 2] = ["quotes.subscribe", "quotes.unsubscribe"];

#[derive(Clone)]
struct App {
    client: TdxClient,
    collections: rpc::CollectionCache,
    cls: Option<ClsClient>,
    sina: Option<SinaClient>,
    market: Option<MarketClient>,
    shutdown: watch::Receiver<bool>,
    subscriptions: ws::Subscriptions,
    /// Ceiling on live subscriptions, counted in connection groups (one group
    /// per 100 securities).
    ///
    /// `subscription::establish` only rejects a subscription whose groups exceed
    /// the client pool. That bound is right for the gateway running alone, but
    /// wrong for an embedder that shares those sockets with its own requests:
    /// there the surplus shows up as requests queueing past the wire deadline on
    /// the *embedder's* side, far from the subscription that caused it. Unlimited
    /// by default; an embedder sets it to whatever it reserved.
    max_subscription_groups: usize,
}

/// Shared gateway state for embedding the data plane in another server.
#[derive(Clone)]
pub struct GatewayHandle {
    app: App,
    shutdown: watch::Sender<bool>,
}

impl GatewayHandle {
    pub fn new(client: TdxClient) -> Self {
        let (shutdown, receiver) = watch::channel(false);
        Self {
            app: App {
                client,
                collections: rpc::CollectionCache::default(),
                cls: ClsClient::builder().build().ok(),
                sina: SinaClient::builder().build().ok(),
                market: MarketClient::builder().build().ok(),
                shutdown: receiver,
                subscriptions: ws::Subscriptions::default(),
                max_subscription_groups: usize::MAX,
            },
            shutdown,
        }
    }

    /// Caps how many connection groups live subscriptions may pin.
    ///
    /// Set this to the number of sockets the embedder reserved for live quotes.
    /// Without it a subscriber can pin as many groups as the pool has, which
    /// silently starves the embedder's own requests.
    pub fn with_subscription_groups(mut self, groups: usize) -> Self {
        self.app.max_subscription_groups = groups;
        self
    }

    /// Replace the default Cailianshe telegraph client (for example with a
    /// custom proxy, timeout or local test endpoint).
    pub fn with_cls_client(mut self, cls: ClsClient) -> Self {
        self.app.cls = Some(cls);
        self
    }

    /// Replace the default Sina 7×24 live-feed client.
    pub fn with_sina_client(mut self, sina: SinaClient) -> Self {
        self.app.sina = Some(sina);
        self
    }

    /// Replace the default public market-radar client.
    pub fn with_market_client(mut self, market: MarketClient) -> Self {
        self.app.market = Some(market);
        self
    }

    pub fn router(&self) -> Router {
        Router::new()
            .route("/health", get(health))
            .route("/methods", get(methods))
            .route("/rpc", post(http_rpc))
            .route("/ws", get(ws::upgrade))
            .route("/openapi.json", get(openapi))
            .route("/docs", get(docs))
            .route("/redoc", get(redoc))
            .route("/docs/oauth2-redirect", get(oauth_redirect))
            .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
            .fallback(fallback)
            .method_not_allowed_fallback(|| async {
                (
                    StatusCode::METHOD_NOT_ALLOWED,
                    Json(json!({"detail": "Method Not Allowed"})),
                )
            })
            .with_state(self.app.clone())
    }

    /// WebSocket-only router, mounted at `path`, for embedders that already own
    /// an HTTP surface.
    ///
    /// [`router`](Self::router) cannot be nested: it also publishes `/rpc`, and
    /// a second RPC entry point would bypass whatever concurrency gate the
    /// embedder put in front of its own one. Live quotes do not need that gate —
    /// a subscription is established once and then pushes — so they are mounted
    /// on their own.
    ///
    /// The path is a parameter rather than fixed because the caller merges this
    /// into an existing router: a nested root route makes `/x` and `/x/` behave
    /// differently, and clients get that wrong silently.
    ///
    /// Mounting this does **not** reserve connections. A subscription pins one
    /// socket per 100 securities for its whole lifetime
    /// (`subscription/lease.rs`, `acquire_pin`), so an embedder sharing this
    /// client must subtract those sockets from its own request budget or the
    /// surplus will queue past the wire deadline.
    pub fn ws_router(&self, path: &str) -> Router {
        Router::new()
            .route(path, get(ws::upgrade))
            .with_state(self.app.clone())
    }

    pub fn client(&self) -> TdxClient {
        self.app.client.clone()
    }

    pub fn shutdown(&self) {
        self.shutdown.send_replace(true);
    }

    pub fn shutdown_sender(&self) -> watch::Sender<bool> {
        self.shutdown.clone()
    }

    /// Call a gateway method outside HTTP, reusing the same client and cache.
    pub async fn call(&self, method: &str, params: Value) -> rpc::Result<Value> {
        let client = self.app.client.clone();
        let collections = self.app.collections.clone();
        let cls = self.app.cls.clone();
        let sina = self.app.sina.clone();
        let market = self.app.market.clone();
        let method = method.to_owned();
        tokio::task::spawn_blocking(move || {
            rpc::call_with_cache_and_public_clients(
                &client,
                &collections,
                cls.as_ref(),
                sina.as_ref(),
                market.as_ref(),
                &method,
                params,
            )
        })
        .await
        .unwrap_or_else(|error| Err(rpc::RpcError::internal(format!("{error}"))))
    }

    /// Dispatch a JSON-RPC body as the HTTP endpoint would, without a peer.
    pub async fn dispatch(&self, body: Value) -> (StatusCode, Value) {
        dispatch(self.app.clone(), body, None).await
    }
}

pub fn router(client: TdxClient) -> (Router, watch::Sender<bool>) {
    let handle = GatewayHandle::new(client);
    (handle.router(), handle.shutdown_sender())
}

pub fn health_payload() -> Value {
    json!({
        "ok": true, "service": "etdx", "version": VERSION,
        "transports": ["http", "websocket"], "native_push_method": WS_ONLY[0]
    })
}

pub fn methods_payload() -> Value {
    json!({"methods": rpc::methods(), "websocket_only": WS_ONLY})
}

async fn health() -> Json<Value> {
    Json(health_payload())
}

async fn methods() -> Json<Value> {
    Json(methods_payload())
}

async fn http_rpc(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Response {
    if body.is_empty() {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
            "detail": [{"type": "missing", "loc": ["body"], "msg": "Field required", "input": null}]
        }))).into_response();
    }
    let content_type = headers
        .get("content-type")
        .and_then(|value| value.to_str().ok());
    let is_json = content_type.is_none_or(|value| {
        let mime = value
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        mime == "application/json" || (mime.starts_with("application/") && mime.ends_with("+json"))
    });
    let value = if is_json {
        match serde_json::from_slice(&body) {
            Ok(Value::Null) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
                "detail": [{"type": "missing", "loc": ["body"], "msg": "Field required", "input": null}]
            }))).into_response(),
            Ok(value) => value,
            Err(error) => {
                let offset = body.split_inclusive(|byte| *byte == b'\n')
                    .take(error.line().saturating_sub(1)).map(<[u8]>::len).sum::<usize>()
                    + error.column().saturating_sub(1);
                return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
                    "detail": [{"type": "json_invalid", "loc": ["body", offset], "msg": "JSON decode error", "input": {}, "ctx": {"error": format!("{error}")}}]
                }))).into_response();
            }
        }
    } else {
        Value::Null
    };
    let (status, response) = dispatch(app, value, None).await;
    (status, Json(response)).into_response()
}

async fn dispatch(app: App, body: Value, peer: Option<&ws::Peer>) -> (StatusCode, Value) {
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let result = match rpc::parse_request(body) {
        Ok((method, params)) => match (peer, method.as_str()) {
            (Some(peer), "quotes.subscribe") => ws::subscribe(&app, peer, params).await,
            (Some(_), "quotes.unsubscribe") => ws::unsubscribe(&app, params),
            _ => {
                let cls = app.cls.clone();
                let sina = app.sina.clone();
                let market = app.market.clone();
                tokio::task::spawn_blocking(move || {
                    rpc::call_with_cache_and_public_clients(
                        &app.client,
                        &app.collections,
                        cls.as_ref(),
                        sina.as_ref(),
                        market.as_ref(),
                        &method,
                        params,
                    )
                })
                .await
                .unwrap_or_else(|error| Err(rpc::RpcError::internal(format!("{error}"))))
            }
        },
        Err(error) => Err(error),
    };
    match result {
        Ok(value) => (
            StatusCode::OK,
            json!({"id": id, "ok": true, "result": value}),
        ),
        Err(error) => (error.status, error.envelope(id)),
    }
}

async fn fallback(uri: axum::http::Uri) -> Response {
    let path = uri.path();
    let alternate = path.strip_suffix('/').unwrap_or_default();
    if matches!(
        alternate,
        "/health"
            | "/methods"
            | "/rpc"
            | "/openapi.json"
            | "/docs"
            | "/redoc"
            | "/docs/oauth2-redirect"
    ) {
        let query = uri
            .query()
            .map_or_else(String::new, |query| format!("?{query}"));
        return Redirect::temporary(&format!("{alternate}{query}")).into_response();
    }
    (StatusCode::NOT_FOUND, Json(json!({"detail": "Not Found"}))).into_response()
}

async fn openapi() -> Json<Value> {
    Json(json!({
        "openapi": "3.1.0",
        "info": {"title": TITLE, "version": VERSION, "description": "HTTP JSON and WebSocket RPC access to the public etdx APIs. Use quotes.subscribe for native 0x0547 quote updates."},
        "paths": {
            "/health": {"get": {"summary": "Health", "operationId": "health_health_get",
                "responses": {"200": {"description": "Successful Response", "content": {"application/json": {"schema": {"type": "object"}}}}}}},
            "/methods": {"get": {"summary": "Methods", "operationId": "methods_methods_get",
                "responses": {"200": {"description": "Successful Response", "content": {"application/json": {"schema": {"type": "object"}}}}}}},
            "/rpc": {"post": {"summary": "Rpc", "operationId": "rpc_rpc_post",
                "requestBody": {"required": true, "content": {"application/json": {"schema": {"title": "Body"}}}},
                "responses": {
                    "200": {"description": "Successful Response", "content": {"application/json": {"schema": {}}}},
                    "422": {"description": "Validation Error", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/HTTPValidationError"}}}}
                }}}
        },
        "components": {"schemas": {
            "HTTPValidationError": {"title": "HTTPValidationError", "type": "object", "properties": {
                "detail": {"type": "array", "title": "Detail", "items": {"$ref": "#/components/schemas/ValidationError"}}
            }},
            "ValidationError": {"title": "ValidationError", "type": "object", "required": ["loc", "msg", "type"], "properties": {
                "loc": {"type": "array", "title": "Location", "items": {"anyOf": [{"type": "string"}, {"type": "integer"}]}},
                "msg": {"type": "string", "title": "Message"}, "type": {"type": "string", "title": "Error Type"}
            }}
        }}
    }))
}

async fn docs() -> Html<&'static str> {
    Html(
        r#"<!doctype html><html><head><title>etdx HTTP/WebSocket gateway - Swagger UI</title>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui.css"></head>
<body><div id="swagger-ui"></div><script src="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
<script>SwaggerUIBundle({url:'/openapi.json',dom_id:'#swagger-ui',deepLinking:true,oauth2RedirectUrl:location.origin+'/docs/oauth2-redirect'});</script></body></html>"#,
    )
}

async fn redoc() -> Html<&'static str> {
    Html(
        r#"<!doctype html><html><head><title>etdx HTTP/WebSocket gateway - ReDoc</title></head>
<body><redoc spec-url="/openapi.json"></redoc><script src="https://cdn.jsdelivr.net/npm/redoc@2/bundles/redoc.standalone.js"></script></body></html>"#,
    )
}

async fn oauth_redirect() -> Html<&'static str> {
    Html(
        r#"<!doctype html><html><head><title>Swagger UI: OAuth2 Redirect</title></head><body>
<script>
const oauth = window.opener?.swaggerUIRedirectOauth2;
if (oauth) {
    const args = Object.fromEntries(new URLSearchParams(location.search || location.hash.slice(1)));
    const valid = args.state === oauth.state;
    if (args.code) {
        if (valid) delete oauth.state;
        oauth.auth.code = args.code;
        oauth.callback({auth:oauth.auth,redirectUrl:oauth.redirectUrl});
    } else {
        oauth.callback({auth:oauth.auth,token:args,isValid:valid,redirectUrl:oauth.redirectUrl});
    }
    window.close();
}
</script></body></html>"#,
    )
}
