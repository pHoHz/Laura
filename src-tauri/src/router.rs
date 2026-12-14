use chrono::{FixedOffset, NaiveDateTime, TimeZone, Utc};
use serde_json::{json, Value};

use crate::db::Db;
use crate::models::{Channel, Identity, ModelEntry, ModelProfile, Pool};

#[derive(Debug, Clone)]
pub struct RequestFeatures {
    pub has_tools: bool,
    pub est_input_tokens: i64,
    pub wants_reasoning: bool,
    pub sample: String,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub identity: Identity,
    pub channel: Channel,
    pub pool: Pool,
    pub model: ModelEntry,
    pub score: i64,
}

pub fn builtin_profiles() -> Vec<ModelProfile> {
    let p = |m: &str, tier: &str, s: &str, c: i32, v: &str| ModelProfile {
        model: m.to_string(),
        default_tier: tier.to_string(),
        default_strengths: s.to_string(),
        default_cost_rank: c,
        vendor: v.to_string(),
    };
    vec![
        p("kimi-for-coding-highspeed", "economy", "fast,code,agent,zh,free", 0, "Kimi"),
        p("kimi-for-coding", "standard", "long-context,code,agent,zh", 1, "Kimi"),
        p("k3.1-pro", "pro", "architecture,refactor,complex-code,reasoning,long-context", 2, "Kimi"),
        p("claude-sonnet", "pro", "architecture,refactor,complex-code,review", 3, "Anthropic"),
        p("claude-opus", "pro", "architecture,hard-reasoning,complex-code", 3, "Anthropic"),
        p("kimi", "pro", "long-context,agent,code,zh", 2, "Moonshot"),
        p("doubao-seed-code", "pro", "code,agent", 2, "Volcengine"),
        p("doubao-seed-2.1-pro", "pro", "code,multimodal,agent", 2, "Volcengine"),
        p("doubao-seed", "standard", "general,code,multimodal", 1, "Volcengine"),
        p("deepseek-v4-pro", "pro", "reasoning,code,math", 1, "DeepSeek"),
        p("deepseek-v4.1-flash", "economy", "fast,code,cheap", 0, "DeepSeek"),
        p("deepseek-v4-flash", "economy", "fast,code,cheap", 0, "DeepSeek"),
        p("deepseek-reasoner", "pro", "reasoning,math,hard-logic", 1, "DeepSeek"),
        p("deepseek", "economy", "general,code,cheap", 1, "DeepSeek"),
        p("glm", "standard", "code,agent,zh", 1, "Zhipu"),
        p("minimax", "standard", "long-context,code", 1, "MiniMax"),
        p("qwen", "standard", "code,zh,general", 1, "Alibaba"),
        p("muse", "economy", "general,free", 0, "Muse"),
        p("gpt-5", "pro", "code,reasoning,multimodal", 3, "OpenAI"),
        p("lite", "economy", "fast,cheap,general", 0, "Light"),
        p("flash", "economy", "fast,cheap,general", 0, "Light"),
    ]
}

pub fn profile_for(model: &str) -> ModelProfile {
    let lower = model.to_lowercase();
    for p in builtin_profiles() {
        if lower.contains(&p.model.to_lowercase()) {
            return p;
        }
    }
    ModelProfile {
        model: model.to_string(),
        default_tier: "standard".to_string(),
        default_strengths: "general".to_string(),
        default_cost_rank: 2,
        vendor: "Custom".to_string(),
    }
}

pub fn tier_rank(tier: &str) -> i32 {
    match tier {
        "pro" => 3,
        "standard" => 2,
        "economy" => 1,
        _ => 2,
    }
}

pub fn analyze_request(body: &Value) -> RequestFeatures {
    let mut has_tools = false;
    if let Some(tools) = body.get("tools").and_then(|t| t.as_array()) {
        has_tools = !tools.is_empty();
    }
    if let Some(tc) = body.get("tool_choice") {
        if !tc.is_null() && tc != &Value::Bool(false) {
            has_tools = true;
        }
    }
    let reasoning = body.get("reasoning_effort").is_some()
        || body.get("reasoning").is_some()
        || body.get("thinking").is_some()
        || body.get("max_tokens").and_then(|v| v.as_i64()).unwrap_or(0) >= 8192;

    let mut total_chars = 0usize;
    let mut first_user = String::new();
    if let Some(msgs) = body.get("messages").and_then(|m| m.as_array()) {
        for m in msgs {
            if let Some(c) = m.get("content") {
                match c {
                    Value::String(s) => {
                        total_chars += s.len();
                        if first_user.is_empty() && m.get("role").and_then(|r| r.as_str()) == Some("user") {
                            first_user = s.chars().take(600).collect();
                        }
                    }
                    Value::Array(arr) => {
                        for part in arr {
                            if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                                total_chars += t.len();
                                if first_user.is_empty()
                                    && m.get("role").and_then(|r| r.as_str()) == Some("user")
                                {
                                    first_user = t.chars().take(600).collect();
                                }
                            } else {
                                total_chars += 120;
                            }
                        }
                    }
                    _ => total_chars += 64,
                }
            }
            if let Some(tcs) = m.get("tool_calls") {
                total_chars += tcs.to_string().len();
            }
        }
    }
    if let Some(sys) = body.get("system") {
        match sys {
            Value::String(s) => total_chars += s.len(),
            Value::Array(arr) => {
                for p in arr {
                    total_chars += p.to_string().len();
                }
            }
            _ => {}
        }
    }
    if let Some(inp) = body.get("input") {
        total_chars += inp.to_string().len();
    }
    let est = ((total_chars / 3) as i64).max(1) + if has_tools { 600 } else { 0 };
    RequestFeatures {
        has_tools,
        est_input_tokens: est,
        wants_reasoning: reasoning,
        sample: first_user.to_lowercase(),
    }
}

fn split_strategy_alias(requested: &str) -> (String, Option<String>) {
    if let Some((base, suffix)) = requested.split_once(':') {
        let s = match suffix.to_lowercase().as_str() {
            "smart" | "smartest" => Some("smartest"),
            "fast" | "fastest" => Some("fastest"),
            "stable" => Some("stable"),
            "cheap" | "cheapest" => Some("cheapest"),
            "manual" => Some("manual"),
            "balanced" => Some("balanced"),
            _ => None,
        };
        if let Some(st) = s {
            return (base.to_string(), Some(st.to_string()));
        }
    }
    (requested.to_string(), None)
}

pub fn resolve_target_tier(requested_model: &str, features: &RequestFeatures, strategy: &str) -> Option<String> {
    let (base, _) = split_strategy_alias(requested_model);
    let lower = base.to_lowercase();
    if lower == "auto" || lower == "router/auto" {
        if strategy == "smartest" {
            return Some("pro".to_string());
        }
        if strategy == "fastest" {
            return Some("economy".to_string());
        }
        if features.has_tools && features.est_input_tokens > 24_000 {
            return Some("pro".to_string());
        }
        return Some("standard".to_string());
    }
    if lower == "auto-pro" || lower == "auto_pro" {
        return Some("pro".to_string());
    }
    if lower == "auto-fast" || lower == "auto_fast" {
        return Some("economy".to_string());
    }
    None
}

fn strength_match(strengths: &str, features: &RequestFeatures) -> i32 {
    let s = strengths.to_lowercase();
    let mut score = 0;
    if features.has_tools && (s.contains("agent") || s.contains("code")) {
        score += 15;
    }
    if features.est_input_tokens > 16_000 && s.contains("long-context") {
        score += 15;
    }
    if features.wants_reasoning && (s.contains("reasoning") || s.contains("hard-logic")) {
        score += 15;
    }
    if (s.contains("zh") || s.contains("general")) && features.sample.chars().any(|c| c > '\u{4e00}') {
        score += 5;
    }
    score
}

pub fn select_candidates(
    db: &Db,
    requested_model: &str,
    features: &RequestFeatures,
    allow_downgrade: bool,
    prefer_pool: Option<&str>,
) -> Result<Vec<Candidate>, String> {
    let settings = db.get_settings().unwrap_or_default();
    let (base_model, override_strategy) = split_strategy_alias(requested_model);
    let strategy = override_strategy.as_deref().unwrap_or(&settings.routing_strategy);
    let now = Utc::now().timestamp();
    let since_5h = now - 5 * 3600;
    let since_1h = now - 3600;
    let target_tier = resolve_target_tier(requested_model, features, strategy);
    let err_counts = db.pool_error_counts(since_1h).unwrap_or_default();
    let w = &settings.strategy_weights;
    let mut out = Vec::new();

    for bundle in db.list_bundles_raw()? {
        let identity = bundle.identity;
        if !identity.enabled {
            continue;
        }
        for channel in bundle.channels.iter().filter(|c| c.enabled) {
            if !channel.capabilities.split(',').any(|c| c.trim() == "chat") {
                continue;
            }
            let is_keyless = matches!(
                channel.base_url.as_str(),
                u if u.contains("api.kilo.ai") || u.contains("kepler.ai.cloud.ovh.net") || u.contains("oai.aihorde.net")
            );
            if channel.kind == "api" && channel.api_key_enc.is_empty() && !is_keyless {
                continue;
            }
            for pool in bundle.pools.iter().filter(|p| p.channel_id.as_deref() == Some(channel.id.as_str()) || p.channel_id.is_none()) {
                if !pool.enabled {
                    continue;
                }
                if let Some(until) = pool.exhausted_until {
                    if until > now {
                        continue;
                    }
                }
                if pool.window_5h_limit > 0 {
                    let used = db.window_tokens(&pool.id, since_5h).unwrap_or(0);
                    if used >= pool.window_5h_limit {
                        continue;
                    }
                }
                if pool.remote_5h_ratio.unwrap_or(0.0) >= 0.995 && pool.remote_5h_reset.unwrap_or(0) > now {
                    continue;
                }
                if pool.remote_week_ratio.unwrap_or(0.0) >= 0.995 && pool.remote_week_reset.unwrap_or(0) > now {
                    continue;
                }
                let errs = err_counts.get(&pool.id).copied().unwrap_or(0);
                let headroom = 1.0 - pool.remote_week_ratio.or(pool.remote_5h_ratio).unwrap_or(0.2);

                for m in bundle.models.iter().filter(|m| m.channel_id == channel.id && m.pool_id == pool.id && m.enabled) {
                    let prof = profile_for(&m.model);
                    let m_tier = if m.tier.is_empty() { prof.default_tier.clone() } else { m.tier.clone() };
                    let matched = if let Some(tt) = &target_tier {
                        m_tier == *tt
                    } else {
                        m.model == base_model
                            || base_model == "*"
                            || (base_model.starts_with("claude-") && m.model.to_lowercase().contains(if base_model.contains("opus") { "opus" } else { "sonnet" }))
                    };
                    let mut tier_penalty: i64 = 0;
                    if !matched {
                        if allow_downgrade {
                            if let Some(tt) = &target_tier {
                                let diff = (tier_rank(&m_tier) - tier_rank(tt)).unsigned_abs() as i64;
                                tier_penalty = -40 * diff;
                            } else {
                                continue;
                            }
                        } else {
                            continue;
                        }
                    }

                    let strengths = if m.strengths.is_empty() { prof.default_strengths.clone() } else { m.strengths.clone() };
                    let sl = strengths.to_lowercase();
                    let ml = m.model.to_lowercase();
                    let cost = pool.cost_rank.clamp(0, 3) as f64;

                    let cost_sub = (3.0 - cost) * 33.0;
                    let smart_sub = (tier_rank(&m_tier) as f64) * 20.0 + (strength_match(&strengths, features) as f64);

                    let mut speed_sub: f64 = 55.0;
                    if sl.contains("fast") || ml.contains("flash") || ml.contains("lightning") || ml.contains("lite") {
                        speed_sub += 30.0;
                    }
                    if sl.contains("highspeed") || ml.contains("highspeed") {
                        speed_sub += 15.0;
                    }
                    if m_tier == "economy" {
                        speed_sub += 10.0;
                    }
                    if sl.contains("complex-code") || ml.contains("120b") || ml.contains("550b") {
                        speed_sub -= 15.0;
                    }
                    if channel.base_url.contains("oai.aihorde.net") {
                        speed_sub -= 50.0;
                    }
                    if channel.kind == "web-bridge" {
                        speed_sub -= 40.0;
                    }
                    speed_sub = speed_sub.clamp(0.0, 120.0);

                    let mut stable_sub: f64 = 55.0;
                    if channel.kind == "api" && !is_keyless {
                        stable_sub += 30.0;
                    } else if channel.kind == "web-bridge" {
                        stable_sub -= 40.0;
                    }
                    if is_keyless {
                        stable_sub -= 15.0;
                    }
                    stable_sub += headroom * 20.0 - (errs as f64) * 15.0;
                    stable_sub = stable_sub.clamp(0.0, 120.0);

                    let mut score: i64 = match strategy {
                        "manual" => 1000 - (channel.sort_order as i64) * 100 - (pool.sort_order as i64) * 10,
                        "smartest" => (smart_sub * 2.0 + stable_sub * 0.5 - cost_sub * 0.33) as i64,
                        "fastest" => (speed_sub * 2.0 + smart_sub * 0.33 - cost_sub * 0.25) as i64,
                        "stable" => (stable_sub * 2.0 + smart_sub * 0.33 - cost_sub * 0.25) as i64,
                        "cheapest" => (cost_sub * 2.0 + smart_sub * 0.5 + stable_sub * 0.33) as i64,
                        "custom" => {
                            let wsum = (w.cost + w.smart + w.speed + w.stable).max(0.1);
                            ((cost_sub * w.cost + smart_sub * w.smart + speed_sub * w.speed + stable_sub * w.stable) / wsum) as i64
                        }
                        _ => (40.0 + cost_sub * 0.5 + smart_sub + speed_sub * 0.25 + stable_sub * 0.33) as i64,
                    };

                    if strategy != "manual" {
                        score += tier_penalty;
                        if let Some(pp) = prefer_pool {
                            if pp == pool.id {
                                score += 40;
                            }
                        }
                        if let Some(tt) = &target_tier {
                            if m_tier == *tt {
                                score += 25;
                            }
                        }
                    }
                    out.push(Candidate {
                        identity: identity.clone(),
                        channel: channel.clone(),
                        pool: pool.clone(),
                        model: m.clone(),
                        score,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score));
    Ok(out)
}

pub fn preview_routes(db: &Db, alias: &str) -> Result<Vec<crate::models::RoutePreviewItem>, String> {
    let features = RequestFeatures {
        has_tools: true,
        est_input_tokens: 8000,
        wants_reasoning: false,
        sample: String::new(),
    };
    Ok(select_candidates(db, alias, &features, false, None)?
        .into_iter()
        .take(10)
        .map(|c| crate::models::RoutePreviewItem {
            identity_name: c.identity.name,
            channel_name: c.channel.name,
            channel_kind: c.channel.kind,
            pool_name: c.pool.name,
            model: c.model.model,
            tier: c.model.tier,
            score: c.score,
        })
        .collect())
}

pub fn is_quota_error(status: u16, body: &str) -> bool {
    if status == 429 {
        return true;
    }
    let l = body.to_lowercase();
    status == 403
        && (l.contains("quota")
            || l.contains("balance")
            || l.contains("insufficient")
            || l.contains("余额")
            || l.contains("额度"))
}

pub fn parse_reset_time(body: &str) -> Option<i64> {
    if let Some(idx) = body.find("reset at ") {
        let rest = &body[idx + "reset at ".len()..];
        let token: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == ':' || *c == ' ')
            .take(19)
            .collect();
        let token = token.trim();
        if let Ok(dt) = NaiveDateTime::parse_from_str(token, "%Y-%m-%d %H:%M:%S") {
            let offset = FixedOffset::east_opt(8 * 3600).unwrap();
            let ts = offset.from_local_datetime(&dt).single().map(|d| d.timestamp())?;
            let now = Utc::now().timestamp();
            if ts > now - 60 && ts < now + 30 * 86400 {
                return Some(ts);
            }
            return None;
        }
    }
    if let Some(idx) = body.to_lowercase().find("reset") {
        let rest = &body[idx..];
        for part in rest.split(|c: char| c == '"' || c == '\'' || c == ' ' || c == ',') {
            if part.len() >= 20 && part.contains('T') && (part.ends_with('Z') || part.contains('+')) {
                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&part[..part.len().min(25)]) {
                    return Some(dt.timestamp());
                }
            }
        }
    }
    None
}

pub fn quota_error_message(tier: &str, model: &str, reset_at: Option<i64>) -> Value {
    let reset_text = reset_at
        .map(|ts| {
            let tz = FixedOffset::east_opt(8 * 3600).unwrap();
            chrono::DateTime::<Utc>::from_timestamp(ts, 0)
                .map(|d| d.with_timezone(&tz).format("%Y-%m-%d %H:%M:%S +0800").to_string())
                .unwrap_or_default()
        })
        .unwrap_or_else(|| "稍后（5小时窗口滚动刷新）".to_string());
    json!({
        "error": {
            "code": "AccountQuotaExceeded",
            "type": "TooManyRequests",
            "message": format!("所有 {tier} 档额度池上 {model} 的额度均已耗尽（已检查台账中全部订阅和公用 API）。预计重置时间：{reset_text}。如需临时降级到更低档位，请在 Laura 中点击「本次临时降级」后重试。"),
            "reset_at": reset_at,
            "tier": tier,
            "model": model,
        }
    })
}
