mod bridge;
mod crypto;
mod db;
mod gateway;
mod models;
mod protocol;
mod quota;
mod router;
mod secretary;
mod workflow;
mod workspace;

use chrono::Utc;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{atomic::AtomicBool, Arc};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager, State,
};

use db::Db;
use models::{
    ChannelInput, GatewayStatus, IdentityInput, IdentityView, ModelInput, ModelProfile, PoolInput,
    Project, ProjectInput, Settings, TaskPlan, UsageSummary,
};

pub fn log_debug(msg: &str) {
    let dir = db::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("debug.log");
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {}", chrono::Utc::now().to_rfc3339(), msg);
    }
}

#[derive(Clone)]
pub struct AppState {
    pub app: Option<tauri::AppHandle>,
    pub db: Arc<Db>,
    pub http: reqwest::Client,
    pub sticky: Arc<Mutex<HashMap<u64, (String, i64)>>>,
    pub downgrade_until: Arc<Mutex<Option<i64>>>,
    pub bridge_lock: Arc<tokio::sync::Mutex<()>>,
    pub task_aborts: Arc<Mutex<HashMap<String, Arc<tokio::sync::Notify>>>>,
    pub pending_approvals: Arc<Mutex<HashMap<String, (String, tokio::sync::oneshot::Sender<bool>)>>>,
}

pub struct AppRuntime {
    pub state: AppState,
    pub running: Arc<AtomicBool>,
}

#[tauri::command]
fn list_identities(state: State<'_, AppRuntime>) -> Result<Vec<IdentityView>, String> {
    state.state.db.list_identities_view()
}

#[tauri::command]
fn save_identity(state: State<'_, AppRuntime>, input: IdentityInput) -> Result<String, String> {
    state.state.db.upsert_identity(input)
}

#[tauri::command]
fn delete_identity(state: State<'_, AppRuntime>, id: String) -> Result<(), String> {
    state.state.db.delete_identity(&id)
}

#[tauri::command]
fn save_pool(state: State<'_, AppRuntime>, identity_id: String, input: PoolInput) -> Result<String, String> {
    state.state.db.save_pool(&identity_id, input)
}

#[tauri::command]
fn delete_pool(state: State<'_, AppRuntime>, id: String) -> Result<(), String> {
    state.state.db.delete_pool(&id)
}

#[tauri::command]
fn save_channel(state: State<'_, AppRuntime>, identity_id: String, input: ChannelInput) -> Result<String, String> {
    state.state.db.save_channel(&identity_id, input)
}

#[tauri::command]
fn delete_channel(state: State<'_, AppRuntime>, id: String) -> Result<(), String> {
    state.state.db.delete_channel(&id)
}

#[tauri::command]
fn save_model(state: State<'_, AppRuntime>, channel_id: String, input: ModelInput) -> Result<String, String> {
    state.state.db.save_model(&channel_id, input)
}

#[tauri::command]
fn delete_model(state: State<'_, AppRuntime>, id: String) -> Result<(), String> {
    state.state.db.delete_model(&id)
}

#[tauri::command]
async fn test_channel(state: State<'_, AppRuntime>, id: String) -> Result<Value, String> {
    secretary::test_channel(&state.state, &id).await
}

#[tauri::command]
fn get_usage_summary(state: State<'_, AppRuntime>) -> Result<UsageSummary, String> {
    state.state.db.usage_summary()
}

#[tauri::command]
fn get_settings(state: State<'_, AppRuntime>) -> Result<Settings, String> {
    state.state.db.get_settings()
}

#[tauri::command]
fn save_settings(state: State<'_, AppRuntime>, settings: Settings) -> Result<(), String> {
    state.state.db.save_settings(&settings)
}

#[tauri::command]
fn gateway_status(state: State<'_, AppRuntime>) -> GatewayStatus {
    gateway::status(&state.state, &state.running)
}

#[tauri::command]
async fn start_gateway(state: State<'_, AppRuntime>) -> Result<u16, String> {
    let settings = state.state.db.get_settings()?;
    gateway::start_server(state.state.clone(), &settings, state.running.clone()).await
}

#[tauri::command]
fn grant_downgrade_permit(state: State<'_, AppRuntime>, minutes: Option<i64>) -> Result<GatewayStatus, String> {
    let mins = minutes.unwrap_or(10).clamp(1, 120);
    *state.state.downgrade_until.lock() = Some(Utc::now().timestamp() + mins * 60);
    Ok(gateway::status(&state.state, &state.running))
}

#[tauri::command]
async fn plan_task(state: State<'_, AppRuntime>, goal: String, project_id: Option<String>) -> Result<TaskPlan, String> {
    secretary::plan_task(&state.state, &goal, project_id.as_deref()).await
}

#[tauri::command]
fn list_projects(state: State<'_, AppRuntime>) -> Result<Vec<Project>, String> {
    state.state.db.list_projects()
}

#[tauri::command]
fn save_project(state: State<'_, AppRuntime>, input: ProjectInput) -> Result<String, String> {
    state.state.db.save_project(input)
}

#[tauri::command]
fn delete_project(state: State<'_, AppRuntime>, id: String) -> Result<(), String> {
    state.state.db.delete_project(&id)
}

#[tauri::command]
async fn run_task(state: State<'_, AppRuntime>, task_id: String) -> Result<TaskPlan, String> {
    let is_new = state
        .state
        .db
        .get_task(&task_id)?
        .map(|t| t.results.is_empty() && t.nodes.is_empty())
        .unwrap_or(false);
    if is_new {
        workflow::run_workflow(&state.state, &task_id).await
    } else {
        secretary::run_task(&state.state, &task_id).await
    }
}

#[tauri::command]
fn abort_task(state: State<'_, AppRuntime>, task_id: String) -> Result<bool, String> {
    if let Some(n) = state.state.task_aborts.lock().get(&task_id) {
        n.notify_one();
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
async fn insert_step(state: State<'_, AppRuntime>, task_id: String, instruction: String) -> Result<TaskPlan, String> {
    let was_running = state
        .state
        .db
        .get_task(&task_id)?
        .map(|t| t.status == "running")
        .unwrap_or(false);
    let plan = secretary::insert_step(&state.state, &task_id, &instruction).await?;
    if !was_running {
        let st = state.state.clone();
        let tid = task_id.clone();
        tauri::async_runtime::spawn(async move {
            let is_new = st.db.get_task(&tid).ok().flatten().map(|t| t.results.is_empty() && t.nodes.is_empty()).unwrap_or(false);
            if is_new {
                let _ = workflow::run_workflow(&st, &tid).await;
            } else {
                let _ = secretary::run_task(&st, &tid).await;
            }
        });
    }
    Ok(plan)
}

#[tauri::command]
fn fork_task(state: State<'_, AppRuntime>, task_id: String) -> Result<TaskPlan, String> {
    secretary::fork_task(&state.state, &task_id)
}

#[tauri::command]
fn respond_approval(state: State<'_, AppRuntime>, approval_id: String, approved: bool) -> Result<bool, String> {
    if let Some((_, tx)) = state.state.pending_approvals.lock().remove(&approval_id) {
        let _ = tx.send(approved);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
fn list_tasks(state: State<'_, AppRuntime>) -> Result<Vec<TaskPlan>, String> {
    state.state.db.list_tasks()
}

#[tauri::command]
fn get_task(state: State<'_, AppRuntime>, id: String) -> Result<Option<TaskPlan>, String> {
    state.state.db.get_task(&id)
}

#[tauri::command]
async fn sync_web_quota(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let v = bridge::run_bridge(&state.state, "kimi_web.mjs", &["sync-quota"]).await?;
    if v["ok"].as_bool() == Some(true) {
        if let Some(pct) = v["total_used_pct"].as_f64() {
            let ratio = pct / 100.0;
            let now = Utc::now().timestamp();
            let _ = state.state.db.update_remote_quota("seed-kimi-sub", None, None, Some(ratio), None, now, None, None);
            if let Some(exp) = v["expires_at"].as_str() {
                let _ = state.state.db.set_identity_expiry("seed-kimi-code", exp);
            }
        }
    }
    Ok(v)
}

#[tauri::command]
async fn open_web_login(state: State<'_, AppRuntime>, vendor: Option<String>) -> Result<Value, String> {
    let script = if vendor.as_deref() == Some("DeepSeek") { "deepseek_web.mjs" } else { "kimi_web.mjs" };
    bridge::run_bridge(&state.state, script, &["login"]).await
}

#[tauri::command]
async fn sync_quotas(state: State<'_, AppRuntime>) -> Result<Value, String> {
    quota::sync_all(&state.state).await
}

#[tauri::command]
fn preview_routes(state: State<'_, AppRuntime>, alias: String) -> Result<Vec<models::RoutePreviewItem>, String> {
    router::preview_routes(&state.state.db, &alias)
}

#[tauri::command]
fn get_model_profiles() -> Vec<ModelProfile> {
    router::builtin_profiles()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let db = Db::init().map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            let settings = db.get_settings().map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            let state = AppState {
                app: Some(app.handle().clone()),
                db: Arc::new(db),
                http: reqwest::Client::builder()
                    .pool_idle_timeout(std::time::Duration::from_secs(60))
                    .build()?,
                sticky: Arc::new(Mutex::new(HashMap::new())),
                downgrade_until: Arc::new(Mutex::new(None)),
                bridge_lock: Arc::new(tokio::sync::Mutex::new(())),
                task_aborts: Arc::new(Mutex::new(HashMap::new())),
                pending_approvals: Arc::new(Mutex::new(HashMap::new())),
            };
            let running = Arc::new(AtomicBool::new(false));
            tauri::async_runtime::block_on(gateway::start_server(
                state.clone(),
                &settings,
                running.clone(),
            ))
            .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            app.manage(AppRuntime { state: state.clone(), running });

            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                loop {
                    if let Err(e) = quota::sync_all(&state).await {
                        log_debug(&format!("quota sync failed: {e}"));
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(300)).await;
                }
            });

            let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出（停止网关）", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Laura")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "quit" => app.exit(0),
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            if w.is_visible().unwrap_or(false) {
                                let _ = w.hide();
                            } else {
                                let _ = w.show();
                                let _ = w.set_focus();
                            }
                        }
                    }
                })
                .build(app)?;
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_identities,
            save_identity,
            delete_identity,
            save_channel,
            delete_channel,
            save_pool,
            delete_pool,
            save_model,
            delete_model,
            test_channel,
            get_usage_summary,
            get_settings,
            save_settings,
            gateway_status,
            start_gateway,
            grant_downgrade_permit,
            plan_task,
            run_task,
            abort_task,
            insert_step,
            fork_task,
            respond_approval,
            list_tasks,
            get_task,
            list_projects,
            save_project,
            delete_project,
            sync_quotas,
            sync_web_quota,
            open_web_login,
            preview_routes,
            get_model_profiles,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
