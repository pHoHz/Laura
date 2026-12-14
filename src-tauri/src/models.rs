use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub expires_at: Option<String>,
    pub enabled: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    pub id: String,
    pub identity_id: String,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub api_key_enc: String,
    pub capabilities: String,
    pub enabled: bool,
    pub sort_order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pool {
    pub id: String,
    pub identity_id: String,
    pub channel_id: Option<String>,
    pub name: String,
    pub pool_type: String,
    pub cost_rank: i32,
    pub window_5h_limit: i64,
    pub window_week_limit: i64,
    pub window_month_limit: i64,
    pub exhausted_until: Option<i64>,
    pub enabled: bool,
    pub sort_order: i32,
    pub remote_5h_ratio: Option<f64>,
    pub remote_week_ratio: Option<f64>,
    pub remote_month_ratio: Option<f64>,
    pub quota_synced_at: Option<i64>,
    pub remote_5h_reset: Option<i64>,
    pub remote_week_reset: Option<i64>,
    pub remote_balance: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub channel_id: String,
    pub pool_id: String,
    pub model: String,
    pub display_name: String,
    pub tier: String,
    pub strengths: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityBundle {
    pub identity: Identity,
    pub channels: Vec<Channel>,
    pub pools: Vec<Pool>,
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IdentityInput {
    pub id: Option<String>,
    pub name: String,
    pub vendor: String,
    pub expires_at: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChannelInput {
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub capabilities: Option<String>,
    pub enabled: bool,
    pub sort_order: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PoolInput {
    pub id: Option<String>,
    pub channel_id: Option<String>,
    pub name: String,
    pub pool_type: String,
    pub cost_rank: i32,
    pub window_5h_limit: i64,
    pub window_week_limit: i64,
    pub window_month_limit: i64,
    pub enabled: bool,
    pub sort_order: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelInput {
    pub id: Option<String>,
    pub pool_id: String,
    pub model: String,
    pub display_name: String,
    pub tier: String,
    pub strengths: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub has_key: bool,
    pub key_preview: String,
    pub capabilities: String,
    pub enabled: bool,
    pub sort_order: i32,
    pub pools: Vec<PoolView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IdentityView {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub expires_at: Option<String>,
    pub enabled: bool,
    pub created_at: String,
    pub channels: Vec<ChannelView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolView {
    pub id: String,
    pub name: String,
    pub pool_type: String,
    pub cost_rank: i32,
    pub window_5h_limit: i64,
    pub window_week_limit: i64,
    pub window_month_limit: i64,
    pub exhausted_until: Option<i64>,
    pub enabled: bool,
    pub sort_order: i32,
    pub remote_5h_ratio: Option<f64>,
    pub remote_week_ratio: Option<f64>,
    pub remote_month_ratio: Option<f64>,
    pub quota_synced_at: Option<i64>,
    pub remote_balance: Option<f64>,
    pub tokens_5h: i64,
    pub tokens_week: i64,
    pub window_5h_pct: f64,
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolUsage {
    pub pool_id: String,
    pub identity_name: String,
    pub channel_name: String,
    pub pool_name: String,
    pub pool_type: String,
    pub tokens_5h: i64,
    pub tokens_week: i64,
    pub tokens_month: i64,
    pub limit_5h: i64,
    pub limit_week: i64,
    pub limit_month: i64,
    pub exhausted_until: Option<i64>,
    pub window_5h_pct: f64,
    pub remote_5h_ratio: Option<f64>,
    pub remote_week_ratio: Option<f64>,
    pub remote_month_ratio: Option<f64>,
    pub quota_synced_at: Option<i64>,
    pub remote_5h_reset: Option<i64>,
    pub remote_week_reset: Option<i64>,
    pub remote_balance: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSummary {
    pub total_calls: i64,
    pub total_tokens: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub by_pool: Vec<PoolUsage>,
    pub recent_logs: Vec<UsageLog>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageLog {
    pub id: String,
    pub identity_id: String,
    pub pool_id: String,
    pub identity_name: String,
    pub pool_name: String,
    pub model: String,
    pub source: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub created_at: i64,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrategyWeights {
    pub cost: f64,
    pub smart: f64,
    pub speed: f64,
    pub stable: f64,
}

impl Default for StrategyWeights {
    fn default() -> Self {
        Self { cost: 1.0, smart: 1.0, speed: 1.0, stable: 1.0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub gateway_port: u16,
    pub gateway_token: String,
    #[serde(alias = "secretary_asset_id")]
    pub secretary_identity_id: Option<String>,
    pub secretary_channel_id: Option<String>,
    pub secretary_model: Option<String>,
    pub auto_approve_simple: bool,
    #[serde(default = "default_strategy")]
    pub routing_strategy: String,
    #[serde(default)]
    pub strategy_weights: StrategyWeights,
}

fn default_strategy() -> String {
    "balanced".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            gateway_port: 18787,
            gateway_token: "local-router-key".to_string(),
            secretary_identity_id: None,
            secretary_channel_id: None,
            secretary_model: None,
            auto_approve_simple: false,
            routing_strategy: default_strategy(),
            strategy_weights: StrategyWeights::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RoutePreviewItem {
    pub identity_name: String,
    pub channel_name: String,
    pub channel_kind: String,
    pub pool_name: String,
    pub model: String,
    pub tier: String,
    pub score: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanStep {
    pub title: String,
    pub instruction: String,
    pub identity_id: String,
    pub channel_id: String,
    pub pool_id: String,
    pub identity_name: String,
    pub channel_name: String,
    pub pool_name: String,
    pub model: String,
    pub tier: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub title: String,
    pub identity_name: String,
    pub channel_name: String,
    pub pool_name: String,
    pub model: String,
    pub output: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectInput {
    pub id: Option<String>,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowNode {
    pub id: String,
    pub task_id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub spec: String,
    pub depth: i32,
    pub status: String,
    pub channel_id: String,
    pub model: String,
    pub worker_label: String,
    pub output: String,
    pub review_note: String,
    pub attempts: i32,
    pub sort_order: i32,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskPlan {
    pub id: String,
    pub goal: String,
    #[serde(default)]
    pub project_id: String,
    pub steps: Vec<PlanStep>,
    pub status: String,
    pub results: Vec<StepResult>,
    pub created_at: i64,
    #[serde(default)]
    pub nodes: Vec<WorkflowNode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelProfile {
    pub model: String,
    pub default_tier: String,
    pub default_strengths: String,
    pub default_cost_rank: i32,
    pub vendor: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GatewayStatus {
    pub running: bool,
    pub port: u16,
    pub base_url: String,
    pub downgrade_until: Option<i64>,
}
