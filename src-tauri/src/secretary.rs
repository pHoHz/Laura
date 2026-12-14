use chrono::Utc;
use serde_json::{json, Value};
use tauri::Emitter;

use crate::db::Db;
use crate::models::{Channel, Identity, PlanStep, StepResult, TaskPlan};
use crate::protocol::{anthropic_resp_to_openai, extract_usage, openai_req_to_anthropic};
use crate::router::{select_candidates, RequestFeatures};
use crate::AppState;

pub async fn call_model(
    state: &AppState,
    identity: &Identity,
    channel: &Channel,
    model: &str,
    system: &str,
    user: &str,
    max_tokens: i64,
) -> Result<(String, i64, i64), String> {
    let prompt = if system.trim().is_empty() {
        user.to_string()
    } else {
        format!("{system}\n\n{user}")
    };

    if channel.kind == "web-bridge" {
        let (script, mode) = if identity.vendor == "DeepSeek" {
            ("deepseek_web.mjs", if model == "ds-web-think" { "think" } else { "chat" })
        } else {
            let m = match model {
                "web-k28" => "k28",
                "web-k31-pro" => "k31-pro",
                "web-k3" => "k3",
                _ => "fast",
            };
            ("kimi_web.mjs", m)
        };
        let v = crate::bridge::run_bridge(state, script, &["ask", "--mode", mode, "--prompt", &prompt]).await?;
        if v["ok"].as_bool() == Some(true) {
            let text = v["text"].as_str().unwrap_or("").to_string();
            return Ok((text, 0, 0));
        }
        return Err(v["error"].as_str().unwrap_or("浏览器桥执行失败").to_string());
    }

    let key = crate::crypto::decrypt(&channel.api_key_enc)?;
    let base = channel.base_url.trim_end_matches('/');
    let mut req = json!({
        "model": model,
        "max_tokens": max_tokens,
        "stream": false,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ]
    });
    let mut last_err = String::new();
    let mut val: Value = Value::Null;
    let mut ok = false;
    for attempt in 0..2 {
        let resp = if channel.kind == "anthropic" {
            let body = openai_req_to_anthropic(&req, model);
            state
                .http
                .post(crate::gateway::anthropic_url(base))
                .header("x-api-key", &key)
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .timeout(std::time::Duration::from_secs(120))
                .send()
                .await
                .map_err(|e| e.to_string())?
        } else {
            let mut rb = state
                .http
                .post(crate::gateway::openai_url(base, "chat/completions"));
            if !key.trim().is_empty() {
                rb = rb.header("Authorization", format!("Bearer {key}"));
            }
            rb.json(&req)
                .timeout(std::time::Duration::from_secs(120))
                .send()
                .await
                .map_err(|e| e.to_string())?
        };
        let status = resp.status().as_u16();
        val = resp.json().await.map_err(|e| format!("响应解析失败：{e}"))?;
        if (200..300).contains(&status) {
            ok = true;
            break;
        }
        let msg = val.to_string();
        let lower = msg.to_lowercase();
        if attempt == 0 && status == 400 && (lower.contains("temperature") || lower.contains("top_p")) {
            if let Some(obj) = req.as_object_mut() {
                obj.remove("temperature");
                obj.remove("top_p");
            }
            continue;
        }
        if crate::router::is_quota_error(status, &msg) {
            let until = crate::router::parse_reset_time(&msg).unwrap_or(Utc::now().timestamp() + 5 * 3600);
            if let Ok((_, _, pools, models)) = state.db.get_channel(&channel.id) {
                if let Some(p) = pools.iter().find(|p| models.iter().any(|m| m.pool_id == p.id && m.model == model)) {
                    let _ = state.db.set_pool_exhausted(&p.id, Some(until));
                }
            }
        }
        last_err = format!("上游错误 {status}：{}", &msg[..msg.len().min(300)]);
        break;
    }
    if !ok {
        return Err(last_err);
    }
    let (p, c) = extract_usage(&val);
    let text = if channel.kind == "anthropic" {
        anthropic_resp_to_openai(&val)["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .to_string()
    } else {
        val["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string()
    };
    if text.is_empty() {
        return Err(format!("模型返回空内容：{val}"));
    }
    Ok((text, p, c))
}

pub(crate) fn build_catalog(db: &Db) -> Result<String, String> {
    let now = Utc::now().timestamp();
    let mut lines = Vec::new();
    for b in db.list_bundles_raw()? {
        let idn = &b.identity;
        if !idn.enabled {
            continue;
        }
        lines.push(format!("账号「{}」(id={})", idn.name, idn.id));
        for ch in b.channels.iter().filter(|c| c.enabled) {
            let is_keyless = ch.base_url.contains("api.kilo.ai") || ch.base_url.contains("kepler.ai.cloud.ovh.net") || ch.base_url.contains("oai.aihorde.net");
            if ch.kind == "api" && ch.api_key_enc.is_empty() && !is_keyless {
                continue;
            }
            if !ch.capabilities.split(',').any(|c| c.trim() == "chat") {
                continue;
            }
            let kind_label = if ch.kind == "web-bridge" {
                "网页浏览器桥(扣月度池/免费，不占 Code 窗口，仅适合对话/文案任务)"
            } else {
                "API 直连(适合编程与重任务)"
            };
            lines.push(format!("  渠道「{}」(channel_id={}) [{}]", ch.name, ch.id, kind_label));
            for p in b.pools.iter().filter(|p| p.channel_id.as_deref() == Some(ch.id.as_str())) {
                if !p.enabled {
                    continue;
                }
                let exhausted = p.exhausted_until.map(|ts| ts > now).unwrap_or(false);
                let used5h = db.window_tokens(&p.id, now - 5 * 3600).unwrap_or(0);
                let remote = match (p.remote_5h_ratio, p.remote_week_ratio, p.remote_balance) {
                    (Some(r5), Some(rw), _) => format!("官方5h={:.0}%/7天={:.0}%", r5 * 100.0, rw * 100.0),
                    (_, _, Some(bal)) => format!("余额=¥{bal:.2}"),
                    _ => format!("本地5h已用={used5h}"),
                };
                let models_desc: Vec<String> = b
                    .models
                    .iter()
                    .filter(|m| m.channel_id == ch.id && m.pool_id == p.id && m.enabled)
                    .map(|m| format!("{}({}/{})", m.model, m.tier, if m.strengths.is_empty() { "通用" } else { &m.strengths }))
                    .collect();
                if models_desc.is_empty() {
                    continue;
                }
                lines.push(format!(
                    "    └─ 池「{}」(pool_id={}) 成本={} {} 状态={} | 模型: {}",
                    p.name, p.id, p.cost_rank, remote,
                    if exhausted { "额度已耗尽" } else { "可用" },
                    models_desc.join(", ")
                ));
            }
        }
    }
    if lines.is_empty() {
        return Err("台账中还没有可用渠道，请先在「资产台账」配置 API Key 或网页登录".into());
    }
    Ok(lines.join("\n"))
}

fn pick_secretary_asset(state: &AppState, settings: &crate::models::Settings) -> Result<(Identity, Channel, String), String> {
    if let Some(id) = &settings.secretary_identity_id {
        if let Ok(b) = state.db.get_bundle(id) {
            let ch = settings
                .secretary_channel_id
                .as_ref()
                .and_then(|cid| b.channels.iter().find(|c| &c.id == cid))
                .or_else(|| b.channels.iter().find(|c| c.kind == "api" && !c.api_key_enc.is_empty()));
            if let Some(ch) = ch {
                if ch.kind == "web-bridge" {
                    return Err("网页桥接渠道不能作为秘书大脑，请选择 API 渠道".into());
                }
                let m = settings
                    .secretary_model
                    .clone()
                    .filter(|m| !m.is_empty())
                    .or_else(|| b.models.iter().find(|m| m.channel_id == ch.id && m.enabled).map(|m| m.model.clone()));
                if let Some(model) = m {
                    return Ok((b.identity, ch.clone(), model));
                }
            }
        }
    }
    let features = RequestFeatures { has_tools: true, est_input_tokens: 8000, wants_reasoning: true, sample: "任务规划".into() };
    let cands: Vec<_> = select_candidates(&state.db, "auto", &features, false, None)?
        .into_iter()
        .filter(|c| c.channel.kind == "api")
        .collect();
    let cand = cands.first().ok_or("没有可用 API 渠道作为秘书大脑，请先配置 API Key")?;
    Ok((cand.identity.clone(), cand.channel.clone(), cand.model.model.clone()))
}

pub async fn plan_task(state: &AppState, goal: &str, project_id: Option<&str>) -> Result<TaskPlan, String> {
    let settings = state.db.get_settings()?;
    let catalog = build_catalog(&state.db)?;
    let (sec_identity, sec_channel, sec_model) = pick_secretary_asset(state, &settings)?;
    let project_id = project_id.unwrap_or("proj-default");
    let project_ctx = state
        .db
        .list_projects()
        .ok()
        .and_then(|ps| ps.into_iter().find(|p| p.id == project_id))
        .map(|p| if p.path.is_empty() { format!("当前项目：{}", p.name) } else { format!("当前项目：{}（工作目录：{}）", p.name, p.path) })
        .unwrap_or_default();
    let system = r#"你是项目总控台的规划器。把用户目标拆成 1~4 张「自包含工作单」，分派给台账中最合适的账号、渠道与模型执行。
原则：
1. 每张工作单必须自包含：写清要做什么、涉及哪些文件/模块、验收标准是什么。执行模型拿不到聊天记录，禁止写"根据上一步对话继续"这类依赖聊天上下文的指令。
2. 需要读写代码/跑测试的工作单分给 API 直连渠道（支持工具调用）；纯文案/调研/方案可分给免费网页桥或经济模型。
3. 绝不推荐状态为「额度已耗尽」的池；按特长与成本分配，复杂架构给 pro，简单杂活给免费/经济模型。
4. 只输出 JSON 数组，不要输出任何多余文字或 Markdown 代码块。格式：
[{"title":"工作单名","instruction":"自包含的完整工作单指令","worker_tier":"pro|standard|economy 或具体模型名","channel_id":"优先指定的channel_id（可选，空字符串表示自动选）","reason":"分配理由"}]"#;
    let user = format!("{project_ctx}\n\n可用账号、渠道与模型台账：\n{catalog}\n\n用户目标：\n{goal}");
    let (raw, p, c) = call_model(state, &sec_identity, &sec_channel, &sec_model, system, &user, 4096).await?;
    if let Ok((_, _, pools, models)) = state.db.get_channel(&sec_channel.id) {
        if let Some(pool) = pools.iter().find(|p| models.iter().any(|m| m.channel_id == sec_channel.id && m.pool_id == p.id && m.model == sec_model)) {
            crate::gateway::record_usage(&state.db, &sec_identity, pool, &sec_model, "secretary", p, c, "ok", "plan");
        }
    }

    let cleaned = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    let arr: Vec<Value> = serde_json::from_str(cleaned)
        .map_err(|e| format!("秘书未返回合法 JSON：{e}；原文：{cleaned}"))?;

    let mut steps = Vec::new();
    for item in arr {
        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("子任务").to_string();
        let instruction = item.get("instruction").and_then(|v| v.as_str()).unwrap_or(goal).to_string();
        let worker = item.get("worker_tier").and_then(|v| v.as_str()).unwrap_or("standard").to_string();
        let reason = item.get("reason").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let prefer_ch = item.get("channel_id").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        let prefer_pool = prefer_ch
            .and_then(|cid| state.db.get_channel(cid).ok())
            .and_then(|(_, _, pools, _)| pools.first().map(|p| p.id.clone()));

        let model_query = match worker.as_str() {
            "pro" => "auto-pro",
            "economy" => "auto-fast",
            "standard" => "auto",
            m => m,
        };
        let features = RequestFeatures {
            has_tools: instruction.contains("代码") || instruction.contains("重构"),
            est_input_tokens: (instruction.len() / 3) as i64 + 2000,
            wants_reasoning: worker == "pro",
            sample: instruction.clone(),
        };
        let mut cands = select_candidates(&state.db, model_query, &features, false, prefer_pool.as_deref())?;
        if let Some(cid) = prefer_ch {
            if let Some(pos) = cands.iter().position(|c| c.channel.id == cid) {
                let chosen = cands.remove(pos);
                cands.insert(0, chosen);
            }
        }
        let cand = cands.first().ok_or_else(|| format!("步骤「{title}」找不到可用渠道"))?;
        steps.push(PlanStep {
            title,
            instruction,
            identity_id: cand.identity.id.clone(),
            channel_id: cand.channel.id.clone(),
            pool_id: cand.pool.id.clone(),
            identity_name: cand.identity.name.clone(),
            channel_name: cand.channel.name.clone(),
            pool_name: cand.pool.name.clone(),
            model: cand.model.model.clone(),
            tier: cand.model.tier.clone(),
            reason,
        });
    }
    if steps.is_empty() {
        return Err("秘书没有产出任何步骤".into());
    }
    let plan = TaskPlan {
        id: uuid::Uuid::new_v4().to_string(),
        goal: goal.to_string(),
        project_id: project_id.to_string(),
        steps,
        status: "pending".to_string(),
        results: Vec::new(),
        created_at: Utc::now().timestamp(),
        nodes: Vec::new(),
    };
    state.db.save_task(&plan)?;
    Ok(plan)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_work_order(
    state: &AppState,
    identity: &Identity,
    channel: &Channel,
    model: &str,
    project_path: &str,
    user: &str,
    task_id: &str,
    abort: &std::sync::Arc<tokio::sync::Notify>,
) -> Result<(String, i64, i64), String> {
    let use_tools = channel.kind == "api"
        && channel.kind != "anthropic"
        && !project_path.trim().is_empty()
        && !channel.base_url.contains("oai.aihorde.net");

    let sys = if use_tools {
        format!(
            "你是项目总控台派出的执行工程师。工作目录：{project_path}。\n\
             规则：1) 只能在该目录内操作；2) 先用 list_files / read_file 了解现状，再用 write_file 完成工作单要求的修改；\
             3) 修改后尽量用 run_command 运行测试或编译检查验证；4) 完成后必须调用 finish 工具提交交付报告（完成了什么、改动文件列表、验证结果）。\
             只处理本张工作单范围内的事，不要复述背景。"
        )
    } else {
        "你是项目总控台派出的执行模型。根据工作单直接给出高质量、可直接使用的交付物，不要复述任务背景。".to_string()
    };

    if !use_tools {
        let r = tokio::select! {
            r = call_model(state, identity, channel, model, &sys, user, 8192) => r,
            _ = abort.notified() => Err("已强制结束".into()),
        };
        return r;
    }

    let key = crate::crypto::decrypt(&channel.api_key_enc)?;
    let url = crate::gateway::openai_url(&channel.base_url, "chat/completions");
    let mut messages = vec![
        json!({"role": "system", "content": sys}),
        json!({"role": "user", "content": user}),
    ];
    let tools = crate::workspace::tool_definitions();
    let mut total_p = 0i64;
    let mut total_c = 0i64;
    let mut last_text = String::new();

    for _round in 0..12 {
        if _round == 9 {
            messages.push(json!({
                "role": "user",
                "content": "系统提示：工具轮次即将耗尽，请立即停止继续探索，基于已有结果直接调用 finish 提交交付报告。"
            }));
        }
        let mut rb = state
            .http
            .post(&url)
            .json(&json!({
                "model": model,
                "messages": messages,
                "tools": tools,
                "tool_choice": "auto",
                "max_tokens": 8192,
                "stream": false,
            }))
            .timeout(std::time::Duration::from_secs(120));
        if !key.trim().is_empty() {
            rb = rb.header("Authorization", format!("Bearer {key}"));
        }
        let resp = tokio::select! {
            r = rb.send() => r.map_err(|e| format!("请求失败：{e}"))?,
            _ = abort.notified() => return Err("已强制结束".into()),
        };
        let status = resp.status().as_u16();
        let val: Value = resp.json().await.map_err(|e| format!("解析响应失败：{e}"))?;
        if !(200..300).contains(&status) {
            let msg = val.to_string();
            if crate::router::is_quota_error(status, &msg) {
                return Err(format!("额度/限流错误 {status}：{}", &msg[..msg.len().min(200)]));
            }
            return Err(format!("上游错误 {status}：{}", &msg[..msg.len().min(300)]));
        }
        let (p, c) = extract_usage(&val);
        total_p += p;
        total_c += c;
        let msg = val["choices"][0]["message"].clone();
        if msg.is_null() {
            return Err(format!("上游返回缺少 message：{val}"));
        }
        if let Some(t) = msg.get("content").and_then(|v| v.as_str()) {
            if !t.trim().is_empty() {
                last_text = t.to_string();
            }
        }
        let tool_calls = msg.get("tool_calls").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        messages.push(msg.clone());
        if tool_calls.is_empty() {
            return Ok((if last_text.is_empty() { "已完成".into() } else { last_text }, total_p, total_c));
        }
        for tc in tool_calls {
            let id = tc.get("id").and_then(|v| v.as_str()).unwrap_or("call_1");
            let name = tc.get("function").and_then(|f| f.get("name")).and_then(|v| v.as_str()).unwrap_or("");
            let args: Value = tc
                .get("function")
                .and_then(|f| f.get("arguments"))
                .and_then(|a| a.as_str())
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(json!({}));
            let result = tokio::select! {
                r = crate::workspace::execute_tool(state, task_id, project_path, name, &args) => r,
                _ = abort.notified() => return Err("已强制结束".into()),
            };
            if name == "finish" {
                let report = args.get("report").and_then(|v| v.as_str()).unwrap_or(&last_text).to_string();
                return Ok((report, total_p, total_c));
            }
            let content = match result {
                Ok(s) => s,
                Err(e) => format!("工具执行错误：{e}"),
            };
            messages.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
        }
    }
    Ok((if last_text.is_empty() { "达到最大工具轮次，已停止".into() } else { last_text }, total_p, total_c))
}

pub async fn run_task(state: &AppState, task_id: &str) -> Result<TaskPlan, String> {
    let abort = std::sync::Arc::new(tokio::sync::Notify::new());
    state.task_aborts.lock().insert(task_id.to_string(), abort.clone());

    let mut plan = state.db.get_task(task_id)?.ok_or("任务不存在")?;
    plan.status = "running".to_string();
    state.db.save_task(&plan)?;
    if let Some(app) = &state.app { let _ = app.emit("task://progress", &plan); }

    let project_path = state
        .db
        .list_projects()
        .ok()
        .and_then(|ps| ps.into_iter().find(|p| p.id == plan.project_id))
        .map(|p| p.path)
        .unwrap_or_default();
    let mut context = plan.results.iter()
        .filter(|r| r.error.is_none())
        .map(|r| {
            let brief: String = r.output.chars().take(500).collect();
            format!("\n- [{}] 交付摘要：{}\n", r.title, brief)
        })
        .collect::<String>();
    let mut i = plan.results.len();
    let mut aborted = false;

    loop {
        let mut latest = match state.db.get_task(task_id) {
            Ok(Some(p)) => p,
            _ => break,
        };
        if i >= latest.steps.len() {
            plan = latest;
            break;
        }
        let step = latest.steps[i].clone();
        let (identity, channel, pools, _) = match state.db.get_channel(&step.channel_id) {
            Ok(v) => v,
            Err(e) => {
                latest.results.push(StepResult {
                    title: step.title, identity_name: step.identity_name, channel_name: step.channel_name,
                    pool_name: step.pool_name, model: step.model, output: String::new(), error: Some(e),
                });
                state.db.save_task(&latest)?;
                i += 1;
                continue;
            }
        };
        let pool = pools.iter().find(|p| p.id == step.pool_id).cloned().unwrap_or_else(|| pools[0].clone());
        let user = if context.is_empty() {
            format!("项目总目标：{}\n\n本张工作单：{}", latest.goal, step.instruction)
        } else {
            format!("项目总目标：{}\n\n已完成工作单摘要（中央状态）：\n{}\n本张工作单：{}", latest.goal, context, step.instruction)
        };

        let outcome = run_work_order(state, &identity, &channel, &step.model, &project_path, &user, task_id, &abort).await;

        match outcome {
            Err(e) if e == "已强制结束" => {
                aborted = true;
                plan = state.db.get_task(task_id)?.unwrap_or(latest);
                break;
            }
            Ok((text, p, c)) => {
                crate::gateway::record_usage(&state.db, &identity, &pool, &step.model, "secretary", p, c, "ok", "step");
                let brief: String = text.chars().take(500).collect();
                context.push_str(&format!("\n- [{}] 交付摘要：{}\n", step.title, brief));
                latest.results.push(StepResult {
                    title: step.title,
                    identity_name: step.identity_name,
                    channel_name: step.channel_name,
                    pool_name: step.pool_name,
                    model: step.model,
                    output: text,
                    error: None,
                });
            }
            Err(e) => {
                crate::gateway::record_usage(&state.db, &identity, &pool, &step.model, "secretary", 0, 0, "error", &e);
                let mut recovered = false;
                if channel.kind == "api" {
                    let feat = RequestFeatures {
                        has_tools: !project_path.is_empty(),
                        est_input_tokens: (user.len() / 3) as i64 + 1000,
                        wants_reasoning: step.tier == "pro",
                        sample: step.instruction.clone(),
                    };
                    if let Ok(cands) = select_candidates(&state.db, "auto", &feat, true, None) {
                        if let Some(alt) = cands.into_iter().find(|c| c.pool.id != pool.id && c.channel.kind == "api") {
                            match run_work_order(state, &alt.identity, &alt.channel, &alt.model.model, &project_path, &user, task_id, &abort).await {
                                Ok((text, p, c)) => {
                                    crate::gateway::record_usage(&state.db, &alt.identity, &alt.pool, &alt.model.model, "secretary", p, c, "ok", "step_failover");
                                    let brief: String = text.chars().take(500).collect();
                                    context.push_str(&format!("\n- [{}] 交付摘要（已自动切换至 {}）：{}\n", &step.title, alt.channel.name, brief));
                                    latest.results.push(StepResult {
                                        title: step.title.clone(),
                                        identity_name: alt.identity.name,
                                        channel_name: alt.channel.name,
                                        pool_name: alt.pool.name,
                                        model: alt.model.model,
                                        output: text,
                                        error: None,
                                    });
                                    recovered = true;
                                }
                                Err(e2) if e2 == "已强制结束" => {
                                    aborted = true;
                                }
                                Err(_) => {}
                            }
                        }
                    }
                }
                if aborted {
                    plan = state.db.get_task(task_id)?.unwrap_or(latest);
                    break;
                }
                if !recovered {
                    latest.results.push(StepResult {
                        title: step.title,
                        identity_name: step.identity_name,
                        channel_name: step.channel_name,
                        pool_name: step.pool_name,
                        model: step.model,
                        output: String::new(),
                        error: Some(e),
                    });
                }
            }
        }
        i += 1;
        if let Ok(Some(fresh)) = state.db.get_task(task_id) {
            if fresh.steps.len() > latest.steps.len() {
                latest.steps = fresh.steps;
            }
        }
        latest.status = "running".to_string();
        state.db.save_task(&latest)?;
        if let Some(app) = &state.app { let _ = app.emit("task://progress", &latest); }
    }

    state.task_aborts.lock().remove(task_id);
    plan.status = if aborted {
        "aborted".to_string()
    } else if plan.results.iter().any(|r| r.error.is_some()) {
        "error".to_string()
    } else {
        "done".to_string()
    };
    state.db.save_task(&plan)?;
    if let Some(app) = &state.app { let _ = app.emit("task://done", &plan); }
    Ok(plan)
}

pub async fn insert_step(state: &AppState, task_id: &str, instruction: &str) -> Result<TaskPlan, String> {
    let mut plan = state.db.get_task(task_id)?.ok_or("任务不存在")?;
    let features = RequestFeatures {
        has_tools: instruction.contains("代码") || instruction.contains("重构"),
        est_input_tokens: (instruction.len() / 3) as i64 + 2000,
        wants_reasoning: false,
        sample: instruction.to_string(),
    };
    let cand = select_candidates(&state.db, "auto", &features, true, None)?
        .into_iter()
        .next()
        .ok_or("没有可用渠道执行插入指令")?;
    plan.steps.push(PlanStep {
        title: format!("追加指令 {}", plan.steps.len() + 1),
        instruction: instruction.to_string(),
        identity_id: cand.identity.id.clone(),
        channel_id: cand.channel.id.clone(),
        pool_id: cand.pool.id.clone(),
        identity_name: cand.identity.name.clone(),
        channel_name: cand.channel.name.clone(),
        pool_name: cand.pool.name.clone(),
        model: cand.model.model.clone(),
        tier: cand.model.tier.clone(),
        reason: "会话中插入的新指令".into(),
    });
    if plan.status != "running" {
        plan.status = "pending".to_string();
    }
    state.db.save_task(&plan)?;
    Ok(plan)
}

pub fn fork_task(state: &AppState, task_id: &str) -> Result<TaskPlan, String> {
    let src = state.db.get_task(task_id)?.ok_or("任务不存在")?;
    let forked = TaskPlan {
        id: uuid::Uuid::new_v4().to_string(),
        goal: format!("{}（分支）", src.goal.trim_end_matches("（分支）")),
        project_id: src.project_id.clone(),
        steps: src.steps.clone(),
        status: "done".to_string(),
        results: src.results.clone(),
        created_at: Utc::now().timestamp(),
        nodes: src.nodes.clone(),
    };
    state.db.save_task(&forked)?;
    Ok(forked)
}

pub async fn test_channel(state: &AppState, channel_id: &str) -> Result<Value, String> {
    let (identity, channel, pools, models) = state.db.get_channel(channel_id)?;
    if channel.kind == "api" && channel.api_key_enc.is_empty() {
        return Ok(json!({"ok": false, "latency_ms": 0, "error": "请先在编辑中填入该渠道的 API Key"}));
    }
    let model = if channel.kind == "web-bridge" {
        if identity.vendor == "DeepSeek" { "ds-web-chat".to_string() } else { "web-fast".to_string() }
    } else {
        let features = RequestFeatures { has_tools: false, est_input_tokens: 10, wants_reasoning: false, sample: String::new() };
        let cands = select_candidates(&state.db, "auto-fast", &features, true, None)?;
        cands
            .into_iter()
            .find(|c| c.channel.id == channel_id)
            .map(|c| c.model.model)
            .or_else(|| models.iter().find(|m| m.channel_id == channel_id && m.enabled).map(|m| m.model.clone()))
            .unwrap_or_else(|| "auto".into())
    };
    let pool = pools.iter().find(|p| models.iter().any(|m| m.pool_id == p.id && m.model == model)).cloned();
    let start = std::time::Instant::now();
    match call_model(state, &identity, &channel, &model, "你是助手", "只回复 ok", 48).await {
        Ok((text, p, c)) => {
            if let Some(pl) = &pool {
                crate::gateway::record_usage(&state.db, &identity, pl, &model, "probe", p, c, "ok", "health_check");
                let _ = state.db.set_pool_exhausted(&pl.id, None);
            }
            Ok(json!({
                "ok": true,
                "latency_ms": start.elapsed().as_millis(),
                "model": model,
                "reply": text,
            }))
        }
        Err(e) => {
            if let Some(pl) = &pool {
                crate::gateway::record_usage(&state.db, &identity, pl, &model, "probe", 0, 0, "error", &e);
            }
            Ok(json!({
                "ok": false,
                "latency_ms": start.elapsed().as_millis(),
                "error": e,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ChannelInput, IdentityInput, ModelInput, PoolInput};
    use std::sync::Arc;

    #[tokio::test]
    async fn insert_step_and_abort_mid_run() {
        let db = Arc::new(Db::init_in_memory().unwrap());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(|| async {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                axum::Json(json!({
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "slow-ok"}}],
                    "usage": {"prompt_tokens": 5, "completion_tokens": 2}
                }))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, mock).await.unwrap(); });

        db.upsert_identity(IdentityInput {
            id: Some("t-idn".into()), name: "Test".into(), vendor: "Test".into(), expires_at: None, enabled: true,
        }).unwrap();
        db.save_channel("t-idn", ChannelInput {
            id: Some("t-ch".into()), name: "Mock API".into(), kind: "api".into(),
            base_url: format!("http://{addr}/v1"), api_key: Some("k".into()), capabilities: Some("chat".into()),
            enabled: true, sort_order: 0,
        }).unwrap();
        db.save_pool("t-idn", PoolInput {
            id: Some("t-pool".into()), channel_id: Some("t-ch".into()), name: "Test Pool".into(),
            pool_type: "metered".into(), cost_rank: 1, window_5h_limit: 0, window_week_limit: 0,
            window_month_limit: 0, enabled: true, sort_order: 0,
        }).unwrap();
        db.save_model("t-ch", ModelInput {
            id: Some("t-m".into()), pool_id: "t-pool".into(), model: "slow-model".into(),
            display_name: "Slow".into(), tier: "standard".into(), strengths: "general".into(), enabled: true,
        }).unwrap();

        let mk_step = |title: &str| PlanStep {
            title: title.into(), instruction: "say ok".into(),
            identity_id: "t-idn".into(), channel_id: "t-ch".into(), pool_id: "t-pool".into(),
            identity_name: "Test".into(), channel_name: "Mock API".into(), pool_name: "Test Pool".into(),
            model: "slow-model".into(), tier: "standard".into(), reason: "test".into(),
        };
        let plan = TaskPlan {
            id: "t-task".into(), goal: "test abort".into(), project_id: "proj-default".into(),
            steps: vec![mk_step("s1"), mk_step("s2")], status: "pending".into(), results: vec![],
            created_at: Utc::now().timestamp(),
            nodes: vec![],
        };
        db.save_task(&plan).unwrap();

        let state = AppState {
            app: None,
            db: db.clone(),
            http: reqwest::Client::new(),
            sticky: Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new())),
            downgrade_until: Arc::new(parking_lot::Mutex::new(None)),
            bridge_lock: Arc::new(tokio::sync::Mutex::new(())),
            task_aborts: Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new())),
            pending_approvals: Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new())),
        };

        let st2 = state.clone();
        let runner = tokio::spawn(async move { run_task(&st2, "t-task").await });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        let updated = insert_step(&state, "t-task", "inserted mid-run instruction").await.unwrap();
        assert_eq!(updated.steps.len(), 3, "inserted step should be saved");

        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let t0 = std::time::Instant::now();
        let n = state.task_aborts.lock().get("t-task").cloned();
        assert!(n.is_some(), "abort notify should be registered while running");
        n.unwrap().notify_one();

        let final_plan = tokio::time::timeout(std::time::Duration::from_secs(2), runner)
            .await
            .expect("abort should finish quickly, not wait 3s upstream")
            .unwrap()
            .unwrap();
        assert!(t0.elapsed() < std::time::Duration::from_millis(1500));
        assert_eq!(final_plan.status, "aborted");
        assert_eq!(final_plan.steps.len(), 3, "in-flight save must not overwrite inserted step");
    }
}
