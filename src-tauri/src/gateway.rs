use axum::{
    body::{Body, Bytes},
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::Emitter;
use tauri_plugin_notification::NotificationExt;

use crate::db::Db;
use crate::models::{Channel, GatewayStatus, Identity, Pool, Settings, UsageLog};
use crate::protocol::{
    anthropic_req_to_openai, anthropic_resp_to_openai, chat_resp_to_responses, extract_usage,
    openai_req_to_anthropic, openai_resp_to_anthropic, responses_req_to_chat, OpenAIToAnthropicStream,
};
use crate::router::{
    analyze_request, is_quota_error, parse_reset_time, quota_error_message, select_candidates,
};
use crate::AppState;

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/models", get(handle_models))
        .route("/v1/chat/completions", post(handle_chat))
        .route("/v1/responses", post(handle_responses))
        .route("/v1/messages", post(handle_messages))
        .route("/anthropic/v1/messages", post(handle_messages))
        .with_state(state)
}

pub async fn start_server(
    state: AppState,
    settings: &Settings,
    running: Arc<AtomicBool>,
) -> Result<u16, String> {
    if running.load(Ordering::SeqCst) {
        return Ok(settings.gateway_port);
    }
    let port = settings.gateway_port;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("绑定端口 {port} 失败：{e}"))?;
    running.store(true, Ordering::SeqCst);
    let router = build_router(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(port)
}

pub fn status(state: &AppState, running: &AtomicBool) -> GatewayStatus {
    let port = state.db.get_settings().map(|s| s.gateway_port).unwrap_or(18787);
    let now = Utc::now().timestamp();
    let mut du = state.downgrade_until.lock();
    if du.map(|ts| ts <= now).unwrap_or(false) {
        *du = None;
    }
    GatewayStatus {
        running: running.load(Ordering::SeqCst),
        port,
        base_url: format!("http://127.0.0.1:{port}"),
        downgrade_until: *du,
    }
}

fn check_auth(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    let expected = state.db.get_settings().map(|s| s.gateway_token).unwrap_or_default();
    if expected.is_empty() {
        return Ok(());
    }
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));
    let xkey = headers.get("x-api-key").and_then(|v| v.to_str().ok());
    if bearer == Some(expected.as_str()) || xkey == Some(expected.as_str()) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": {"message": "Invalid gateway token", "type": "authentication_error"}})),
        )
            .into_response())
    }
}

async fn handle_models(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let models = ["auto", "auto-pro", "auto-fast"]
        .iter()
        .map(|id| json!({"id": id, "object": "model", "created": 0, "owned_by": "laura"}))
        .collect::<Vec<_>>();
    Json(json!({"object": "list", "data": models})).into_response()
}

pub(crate) fn openai_url(base: &str, path: &str) -> String {
    let b = base.trim_end_matches('/');
    if b.ends_with("/v1") || b.ends_with("/v2") || b.ends_with("/v3") || b.ends_with("/v4") {
        format!("{b}/{path}")
    } else {
        format!("{b}/v1/{path}")
    }
}

pub(crate) fn anthropic_url(base: &str) -> String {
    let b = base.trim_end_matches('/');
    if b.ends_with("/messages") {
        b.to_string()
    } else if b.ends_with("/v1") {
        format!("{b}/messages")
    } else {
        format!("{b}/v1/messages")
    }
}

fn session_key(sample: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sample.hash(&mut h);
    h.finish()
}

async fn handle_chat(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    dispatch(state, body, Wire::OpenAiChat).await
}

async fn handle_responses(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    dispatch(state, body, Wire::OpenAiResponses).await
}

async fn handle_messages(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    dispatch(state, body, Wire::AnthropicMessages).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wire {
    OpenAiChat,
    OpenAiResponses,
    AnthropicMessages,
}

fn err_resp(status: StatusCode, wire: Wire, msg: &str) -> Response {
    let val = match wire {
        Wire::AnthropicMessages => json!({"type": "error", "error": {"type": "invalid_request_error", "message": msg}}),
        _ => json!({"error": {"message": msg, "type": "router_error"}}),
    };
    (status, Json(val)).into_response()
}

async fn dispatch(state: AppState, body: Value, wire: Wire) -> Response {
    let requested_model = body.get("model").and_then(|m| m.as_str()).unwrap_or("auto").to_string();
    let features = analyze_request(&body);
    let skey = session_key(&features.sample);
    let prefer = state
        .sticky
        .lock()
        .get(&skey)
        .filter(|(_, ts)| *ts > Utc::now().timestamp())
        .map(|(id, _)| id.clone());
    let now = Utc::now().timestamp();
    let allow_downgrade = state
        .downgrade_until
        .lock()
        .map(|ts| ts > now)
        .unwrap_or(false);

    let candidates = match select_candidates(
        &state.db,
        &requested_model,
        &features,
        allow_downgrade,
        prefer.as_deref(),
    ) {
        Ok(c) => c,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, wire, &e),
    };
    if candidates.is_empty() {
        let earliest = earliest_reset(&state.db);
        notify_exhausted(&state, &earliest);
        return quota_response(wire, &requested_model, earliest);
    }

    let is_stream = body.get("stream").and_then(|s| s.as_bool()).unwrap_or(false);
    let mut last_err = String::new();

    for cand in candidates.iter().take(3) {
        let plain_key = match crate::crypto::decrypt(&cand.channel.api_key_enc) {
            Ok(k) => k,
            Err(e) => {
                last_err = e;
                continue;
            }
        };
        match forward_one(&state, &cand.identity, &cand.channel, &cand.pool, &cand.model.model, &plain_key, &body, wire, is_stream).await {
            Ok(resp) => {
                state.sticky.lock().insert(skey, (cand.pool.id.clone(), now + 5 * 3600));
                return resp;
            }
            Err(ForwardFailure::Upstream(status, text)) => {
                if is_quota_error(status, &text) {
                    let default_cd = if cand.pool.pool_type == "free" { 60 } else { 5 * 3600 };
                    let until = parse_reset_time(&text).unwrap_or(now + default_cd);
                    if let Err(e) = state.db.set_pool_exhausted(&cand.pool.id, Some(until)) {
                        crate::log_debug(&format!("set_pool_exhausted failed for {}: {e}", cand.pool.id));
                    }
                    record_usage(&state.db, &cand.identity, &cand.pool, &cand.model.model, "gateway", 0, 0, "quota_exceeded", &text);
                    last_err = format!("{} / {}: 额度耗尽，重置时间 {}", cand.channel.name, cand.pool.name, until);
                    continue;
                }
                if status == 401 || status == 403 {
                    let until = now + 600;
                    let _ = state.db.set_pool_exhausted(&cand.pool.id, Some(until));
                    record_usage(&state.db, &cand.identity, &cand.pool, &cand.model.model, "gateway", 0, 0, "error", &text);
                    last_err = format!("{}: 鉴权失败 {}", cand.channel.name, status);
                    continue;
                }
                return err_resp(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), wire, &text);
            }
            Err(ForwardFailure::Transport(e)) => {
                if cand.pool.pool_type == "free" {
                    let _ = state.db.set_pool_exhausted(&cand.pool.id, Some(now + 60));
                }
                record_usage(&state.db, &cand.identity, &cand.pool, &cand.model.model, "gateway", 0, 0, "error", &e);
                last_err = e;
            }
        }
    }

    let earliest = earliest_reset(&state.db);
    if earliest.is_some() {
        notify_exhausted(&state, &earliest);
        return quota_response(wire, &requested_model, earliest);
    }
    err_resp(StatusCode::BAD_GATEWAY, wire, &format!("所有候选渠道均调用失败：{last_err}"))
}

fn earliest_reset(db: &Db) -> Option<i64> {
    let now = Utc::now().timestamp();
    db.list_bundles_raw()
        .ok()?
        .into_iter()
        .flat_map(|b| b.pools)
        .filter_map(|p| p.exhausted_until)
        .filter(|ts| *ts > now)
        .min()
}

fn notify_exhausted(state: &AppState, earliest: &Option<i64>) {
    if let Some(app) = &state.app {
        let payload = json!({"reset_at": earliest, "at": Utc::now().timestamp()});
        let _ = app.emit("router://quota-exhausted", payload);
        let _ = app
            .notification()
            .builder()
            .title("Laura：同档额度全部耗尽")
            .body("已检查台账中所有订阅和公用 API，本次请求未降级。请打开面板点击「本次临时降级」或等待额度重置。")
            .show();
    }
}

fn quota_response(wire: Wire, model: &str, reset_at: Option<i64>) -> Response {
    let body = quota_error_message("当前", model, reset_at);
    let msg = body["error"]["message"].as_str().unwrap_or("额度已耗尽");
    let mut resp = err_resp(StatusCode::TOO_MANY_REQUESTS, wire, msg);
    if let Ok(v) = axum::http::HeaderValue::from_str(&reset_at.unwrap_or(0).to_string()) {
        resp.headers_mut().insert("x-quota-reset-at", v);
    }
    resp
}

fn is_success(code: u16) -> bool {
    (200..300).contains(&code)
}

enum ForwardFailure {
    Upstream(u16, String),
    Transport(String),
}

impl From<String> for ForwardFailure {
    fn from(s: String) -> Self {
        ForwardFailure::Transport(s)
    }
}

impl From<&str> for ForwardFailure {
    fn from(s: &str) -> Self {
        ForwardFailure::Transport(s.to_string())
    }
}

#[allow(clippy::too_many_arguments)]
async fn forward_one(
    state: &AppState,
    identity: &Identity,
    channel: &Channel,
    pool: &Pool,
    model: &str,
    key: &str,
    client_body: &Value,
    wire: Wire,
    is_stream: bool,
) -> Result<Response, ForwardFailure> {
    if channel.kind == "web-bridge" {
        let prompt = client_body["messages"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m.get("content").and_then(|c| c.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })
            .unwrap_or_default();
        let max_tokens = client_body.get("max_tokens").and_then(|v| v.as_i64()).unwrap_or(4096);
        let (text, p, c) = crate::secretary::call_model(state, identity, channel, model, "", &prompt, max_tokens)
            .await
            .map_err(ForwardFailure::Transport)?;
        record_usage(&state.db, identity, pool, model, "gateway", p, c, "ok", "web-bridge");
        let chat = json!({
            "id": format!("chatcmpl-{}", uuid::Uuid::new_v4().simple()),
            "object": "chat.completion",
            "created": Utc::now().timestamp(),
            "model": model,
            "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": p, "completion_tokens": c, "total_tokens": p + c}
        });
        let out = match wire {
            Wire::AnthropicMessages => openai_resp_to_anthropic(&chat),
            Wire::OpenAiResponses => chat_resp_to_responses(&chat),
            Wire::OpenAiChat => chat,
        };
        return Ok(Json(out).into_response());
    }

    let base = channel.base_url.trim_end_matches('/');
    let mut headers = HeaderMap::new();
    let has_key = !key.trim().is_empty();

    let mut normalized_body = client_body.clone();
    if base.contains("oai.aihorde.net") {
        if let Some(obj) = normalized_body.as_object_mut() {
            obj.remove("tools");
            obj.remove("tool_choice");
            obj.remove("parallel_tool_calls");
        }
        let mt = normalized_body.get("max_tokens").and_then(|v| v.as_i64()).unwrap_or(0);
        if mt < 16 {
            normalized_body["max_tokens"] = json!(256);
        }
        if let Some(s) = normalized_body.get("stop").and_then(|v| v.as_str()).map(|s| s.to_string()) {
            normalized_body["stop"] = json!([s]);
        }
    }
    if (base.contains("api.kilo.ai") || model.contains("reasoning") || model.contains("glm-5.3"))
        && normalized_body.get("max_tokens").and_then(|v| v.as_i64()).unwrap_or(256) < 128
    {
        normalized_body["max_tokens"] = json!(256);
    }
    let client_body = &normalized_body;

    let (url, upstream_body, translate_stream) = match (wire, channel.kind.as_str()) {
        (Wire::AnthropicMessages, "anthropic") => {
            let mut b = client_body.clone();
            b["model"] = json!(model);
            headers.insert("x-api-key", axum::http::HeaderValue::from_str(key).map_err(|_| "bad key")?);
            headers.insert("anthropic-version", axum::http::HeaderValue::from_static("2023-06-01"));
            (anthropic_url(base), b, false)
        }
        (Wire::AnthropicMessages, _) => {
            if has_key {
                headers.insert(
                    header::AUTHORIZATION,
                    axum::http::HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| "bad key")?,
                );
            }
            (openai_url(base, "chat/completions"), anthropic_req_to_openai(client_body, model), is_stream)
        }
        (_, "anthropic") => {
            headers.insert("x-api-key", axum::http::HeaderValue::from_str(key).map_err(|_| "bad key")?);
            headers.insert("anthropic-version", axum::http::HeaderValue::from_static("2023-06-01"));
            (anthropic_url(base), openai_req_to_anthropic(client_body, model), false)
        }
        (Wire::OpenAiResponses, _) => {
            if has_key {
                headers.insert(
                    header::AUTHORIZATION,
                    axum::http::HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| "bad key")?,
                );
            }
            let mut b = responses_req_to_chat(client_body);
            b["model"] = json!(model);
            if is_stream {
                b["stream_options"] = json!({"include_usage": true});
            }
            (openai_url(base, "chat/completions"), b, false)
        }
        (Wire::OpenAiChat, _) => {
            if has_key {
                headers.insert(
                    header::AUTHORIZATION,
                    axum::http::HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| "bad key")?,
                );
            }
            let mut b = client_body.clone();
            b["model"] = json!(model);
            if client_body.get("model").and_then(|m| m.as_str()).map(|m| {
                let l = m.to_lowercase();
                l.starts_with("auto-fast") || l == "auto:fast" || l.starts_with("auto:fastest")
            }).unwrap_or(false) && b.get("reasoning_effort").is_none()
            {
                b["reasoning_effort"] = json!("low");
            }
            if is_stream {
                b["stream_options"] = json!({"include_usage": true});
            }
            (openai_url(base, "chat/completions"), b, false)
        }
    };
    headers.insert(header::CONTENT_TYPE, axum::http::HeaderValue::from_static("application/json"));

    let resp = state
        .http
        .post(&url)
        .headers(headers)
        .json(&upstream_body)
        .send()
        .await
        .map_err(|e| ForwardFailure::Transport(format!("请求 {base} 失败：{e}")))?;

    let status = resp.status().as_u16();
    if !is_success(status) {
        let text = resp.text().await.unwrap_or_default();
        return Err(ForwardFailure::Upstream(status, text));
    }

    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let (input_p, input_c) = extract_usage(&upstream_body);
    if is_stream || content_type.contains("text/event-stream") {
        let db = state.db.clone();
        let identity_for_log = identity.clone();
        let pool_for_log = pool.clone();
        let model_for_log = model.to_string();
        let usage_acc = Arc::new(Mutex::new((0i64, 0i64)));
        let usage_clone = usage_acc.clone();
        let mut translator = OpenAIToAnthropicStream::new();
        let mut line_buf = String::new();
        let stream = resp.bytes_stream().map(move |chunk| match chunk {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                line_buf.push_str(&text);
                let mut translated = String::new();
                while let Some(pos) = line_buf.find('\n') {
                    let line = line_buf[..pos].to_string();
                    line_buf.drain(..=pos);
                    if line.contains("\"usage\"") {
                        if let Some(data) = line.trim().strip_prefix("data:") {
                            if let Ok(v) = serde_json::from_str::<Value>(data.trim()) {
                                let u = extract_usage(&v);
                                if u.0 > 0 || u.1 > 0 {
                                    let mut acc = usage_clone.lock();
                                    acc.0 = acc.0.max(u.0);
                                    acc.1 = acc.1.max(u.1);
                                }
                            }
                        }
                    }
                    if translate_stream {
                        translated.push_str(&translator.push_line(&line));
                    }
                }
                if translate_stream {
                    Ok(Bytes::from(translated))
                } else {
                    Ok(bytes)
                }
            }
            Err(e) => Err(std::io::Error::new(std::io::ErrorKind::Other, e)),
        });
        let final_stream = stream.chain(futures_util::stream::once(async move {
            let u = *usage_acc.lock();
            record_usage(&db, &identity_for_log, &pool_for_log, &model_for_log, "gateway", u.0.max(input_p), u.1.max(input_c), "ok", "stream");
            Ok(Bytes::new())
        }));
        let mut builder = Response::builder()
            .status(200)
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache");
        if translate_stream {
            builder = builder.header("x-router-translated", "anthropic");
        }
        return Ok(builder.body(Body::from_stream(final_stream)).unwrap().into_response());
    }

    let json_val: Value = resp.json().await.map_err(|e| format!("解析上游响应失败：{e}"))?;
    let (p, c) = extract_usage(&json_val);
    record_usage(&state.db, identity, pool, model, "gateway", p.max(input_p), c.max(input_c), "ok", "json");
    let out = match (wire, channel.kind.as_str()) {
        (Wire::AnthropicMessages, "anthropic") => json_val,
        (Wire::AnthropicMessages, _) => openai_resp_to_anthropic(&json_val),
        (Wire::OpenAiResponses, _) => chat_resp_to_responses(&json_val),
        (Wire::OpenAiChat, "anthropic") => anthropic_resp_to_openai(&json_val),
        (Wire::OpenAiChat, _) => json_val,
    };
    Ok(Json(out).into_response())
}

pub fn record_usage(
    db: &Db,
    identity: &Identity,
    pool: &Pool,
    model: &str,
    source: &str,
    prompt: i64,
    completion: i64,
    status: &str,
    detail: &str,
) {
    if let Err(e) = db.insert_usage(&UsageLog {
        id: uuid::Uuid::new_v4().to_string(),
        identity_id: identity.id.clone(),
        pool_id: pool.id.clone(),
        identity_name: identity.name.clone(),
        pool_name: pool.name.clone(),
        model: model.to_string(),
        source: source.to_string(),
        prompt_tokens: prompt,
        completion_tokens: completion,
        created_at: Utc::now().timestamp(),
        status: status.to_string(),
        detail: detail.chars().take(500).collect(),
    }) {
        crate::log_debug(&format!("insert_usage failed: {e}"));
    }
}
