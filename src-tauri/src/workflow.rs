use chrono::Utc;
use serde_json::Value;
use std::collections::VecDeque;

use crate::db::Db;
use crate::models::{StepResult, TaskPlan, WorkflowNode};
use crate::router::{select_candidates, RequestFeatures};
use crate::secretary::{call_model, run_work_order};
use crate::AppState;

const MAX_DEPTH: i32 = 3;
const MAX_ATTEMPTS: i32 = 3;

fn new_node(task_id: &str, parent_id: Option<String>, title: &str, spec: &str, depth: i32, sort: i32) -> WorkflowNode {
    WorkflowNode {
        id: uuid::Uuid::new_v4().to_string(),
        task_id: task_id.to_string(),
        parent_id,
        title: title.to_string(),
        spec: spec.to_string(),
        depth,
        status: "pending".into(),
        channel_id: String::new(),
        model: String::new(),
        worker_label: "待分配".into(),
        output: String::new(),
        review_note: String::new(),
        attempts: 0,
        sort_order: sort,
        updated_at: Utc::now().timestamp(),
    }
}

fn emit(state: &AppState, task_id: &str) {
    if let (Some(app), Ok(Some(plan))) = (&state.app, state.db.get_task(task_id)) {
        use tauri::Emitter;
        let _ = app.emit("task://progress", &plan);
    }
}

fn is_aborted(abort: &std::sync::Arc<tokio::sync::Notify>) -> bool {
    use futures_util::FutureExt;
    abort.notified().now_or_never().is_some()
}

fn touch(state: &AppState, db: &Db, node: &mut WorkflowNode, status: &str) {
    node.status = status.to_string();
    node.updated_at = Utc::now().timestamp();
    let _ = db.upsert_node(node);
    emit(state, &node.task_id);
}

async fn decompose_node(
    state: &AppState,
    root_goal: &str,
    parent_ctx: &str,
    node: &WorkflowNode,
    project_path: &str,
    catalog: &str,
) -> Option<Vec<(String, String)>> {
    let planner = select_candidates(&state.db, "auto", &RequestFeatures {
        has_tools: true, est_input_tokens: 6000, wants_reasoning: true, sample: "拆解".into(),
    }, true, None).ok()?
        .into_iter()
        .find(|c| c.channel.kind == "api")?;
    let sys = r#"你是项目总控台的拆解器。判断当前节点应该「直接执行」还是「继续拆成 2~3 个有独立上下文的子工作流节点」。
规则：
1. 只有节点包含多个相对独立、可分别交付和验收的部分时才拆（例如"叫醒闹钟"可拆成"计时模块"和"叫醒提醒模块"）。
2. 如果节点本身已经足够具体、一次执行就能完成并验收，不要硬拆。
3. 每个子节点必须给出自包含的规格说明（目标、边界、交付物、验收标准）。
4. 只输出 JSON：{"split": true|false, "children": [{"title":"子节点名","spec":"独立上下文与验收标准"}]}"#;
    let user = format!(
        "项目总目标：{root_goal}\n父级上下文：{parent_ctx}\n当前节点：{} — {}\n项目目录：{project_path}\n可用渠道摘要：\n{}",
        node.title, node.spec, &catalog[..catalog.len().min(2500)]
    );
    let (raw, _, _) = call_model(state, &planner.identity, &planner.channel, &planner.model.model, sys, &user, 2048).await.ok()?;
    let cleaned = raw.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    let v: Value = serde_json::from_str(cleaned).ok()?;
    if v["split"].as_bool() != Some(true) {
        return None;
    }
    let arr = v["children"].as_array()?;
    let children: Vec<(String, String)> = arr
        .iter()
        .filter_map(|c| {
            let t = c.get("title")?.as_str()?.trim().to_string();
            let s = c.get("spec")?.as_str()?.trim().to_string();
            if t.is_empty() || s.is_empty() { None } else { Some((t, s)) }
        })
        .take(3)
        .collect();
    if children.len() >= 2 { Some(children) } else { None }
}

async fn review_node(
    state: &AppState,
    root_goal: &str,
    parent_ctx: &str,
    node: &WorkflowNode,
    exclude_channel: &str,
) -> (bool, String) {
    let reviewer = select_candidates(&state.db, "auto-pro", &RequestFeatures {
        has_tools: false, est_input_tokens: 4000, wants_reasoning: true, sample: "审查".into(),
    }, true, None).ok()
        .and_then(|mut v| {
            if v.len() > 1 && v[0].channel.id == exclude_channel {
                let x = v.remove(1);
                v.insert(0, x);
            }
            v.into_iter().next()
        });
    let Some(rev) = reviewer else {
        return (true, "无独立审查模型可用，默认通过".into());
    };
    let sys = r#"你是项目总控台的品控审查员。对照「父级项目目的」和「子节点规格」，审查子节点的交付成果是否合格。
只输出 JSON：{"approved": true|false, "reason":"一句话审查意见", "merge_summary":"若合格，写一段 80 字内可并入父级项目的成果摘要"}"#;
    let out_brief: String = node.output.chars().take(3500).collect();
    let user = format!(
        "父级项目目的：{root_goal}\n父级上下文：{parent_ctx}\n子节点「{}」规格：{}\n子节点交付成果：\n{out_brief}",
        node.title, node.spec
    );
    if let Ok((raw, _, _)) = call_model(state, &rev.identity, &rev.channel, &rev.model.model, sys, &user, 1024).await {
        let cleaned = raw.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
        if let Ok(v) = serde_json::from_str::<Value>(cleaned) {
            let ok = v["approved"].as_bool().unwrap_or(true);
            let reason = v["reason"].as_str().unwrap_or("").to_string();
            let summary = v["merge_summary"].as_str().unwrap_or("").to_string();
            return (ok, if ok && !summary.is_empty() { format!("{reason}｜并入摘要：{summary}") } else { reason });
        }
    }
    (true, "审查模型未返回结构化意见，按交付摘要通过".into())
}

pub async fn run_workflow(state: &AppState, task_id: &str) -> Result<TaskPlan, String> {
    let abort = std::sync::Arc::new(tokio::sync::Notify::new());
    state.task_aborts.lock().insert(task_id.to_string(), abort.clone());

    let mut plan = state.db.get_task(task_id)?.ok_or("任务不存在")?;
    plan.status = "running".to_string();
    state.db.save_task(&plan)?;

    let project_path = state
        .db
        .list_projects()
        .ok()
        .and_then(|ps| ps.into_iter().find(|p| p.id == plan.project_id))
        .map(|p| p.path)
        .unwrap_or_default();
    let catalog = crate::secretary::build_catalog(&state.db).unwrap_or_else(|_| "（无渠道目录）".into());

    let mut all_nodes = state.db.list_nodes(task_id)?;
    if all_nodes.is_empty() {
        let root = new_node(task_id, None, &plan.goal, &plan.goal, 0, 0);
        state.db.upsert_node(&root)?;
        all_nodes.push(root.clone());
        for (idx, s) in plan.steps.iter().enumerate() {
            let child = new_node(task_id, Some(root.id.clone()), &s.title, &s.instruction, 1, idx as i32);
            state.db.upsert_node(&child)?;
            all_nodes.push(child);
        }
        if !plan.steps.is_empty() {
            let mut r = root.clone();
            r.status = "waiting_children".into();
            state.db.upsert_node(&r)?;
        }
    }
    emit(state, task_id);

    let mut queue: VecDeque<String> = all_nodes
        .iter()
        .filter(|n| n.status == "pending" || n.status == "reassign")
        .map(|n| n.id.clone())
        .collect();

    while let Some(nid) = queue.pop_front() {
        if is_aborted(&abort) {
            break;
        }
        let nodes = state.db.list_nodes(task_id)?;
        let Some(mut node) = nodes.iter().find(|n| n.id == nid).cloned() else { continue };
        if node.status == "merged" || node.status == "done" {
            continue;
        }

        let parent_ctx = node
            .parent_id
            .as_ref()
            .and_then(|pid| nodes.iter().find(|n| &n.id == pid))
            .map(|p| format!("父节点「{}」：{}\n父节点已并入成果：{}", p.title, p.spec, p.review_note))
            .unwrap_or_else(|| format!("根项目目标：{}", plan.goal));

        if node.depth < MAX_DEPTH && node.attempts == 0 {
            touch(state, &state.db, &mut node, "decomposing");
            if let Some(children) = decompose_node(state, &plan.goal, &parent_ctx, &node, &project_path, &catalog).await {
                let existing = state.db.list_nodes(task_id)?.len() as i32;
                for (idx, (ct, cs)) in children.into_iter().enumerate() {
                    let child = new_node(task_id, Some(node.id.clone()), &ct, &cs, node.depth + 1, existing + idx as i32);
                    state.db.upsert_node(&child)?;
                    queue.push_back(child.id);
                }
                touch(state, &state.db, &mut node, "waiting_children");
                continue;
            }
        }

        let mut finished_node = false;
        while node.attempts < MAX_ATTEMPTS && !finished_node {
            if is_aborted(&abort) {
                break;
            }
            node.attempts += 1;
            let feat = RequestFeatures {
                has_tools: !project_path.is_empty(),
                est_input_tokens: (node.spec.len() / 3) as i64 + 1500,
                wants_reasoning: node.depth == 0,
                sample: node.spec.clone(),
            };
            let cands = select_candidates(&state.db, "auto", &feat, true, None).unwrap_or_default();
            let pick = if node.attempts > 1 {
                cands.into_iter().find(|c| c.channel.id != node.channel_id && c.channel.kind == "api")
                    .or_else(|| select_candidates(&state.db, "auto-pro", &feat, true, None).ok()?.into_iter().next())
            } else {
                cands.into_iter().next()
            };
            let Some(cand) = pick else {
                touch(state, &state.db, &mut node, "failed");
                node.review_note = "没有可用渠道执行该节点".into();
                break;
            };

            node.channel_id = cand.channel.id.clone();
            node.model = cand.model.model.clone();
            node.worker_label = format!("{} / {} · {}", cand.identity.name, cand.channel.name, cand.model.model);
            touch(state, &state.db, &mut node, "running");

            let user = format!(
                "【项目总目标】{}\n【父级上下文】{}\n【你的独立工作单：{}】\n{}\n{}",
                plan.goal, parent_ctx, node.title, node.spec,
                if node.review_note.is_empty() { String::new() } else { format!("【上次审查未通过意见，请针对性改进】{}", node.review_note) }
            );
            let res = run_work_order(state, &cand.identity, &cand.channel, &cand.model.model, &project_path, &user, task_id, &abort).await;
            let pool = &cand.pool;
            match res {
                Ok((text, p, c)) => {
                    crate::gateway::record_usage(&state.db, &cand.identity, pool, &cand.model.model, "workflow", p, c, "ok", "node");
                    node.output = text;
                    touch(state, &state.db, &mut node, "reviewing");
                    let (approved, note) = review_node(state, &plan.goal, &parent_ctx, &node, &cand.channel.id).await;
                    node.review_note = note;
                    if approved {
                        touch(state, &state.db, &mut node, "merged");
                        finished_node = true;
                    } else {
                        touch(state, &state.db, &mut node, "reassign");
                    }
                }
                Err(e) if e == "已强制结束" => {
                    touch(state, &state.db, &mut node, "aborted");
                    break;
                }
                Err(e) => {
                    crate::gateway::record_usage(&state.db, &cand.identity, pool, &cand.model.model, "workflow", 0, 0, "error", &e);
                    node.review_note = format!("执行出错：{}", &e[..e.len().min(200)]);
                    touch(state, &state.db, &mut node, "reassign");
                }
            }
        }
    }

    let mut final_nodes = state.db.list_nodes(task_id)?;
    for depth in (0..=MAX_DEPTH).rev() {
        for i in 0..final_nodes.len() {
            if final_nodes[i].depth == depth && final_nodes[i].status == "waiting_children" {
                let kids: Vec<&WorkflowNode> = final_nodes
                    .iter()
                    .filter(|k| k.parent_id.as_deref() == Some(final_nodes[i].id.as_str()))
                    .collect();
                if !kids.is_empty() && kids.iter().all(|k| k.status == "merged") {
                    let summary = format!("全部 {} 个子节点已验收并向上合并", kids.len());
                    final_nodes[i].status = "merged".into();
                    final_nodes[i].review_note = summary;
                    final_nodes[i].updated_at = Utc::now().timestamp();
                    let _ = state.db.upsert_node(&final_nodes[i]);
                }
            }
        }
    }
    emit(state, task_id);
    let mut merged_summaries: Vec<String> = final_nodes
        .iter()
        .filter(|n| n.parent_id.is_some() && n.status == "merged")
        .map(|n| format!("- {}：{}", n.title, n.review_note))
        .collect();
    if let Some(root) = final_nodes.iter().find(|n| n.parent_id.is_none()) {
        if !root.output.is_empty() {
            merged_summaries.insert(0, format!("- 根节点交付：{}", root.output.chars().take(300).collect::<String>()));
        }
    }
    let mut plan = state.db.get_task(task_id)?.ok_or("任务不存在")?;
    plan.results = vec![StepResult {
        title: "工作流汇总".into(),
        identity_name: "项目总控台".into(),
        channel_name: "workflow".into(),
        pool_name: String::new(),
        model: "multi-agent".into(),
        output: if merged_summaries.is_empty() { "工作流已中止，暂无已合并成果".into() } else { merged_summaries.join("\n") },
        error: None,
    }];
    plan.status = if is_aborted(&abort) { "aborted".into() } else { "done".into() };
    state.db.save_task(&plan)?;
    state.task_aborts.lock().remove(task_id);
    if let Some(app) = &state.app {
        use tauri::Emitter;
        let _ = app.emit("task://done", &plan);
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use crate::models::{ChannelInput, IdentityInput, ModelInput, PoolInput};
    use std::sync::Arc;

    #[tokio::test]
    async fn workflow_grows_children_and_merges_upward() {
        let db = Arc::new(Db::init_in_memory().unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(|axum::Json(body): axum::Json<Value>| async move {
                let sys = body["messages"][0]["content"].as_str().unwrap_or("");
                let content = if sys.contains("拆解器") {
                    if body["messages"][1]["content"].as_str().unwrap_or("").contains("当前节点：计时模块")
                        || body["messages"][1]["content"].as_str().unwrap_or("").contains("当前节点：叫醒模块")
                    {
                        json!({"split": false, "children": []}).to_string()
                    } else {
                        json!({"split": true, "children": [
                            {"title": "计时模块", "spec": "实现倒计时"},
                            {"title": "叫醒模块", "spec": "实现到点提醒"}
                        ]}).to_string()
                    }
                } else if sys.contains("品控审查员") {
                    json!({"approved": true, "reason": "符合父级要求", "merge_summary": "已完成"}).to_string()
                } else {
                    "节点交付完成".to_string()
                };
                axum::Json(json!({
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": content}}],
                    "usage": {"prompt_tokens": 10, "completion_tokens": 5}
                }))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, mock).await.unwrap(); });

        db.upsert_identity(IdentityInput {
            id: Some("wf-idn".into()), name: "Test".into(), vendor: "Test".into(), expires_at: None, enabled: true,
        }).unwrap();
        db.save_channel("wf-idn", ChannelInput {
            id: Some("wf-ch".into()), name: "Mock API".into(), kind: "api".into(),
            base_url: format!("http://{addr}/v1"), api_key: Some("k".into()), capabilities: Some("chat".into()),
            enabled: true, sort_order: 0,
        }).unwrap();
        db.save_pool("wf-idn", PoolInput {
            id: Some("wf-pool".into()), channel_id: Some("wf-ch".into()), name: "Pool".into(),
            pool_type: "metered".into(), cost_rank: 1, window_5h_limit: 0, window_week_limit: 0,
            window_month_limit: 0, enabled: true, sort_order: 0,
        }).unwrap();
        db.save_model("wf-ch", ModelInput {
            id: Some("wf-m".into()), pool_id: "wf-pool".into(), model: "mock-model".into(),
            display_name: "Mock".into(), tier: "standard".into(), strengths: "general,code".into(), enabled: true,
        }).unwrap();

        let plan = TaskPlan {
            id: "wf-task".into(), goal: "做一个叫醒闹钟".into(), project_id: "proj-default".into(),
            steps: vec![], status: "pending".into(), results: vec![], created_at: Utc::now().timestamp(), nodes: vec![],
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

        let final_plan = tokio::time::timeout(std::time::Duration::from_secs(10), run_workflow(&state, "wf-task"))
            .await
            .expect("workflow should finish")
            .unwrap();
        let nodes = state.db.list_nodes("wf-task").unwrap();
        assert_eq!(nodes.len(), 3, "expected 1 root + 2 children, got {nodes:?}");
        for n in &nodes {
            assert_eq!(n.status, "merged", "node {} should be merged, note={}", n.title, n.review_note);
        }
        assert!(final_plan.results[0].output.contains("计时模块"));
        assert!(final_plan.results[0].output.contains("叫醒模块"));
    }
}
