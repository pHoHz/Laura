import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface ModelEntry {
  id: string;
  channel_id: string;
  pool_id: string;
  model: string;
  display_name: string;
  tier: string;
  strengths: string;
  enabled: boolean;
}

export interface PoolView {
  id: string;
  name: string;
  pool_type: string;
  cost_rank: number;
  window_5h_limit: number;
  window_week_limit: number;
  window_month_limit: number;
  exhausted_until: number | null;
  enabled: boolean;
  sort_order: number;
  remote_5h_ratio: number | null;
  remote_week_ratio: number | null;
  remote_month_ratio: number | null;
  quota_synced_at: number | null;
  remote_balance: number | null;
  tokens_5h: number;
  tokens_week: number;
  window_5h_pct: number;
  models: ModelEntry[];
}

export interface ChannelView {
  id: string;
  name: string;
  kind: string;
  base_url: string;
  has_key: boolean;
  key_preview: string;
  capabilities: string;
  enabled: boolean;
  sort_order: number;
  pools: PoolView[];
}

export interface IdentityView {
  id: string;
  name: string;
  vendor: string;
  expires_at: string | null;
  enabled: boolean;
  created_at: string;
  channels: ChannelView[];
}

export interface IdentityInput {
  id?: string | null;
  name: string;
  vendor: string;
  expires_at?: string | null;
  enabled: boolean;
}

export interface ChannelInput {
  id?: string | null;
  name: string;
  kind: string;
  base_url: string;
  api_key?: string | null;
  capabilities?: string | null;
  enabled: boolean;
  sort_order: number;
}

export interface PoolInput {
  id?: string | null;
  channel_id?: string | null;
  name: string;
  pool_type: string;
  cost_rank: number;
  window_5h_limit: number;
  window_week_limit: number;
  window_month_limit: number;
  enabled: boolean;
  sort_order: number;
}

export interface ModelInput {
  id?: string | null;
  pool_id: string;
  model: string;
  display_name: string;
  tier: string;
  strengths: string;
  enabled: boolean;
}

export interface PoolUsage {
  pool_id: string;
  identity_name: string;
  channel_name: string;
  pool_name: string;
  pool_type: string;
  tokens_5h: number;
  tokens_week: number;
  tokens_month: number;
  limit_5h: number;
  limit_week: number;
  limit_month: number;
  exhausted_until: number | null;
  window_5h_pct: number;
  remote_5h_ratio: number | null;
  remote_week_ratio: number | null;
  remote_month_ratio: number | null;
  quota_synced_at: number | null;
  remote_5h_reset: number | null;
  remote_week_reset: number | null;
  remote_balance: number | null;
}

export interface UsageLog {
  id: string;
  identity_name: string;
  pool_name: string;
  model: string;
  source: string;
  prompt_tokens: number;
  completion_tokens: number;
  created_at: number;
  status: string;
}

export interface UsageSummary {
  total_calls: number;
  total_tokens: number;
  prompt_tokens: number;
  completion_tokens: number;
  by_pool: PoolUsage[];
  recent_logs: UsageLog[];
}

export interface Settings {
  gateway_port: number;
  gateway_token: string;
  secretary_identity_id: string | null;
  secretary_channel_id: string | null;
  secretary_model: string | null;
  auto_approve_simple: boolean;
  routing_strategy: string;
  strategy_weights: { cost: number; smart: number; speed: number; stable: number };
}

export interface RoutePreviewItem {
  identity_name: string;
  channel_name: string;
  channel_kind: string;
  pool_name: string;
  model: string;
  tier: string;
  score: number;
}

export interface GatewayStatus {
  running: boolean;
  port: number;
  base_url: string;
  downgrade_until: number | null;
}

export interface PlanStep {
  title: string;
  instruction: string;
  identity_id: string;
  channel_id: string;
  pool_id: string;
  identity_name: string;
  channel_name: string;
  pool_name: string;
  model: string;
  tier: string;
  reason: string;
}

export interface StepResult {
  title: string;
  identity_name: string;
  channel_name: string;
  pool_name: string;
  model: string;
  output: string;
  error: string | null;
}

export interface Project {
  id: string;
  name: string;
  path: string;
  created_at: number;
}

export interface WorkflowNode {
  id: string;
  task_id: string;
  parent_id: string | null;
  title: string;
  spec: string;
  depth: number;
  status: string;
  channel_id: string;
  model: string;
  worker_label: string;
  output: string;
  review_note: string;
  attempts: number;
  sort_order: number;
  updated_at: number;
}

export interface TaskPlan {
  id: string;
  goal: string;
  project_id: string;
  steps: PlanStep[];
  status: string;
  results: StepResult[];
  created_at: number;
  nodes: WorkflowNode[];
}

export interface ModelProfile {
  model: string;
  default_tier: string;
  default_strengths: string;
  default_cost_rank: number;
  vendor: string;
}

export const api = {
  listIdentities: () => invoke<IdentityView[]>("list_identities"),
  saveIdentity: (input: IdentityInput) => invoke<string>("save_identity", { input }),
  deleteIdentity: (id: string) => invoke<void>("delete_identity", { id }),
  saveChannel: (identityId: string, input: ChannelInput) => invoke<string>("save_channel", { identityId, input }),
  deleteChannel: (id: string) => invoke<void>("delete_channel", { id }),
  savePool: (identityId: string, input: PoolInput) => invoke<string>("save_pool", { identityId, input }),
  deletePool: (id: string) => invoke<void>("delete_pool", { id }),
  saveModel: (channelId: string, input: ModelInput) => invoke<string>("save_model", { channelId, input }),
  deleteModel: (id: string) => invoke<void>("delete_model", { id }),
  testChannel: (id: string) =>
    invoke<{ ok: boolean; latency_ms: number; reply?: string; error?: string }>("test_channel", { id }),
  usageSummary: () => invoke<UsageSummary>("get_usage_summary"),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  gatewayStatus: () => invoke<GatewayStatus>("gateway_status"),
  grantDowngrade: (minutes = 10) => invoke<GatewayStatus>("grant_downgrade_permit", { minutes }),
  planTask: (goal: string, projectId?: string) => invoke<TaskPlan>("plan_task", { goal, projectId: projectId ?? null }),
  listProjects: () => invoke<Project[]>("list_projects"),
  saveProject: (input: { id?: string | null; name: string; path: string }) => invoke<string>("save_project", { input }),
  deleteProject: (id: string) => invoke<void>("delete_project", { id }),
  runTask: (taskId: string) => invoke<TaskPlan>("run_task", { taskId }),
  abortTask: (taskId: string) => invoke<boolean>("abort_task", { taskId }),
  insertStep: (taskId: string, instruction: string) => invoke<TaskPlan>("insert_step", { taskId, instruction }),
  forkTask: (taskId: string) => invoke<TaskPlan>("fork_task", { taskId }),
  respondApproval: (approvalId: string, approved: boolean) => invoke<boolean>("respond_approval", { approvalId, approved }),
  listTasks: () => invoke<TaskPlan[]>("list_tasks"),
  getTask: (id: string) => invoke<TaskPlan | null>("get_task", { id }),
  syncQuotas: () =>
    invoke<{ synced_pools: number; details: { identity: string; ok: boolean; limit_5h_used_pct?: number; limit_7d_used_pct?: number; balance_cny?: number; error?: string }[] }>("sync_quotas"),
  syncWebQuota: () =>
    invoke<{ ok: boolean; code?: string; error?: string; total_used_pct?: number; code_5h_used_pct?: number; code_7d_used_pct?: number; expires_at?: string }>("sync_web_quota"),
  openWebLogin: (vendor?: string) => invoke<{ ok: boolean; error?: string }>("open_web_login", { vendor: vendor ?? null }),
  previewRoutes: (alias: string) => invoke<RoutePreviewItem[]>("preview_routes", { alias }),
  modelProfiles: () => invoke<ModelProfile[]>("get_model_profiles"),
  onEvent: <T>(name: string, cb: (payload: T) => void) =>
    listen<T>(name, (e) => cb(e.payload)),
};
