import "./styles.css";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ButlerConsoleData, ButlerConsoleHandlers, ButlerMessage, mountWorkflow3D, Workflow3DHandle,
} from "./workflow3d";
import {
  api, ChannelInput, GatewayStatus, IdentityInput, IdentityView, ModelInput, ModelProfile,
  PoolInput, Project, RoutePreviewItem, Settings, TaskPlan, UsageSummary, WorkflowNode,
} from "./api";

type View = "secretary" | "assets" | "usage" | "settings";

const STRENGTH_OPTIONS = [
  ["architecture", "架构设计"],
  ["refactor", "重构"],
  ["complex-code", "复杂代码"],
  ["review", "代码审查"],
  ["long-context", "长上下文"],
  ["agent", "Agent/工具"],
  ["code", "通用编码"],
  ["reasoning", "深度推理"],
  ["fast", "高速"],
  ["zh", "中文"],
  ["general", "通用"],
  ["cheap", "便宜"],
  ["free", "免费"],
];

const STRATEGY_OPTIONS: [string, string][] = [
  ["manual", "手动"],
  ["balanced", "均衡"],
  ["smartest", "最智能"],
  ["fastest", "最快"],
  ["stable", "最稳定"],
  ["cheapest", "最省钱"],
  ["custom", "自定义"],
];

const CHANNEL_TEMPLATES: Record<string, Partial<ChannelInput>> = {
  kimi_api: { name: "Kimi Code API", kind: "api", base_url: "https://api.kimi.com/coding/v1" },
  ds_api: { name: "DeepSeek 开放平台 API", kind: "api", base_url: "https://api.deepseek.com/v1" },
  volc_api: { name: "火山 Agent Plan API", kind: "api", base_url: "https://ark.cn-beijing.volces.com/api/plan/v3" },
  claude_api: { name: "Claude (Anthropic) API", kind: "anthropic", base_url: "https://api.anthropic.com" },
  kimi_web: { name: "Kimi 网页桥", kind: "web-bridge", base_url: "https://www.kimi.com" },
  ds_web: { name: "DeepSeek 网页桥", kind: "web-bridge", base_url: "https://chat.deepseek.com" },
  kilo_free: { name: "Kilo 免费网关", kind: "api", base_url: "https://api.kilo.ai/api/gateway/v1" },
  ovh_free: { name: "OVH 匿名推理", kind: "api", base_url: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1" },
};

const state = {
  view: "secretary" as View,
  identities: [] as IdentityView[],
  summary: null as UsageSummary | null,
  settings: null as Settings | null,
  gw: null as GatewayStatus | null,
  tasks: [] as TaskPlan[],
  plan: null as TaskPlan | null,
  profiles: [] as ModelProfile[],
  goalDraft: "",
  historyOpen: false,
  busy: false,
  statusText: "",
  quotaAlert: null as { reset_at: number | null } | null,
  editingChannel: null as { identityId: string; input: ChannelInput | null } | null,
  expandedChannels: new Set<string>(),
  selectedTags: new Set<string>(),
  selectedCaps: new Set<string>(["chat"]),
  routePreview: [] as RoutePreviewItem[],
  previewAlias: "auto",
  projects: [] as Project[],
  activeProjectId: "proj-default",
  spaceMenuOpen: false,
  spaceSearch: "",
  pendingApproval: null as { approval_id: string; task_id: string; command: string; reason: string } | null,
  wfViewMode: "3d" as "3d" | "list",
};

let wf3d: Workflow3DHandle | null = null;

function nodesFor3D(plan: TaskPlan | null): WorkflowNode[] {
  if (plan?.nodes?.length) return plan.nodes;
  return [{
    id: "preview-root",
    task_id: "preview",
    parent_id: null,
    title: plan?.goal ?? "新空间：在下方输入要做的东西",
    spec: plan?.goal ?? "同一个要做的东西在同一个 3D 空间里拆解生长；点左上角「切换空间」可跳到其他空间或新建空间。",
    depth: 0,
    status: plan?.status ?? "pending",
    channel_id: "",
    model: "",
    worker_label: plan ? "待分配" : "等待目标输入",
    output: "",
    review_note: "",
    attempts: 0,
    sort_order: 0,
    updated_at: Math.floor(Date.now() / 1000),
  }];
}

function buildConsoleData(): ButlerConsoleData {
  const p = state.plan;
  const hasPlan = !!p;
  const pending = p?.status === "pending";
  const running = p?.status === "running" || state.busy;
  const secIdn = state.settings?.secretary_identity_id
    ? state.identities.find((a) => a.id === state.settings!.secretary_identity_id)
    : undefined;
  const secCh = secIdn?.channels.find((c) => c.id === state.settings?.secretary_channel_id) ?? secIdn?.channels.find((c) => c.kind === "api");
  const secretaryName = secIdn && secCh ? `${secIdn.name}/${secCh.name}` : "自动选择";

  const messages: ButlerMessage[] = [];
  if (!p) {
    messages.push({ role: "butler", text: "欢迎来到新空间！在下方告诉我你要做的东西，我会拆解成子任务并安排算力。" });
  } else {
    messages.push({ role: "user", text: p.goal.replace(/\s+/g, " ").slice(0, 160) });
    if (p.nodes?.length) {
      const kids = p.nodes.filter((n) => n.parent_id);
      if (kids.length) {
        const done = kids.filter((n) => n.status === "merged").length;
        messages.push({ role: "butler", text: `已拆解 ${kids.length} 个子任务（已合并 ${done}/${kids.length}），正在派单与审查。` });
      }
      const latest = [...p.nodes].reverse().find((n) => n.review_note || n.output);
      if (latest) {
        const raw = (latest.review_note || latest.output).replace(/\s+/g, " ").slice(0, 140);
        messages.push({ role: "butler", text: `${latest.title.slice(0, 16)}：${raw}` });
      }
    } else if (p.steps.length) {
      messages.push({ role: "butler", text: `已制定 ${p.steps.length} 步执行计划${p.status === "pending" ? "，确认后开始执行。" : "。"}` });
      const lastErr = [...p.results].reverse().find((r) => r.error);
      if (lastErr?.error) messages.push({ role: "error", text: lastErr.error.replace(/\s+/g, " ").slice(0, 140) });
    }
    if (p.status === "done") messages.push({ role: "butler", text: "✓ 当前空间目标已完成。可继续追加指令，或点「⑂ 派生」开新空间。" });
    if (p.status === "aborted") messages.push({ role: "system", text: "■ 已强制结束，可继续输入新指令恢复。" });
  }

  return {
    draft: state.goalDraft,
    placeholder: running
      ? "执行中也可输入新指令，Enter 插入到当前空间…"
      : hasPlan ? "继续追加指令（Enter 发送，自动携带上下文）…" : "给管家下达目标…（Enter 生成计划，Shift+Enter 换行）",
    running,
    pending,
    hasPlan,
    statusText: state.busy ? state.statusText : "",
    strategy: state.settings?.routing_strategy ?? "cheapest",
    strategies: STRATEGY_OPTIONS,
    autoApprove: !!state.settings?.auto_approve_simple,
    secretaryName,
    messages,
    approval: state.pendingApproval && state.pendingApproval.task_id === p?.id
      ? { command: state.pendingApproval.command, reason: state.pendingApproval.reason }
      : null,
  };
}

async function applyStrategy(val: string) {
  if (!state.settings) return;
  const next: Settings = { ...state.settings, routing_strategy: val };
  await api.saveSettings(next);
  state.settings = next;
  if (state.wfViewMode === "3d" && wf3d && state.plan) {
    wf3d.update(nodesFor3D(state.plan), state.plan.goal, buildConsoleData());
  }
  const label = STRATEGY_OPTIONS.find(([k]) => k === val)?.[1] ?? val;
  toast(`已切换路由策略：${label}`);
}

async function respondCurrentApproval(ok: boolean) {
  if (!state.pendingApproval) return;
  await api.respondApproval(state.pendingApproval.approval_id, ok);
  state.pendingApproval = null;
  if (state.wfViewMode === "3d" && wf3d && state.plan) {
    wf3d.update(nodesFor3D(state.plan), state.plan.goal, buildConsoleData());
  } else {
    renderView();
  }
  toast(ok ? "已允许执行该命令" : "已拒绝该命令");
}

async function forkCurrentSpace() {
  if (!state.plan) return;
  try {
    const forked = await api.forkTask(state.plan.id);
    await refresh();
    state.plan = forked;
    state.goalDraft = "";
    renderShell();
    toast("已派生新空间，可在下方继续输入新指令");
    if (state.wfViewMode === "3d") wf3d?.setDraft("");
    else (document.getElementById("goal-input") as HTMLTextAreaElement)?.focus();
  } catch (e) { toast(String(e)); }
}

const consoleHandlers: ButlerConsoleHandlers = {
  onDraft: (text) => { state.goalDraft = text; },
  onSubmit: () => handleComposerSubmit(),
  onConfirmRun: () => { void doRun(); },
  onAbort: () => {
    if (!state.plan) return;
    void api.abortTask(state.plan.id).then((ok) => toast(ok ? "已发送强制结束信号，正在中断当前步骤…" : "任务已不在运行中"));
  },
  onFork: () => { void forkCurrentSpace(); },
  onStrategy: (val) => { void applyStrategy(val); },
  onAutoApprove: (val) => {
    if (!state.settings) return;
    state.settings.auto_approve_simple = val;
    void api.saveSettings(state.settings);
    toast(val ? "已开启简单任务自动执行" : "已关闭自动执行");
  },
  onApproval: (ok) => { void respondCurrentApproval(ok); },
  onRoamChange: (active) => {
    const btn = document.getElementById("btn-wf-roam");
    if (btn) {
      btn.classList.toggle("active", active);
      btn.textContent = active ? "🎮 漫游中 (Esc 退出)" : "🎮 沉浸漫游";
    }
  },
};

function sync3D(nodes: WorkflowNode[], goal: string) {
  requestAnimationFrame(() => {
    const el = document.getElementById("wf3d-container");
    if (!el) {
      wf3d?.dispose();
      wf3d = null;
      return;
    }
    if (!wf3d) wf3d = mountWorkflow3D(el, buildConsoleData(), consoleHandlers);
    wf3d.update(nodes, goal, buildConsoleData());
    wf3d.resize();
  });
}

function esc(s: unknown): string {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]!));
}

function fmtTs(ts?: number | null): string {
  if (!ts) return "";
  return new Date(ts * 1000).toLocaleString("zh-CN", { hour12: false });
}

function tierBadge(tier: string): string {
  const label = tier === "pro" ? "高档 Pro" : tier === "economy" ? "经济档" : "标准档";
  return `<span class="badge ${esc(tier)}">${label}</span>`;
}

function toast(msg: string) {
  const el = document.createElement("div");
  el.className = "toast";
  el.textContent = msg;
  document.body.appendChild(el);
  setTimeout(() => el.remove(), 2800);
}

function bar(pct: number, used: number, limit: number): string {
  if (limit <= 0) return `<span class="muted">未设上限 (${used.toLocaleString()})</span>`;
  const cls = pct >= 90 ? "danger" : pct >= 70 ? "warn" : "";
  return `<div class="progress"><div class="${cls}" style="width:${Math.min(100, pct)}%"></div></div><span class="muted">${used.toLocaleString()} / ${limit.toLocaleString()} (${pct}%)</span>`;
}

function relTime(ts: number): string {
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (diff < 60) return "刚刚";
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  if (diff < 30 * 86400) return `${Math.floor(diff / 86400)}d`;
  return new Date(ts * 1000).toLocaleDateString("zh-CN", { month: "numeric", day: "numeric" });
}

async function refresh() {
  const [identities, summary, settings, gw, tasks, profiles, projects] = await Promise.all([
    api.listIdentities(),
    api.usageSummary(),
    api.getSettings(),
    api.gatewayStatus(),
    api.listTasks(),
    api.modelProfiles(),
    api.listProjects(),
  ]);
  state.identities = identities;
  state.summary = summary;
  state.settings = settings;
  state.gw = gw;
  state.tasks = tasks;
  state.profiles = profiles;
  state.projects = projects;
  if (state.plan) {
    const fresh = tasks.find((t) => t.id === state.plan!.id);
    if (fresh) state.plan = fresh;
  }
}

function renderShell() {
  const app = document.getElementById("app")!;
  const gwOk = state.gw?.running;
  const nav: [View, string][] = [
    ["secretary", "秘书工作台"],
    ["assets", "资产台账"],
    ["usage", "用量统计"],
    ["settings", "网关与接入"],
  ];
  app.innerHTML = `
    <header class="topbar" data-tauri-drag-region>
      <div class="topbar-left" data-tauri-drag-region>
        <div class="topbar-brand" data-tauri-drag-region>✦ <span>Laura</span></div>
        <nav class="topbar-nav">
          ${nav.map(([v, label]) => `<button class="nav-tab ${state.view === v ? "active" : ""}" data-nav="${v}">${label}</button>`).join("")}
        </nav>
      </div>
      <div class="win-controls">
        <button class="win-btn" id="win-min" title="最小化">—</button>
        <button class="win-btn" id="win-max" title="最大化 / 还原">□</button>
        <button class="win-btn close" id="win-close" title="关闭（最小化到托盘）">×</button>
      </div>
    </header>
    <main class="main" id="main">
      ${state.quotaAlert ? renderQuotaBanner() : ""}
      <div id="view"></div>
    </main>
    <div id="modal"></div>
  `;
  app.querySelectorAll("[data-nav]").forEach((b) => {
    b.addEventListener("click", () => {
      state.view = (b as HTMLElement).dataset.nav as View;
      renderShell();
    });
  });
  const win = getCurrentWindow();
  document.getElementById("win-min")?.addEventListener("click", () => void win.minimize());
  document.getElementById("win-max")?.addEventListener("click", () => void win.toggleMaximize());
  document.getElementById("win-close")?.addEventListener("click", () => void win.hide());
  document.querySelector(".topbar")?.addEventListener("dblclick", (e) => {
    if ((e.target as HTMLElement).closest(".nav-tab, .win-btn")) return;
    void win.toggleMaximize();
  });
  bindBanner();
  renderView();
}

function renderQuotaBanner(): string {
  const reset = state.quotaAlert?.reset_at;
  return `
    <div class="banner">
      <div><strong>同档额度已全部耗尽。</strong>已检查所有订阅和公用 API。${reset ? `预计最早重置：${fmtTs(reset)}` : ""}<br/>
      <span class="muted">本次请求未被静默降级。如急需继续，可临时开放 10 分钟低档位降级权限（用完后自动恢复）。</span></div>
      <div class="actions">
        <button class="btn danger" id="btn-downgrade">本次临时降级</button>
        <button class="btn" id="btn-dismiss-alert">知道了</button>
      </div>
    </div>`;
}

function bindBanner() {
  document.getElementById("btn-downgrade")?.addEventListener("click", async () => {
    state.gw = await api.grantDowngrade(10);
    state.quotaAlert = null;
    toast("已开放 10 分钟临时降级权限，请重试刚才的请求");
    renderShell();
  });
  document.getElementById("btn-dismiss-alert")?.addEventListener("click", () => {
    state.quotaAlert = null;
    renderShell();
  });
}

function renderView() {
  wf3d?.dispose();
  wf3d = null;
  const main = document.getElementById("main")!;
  const isChat = state.view === "secretary";
  main.classList.toggle("chat-mode", isChat);
  main.querySelector(".banner")?.remove();
  if (state.quotaAlert) {
    main.insertAdjacentHTML("afterbegin", renderQuotaBanner());
  }
  bindBanner();
  const el = document.getElementById("view")!;
  el.style.cssText = isChat ? "display:flex;flex-direction:column;flex:1;min-height:0;" : "max-width:1180px;margin:0 auto;";
  if (isChat) renderSecretary(el);
  else if (state.view === "assets") renderAssets(el);
  else if (state.view === "usage") renderUsage(el);
  else {
    renderSettings(el);
    void loadRoutePreview();
  }
}

async function loadRoutePreview() {
  try {
    state.routePreview = await api.previewRoutes(state.previewAlias);
    const box = document.getElementById("route-preview-list");
    if (box) box.innerHTML = renderRoutePreviewRows();
  } catch { /* ignore */ }
}

function renderRoutePreviewRows(): string {
  if (state.routePreview.length === 0) return `<div class="empty">当前无可用候选渠道</div>`;
  return `<table class="model-table"><tbody>${state.routePreview.map((r, i) => `
    <tr>
      <td style="width:36px"><strong>#${i + 1}</strong></td>
      <td><strong>${esc(r.model)}</strong> ${tierBadge(r.tier)}<br/><span class="muted">${esc(r.identity_name)} / ${esc(r.channel_name)}</span></td>
      <td class="muted">${r.channel_kind === "web-bridge" ? "🌐 网页桥" : "API"}</td>
      <td style="text-align:right"><span class="badge">得分 ${r.score}</span></td>
    </tr>`).join("")}</tbody></table>`;
}

function spaceStatusMeta(t: TaskPlan): [string, string] {
  if (t.status === "running" || t.nodes?.some((n) => ["running", "decomposing", "reviewing", "reassign"].includes(n.status))) {
    return ["●", "#2563eb"];
  }
  if (t.status === "done") return ["✓", "#16a34a"];
  if (t.status === "aborted" || t.status === "error") return ["■", "#dc2626"];
  return ["○", "#94a3b8"];
}

function renderSecretary(el: HTMLElement) {
  const hasPlan = !!state.plan;
  const pending = state.plan?.status === "pending";
  const running = state.plan?.status === "running" || state.busy;
  const secIdn = state.settings?.secretary_identity_id
    ? state.identities.find((a) => a.id === state.settings!.secretary_identity_id)
    : undefined;
  const secCh = secIdn?.channels.find((c) => c.id === state.settings?.secretary_channel_id) ?? secIdn?.channels.find((c) => c.kind === "api");
  const secName = secIdn && secCh ? `${secIdn.name} / ${secCh.name}` : "自动选择 API 渠道";
  const examples = [
    ["设计并审查代码", "例如：设计一个带 SQLite 的待办 CLI，写出核心实现并做代码审查"],
    ["长文总结与改写", "例如：把一份长报告拆成摘要、要点清单和对外口径"],
    ["复杂问题推理", "例如：对比两种缓存方案的取舍，给出风险与落地建议"],
    ["简单杂活走免费模型", "例如：写 5 条产品介绍短文案，再翻译成英文"],
  ];
  const curPid = state.plan?.project_id || state.activeProjectId;
  const activeProj = state.projects.find((p) => p.id === curPid) ?? state.projects[0];
  const projNameOf = (pid: string) => state.projects.find((p) => p.id === (pid || "proj-default"))?.name ?? "默认项目";
  const spaces = [...state.tasks].sort((a, b) => b.created_at - a.created_at);
  const nodes = state.plan?.nodes ?? [];
  const mergedCount = nodes.filter((n) => n.status === "merged").length;
  el.innerHTML = `
    <div class="chat-shell">
      <div class="chat-main">
        <div class="chat-topbar">
          <div class="space-switcher">
            <button class="space-switch-btn" id="btn-space-switch" title="切换 3D 空间">
              <span class="space-ico">🌐</span>
              <span class="space-switch-text">
                <span class="space-switch-title">${state.plan ? esc(state.plan.goal.replace(/\s+/g, " ").slice(0, 36)) : "新空间（在下方输入目标）"}</span>
                <span class="space-switch-sub">${esc(activeProj?.name ?? "默认项目")} · 共 ${spaces.length} 个空间</span>
              </span>
              <span class="space-chevron">▾</span>
            </button>
            ${state.spaceMenuOpen ? `
              <div class="space-menu-mask" id="space-menu-mask"></div>
              <div class="space-menu" id="space-menu">
                <div class="space-menu-head">
                  <input id="space-search" placeholder="搜索要做的东西或目录…" value="${esc(state.spaceSearch)}" autocomplete="off" />
                  <button class="btn sm primary" id="btn-new-space-menu">+ 新空间</button>
                </div>
                <div class="space-menu-list" id="space-menu-list">
                  ${spaces.map((t) => {
                    const [ico, color] = spaceStatusMeta(t);
                    const hay = `${t.goal} ${projNameOf(t.project_id)}`.toLowerCase();
                    return `<button class="space-item ${state.plan?.id === t.id ? "active" : ""}" data-space="${esc(t.id)}" data-hay="${esc(hay)}">
                      <span class="space-item-dot" style="color:${color}">${ico}</span>
                      <span class="space-item-main">
                        <span class="space-item-title">${esc(t.goal.replace(/\s+/g, " ").slice(0, 52))}</span>
                        <span class="space-item-meta">📁 ${esc(projNameOf(t.project_id))} · ${t.nodes?.length ? `${t.nodes.length} 个节点` : `${t.steps.length} 个步骤`} · ${relTime(t.created_at)}</span>
                      </span>
                    </button>`;
                  }).join("") || '<div class="empty">还没有空间，点击「+ 新空间」开始</div>'}
                </div>
                <div class="space-menu-foot">
                  <div class="actions" style="gap:6px">
                    <button class="btn sm" id="btn-manage-proj">📁 当前目录</button>
                    <button class="btn sm" id="btn-add-proj">+ 新目录</button>
                  </div>
                  <span class="muted" style="font-size:11px">同一目标在同一空间生长</span>
                </div>
              </div>` : ""}
          </div>
          <div class="chat-topbar-actions">
            <button class="space-dir-btn" id="btn-space-dir" title="绑定/修改工作目录（管家读写代码与跑测试的沙箱范围）">📁 ${esc(activeProj?.path || "未绑定目录")}</button>
            <button class="btn sm primary" id="btn-new-task">+ 新空间</button>
            <div class="view-switch">
              <button class="${state.wfViewMode === "3d" ? "active" : ""}" data-wfmode="3d">🌐 3D</button>
              <button class="${state.wfViewMode === "list" ? "active" : ""}" data-wfmode="list">☰ 详情</button>
            </div>
          </div>
        </div>
        ${state.pendingApproval && state.pendingApproval.task_id === state.plan?.id ? `
          <div class="approval-card">
            <div class="approval-info">
              <strong>⚠️ 秘书请求执行高危命令</strong>（${esc(state.pendingApproval.reason)}）
              <div class="mono" style="margin-top:4px">${esc(state.pendingApproval.command)}</div>
            </div>
            <div class="actions">
              <button class="btn sm primary" id="btn-approve-yes">✓ 允许执行</button>
              <button class="btn sm danger" id="btn-approve-no">✕ 拒绝</button>
            </div>
          </div>` : ""}
        ${state.wfViewMode === "3d" ? `
          <div class="wf3d-wrap" id="wf3d-wrap">
            <div class="wf3d-toolbar">
              ${!hasPlan ? `<div class="view-switch">
                ${examples.map(([t, d]) => `<button data-example="${esc(d)}" title="${esc(d)}">${esc(t)}</button>`).join("")}
              </div>` : `<div class="wf3d-space-pill">🌐 ${nodes.length ? `${nodes.length} 个节点 · 已合并 ${mergedCount}` : "工作流准备中…"}</div>`}
              <div class="wf3d-hint"><button class="wf3d-reset" id="btn-wf-roam" title="锁定鼠标，像游戏角色一样自由查看（Esc 退出）">🎮 沉浸漫游</button><button class="wf3d-reset" id="btn-wf-reset" title="回到当前空间出生点 (R)">⌂ 回出生点</button><span class="wf3d-keys-hint">WASD 行走 · 空格跳跃 · Shift 奔跑 · 左/右键环视 · 滚轮调速 · R 回出生点</span></div>
            </div>
            <div id="wf3d-container" style="position:absolute;inset:0"></div>
            <div class="wf3d-statusbar">
              <span><span class="dot ${state.gw?.running ? "ok" : ""}"></span>${state.gw?.running ? `网关 :${state.gw.port}` : "网关未启动"}</span>
              <span class="wf3d-status-sep">|</span>
              <span>📁 ${esc(activeProj?.name ?? "默认项目")}</span>
              ${state.busy ? `<span class="wf3d-status-sep">|</span><span class="wf3d-busy">● ${esc(state.statusText || "处理中…")}</span>` : ""}
            </div>
          </div>` : `
          <div class="chat-scroll" id="chat-scroll">
            <div class="chat-column">
              ${!hasPlan ? `
                <div class="chat-empty">
                  <div class="chat-empty-icon">✦</div>
                  <h2>我是你的调度秘书</h2>
                  <p>当前项目「${esc(activeProj?.name ?? "默认项目")}」。我会把目标拆成自包含工作单，分派给最合适的算力渠道${activeProj?.path ? "，并在项目目录内读写代码、运行测试验收" : "（绑定工作目录后可自动读写代码与跑测试）"}。</p>
                  <div class="examples">
                    ${examples.map(([t, d]) => `<div class="example" data-example="${esc(d)}"><div class="example-title">${esc(t)}</div><div class="example-desc">${esc(d)}</div></div>`).join("")}
                  </div>
                </div>` : ""}
              <div id="chat-timeline">
                ${state.plan ? (state.plan.nodes?.length ? renderWorkflowPlan(state.plan) : renderPlan(state.plan)) : ""}
                ${state.busy ? `<div class="msg-assistant"><div class="avatar">✦</div><div class="msg-assistant-body"><div class="msg-name">调度秘书</div><div class="plan-step"><span class="step-state running">● ${esc(state.statusText || "处理中…")}</span></div></div></div>` : ""}
              </div>
            </div>
          </div>`}
        ${state.wfViewMode === "list" ? `
        <div class="composer-wrap">
          <div class="composer">
            <textarea id="goal-input" rows="2" placeholder="${running ? "执行中也可输入新指令，Enter 插入到当前会话…" : hasPlan ? "继续追加指令（Enter 发送，自动携带前文上下文）…" : "给秘书下达任务…（Enter 生成计划，Shift+Enter 换行）"}">${esc(state.goalDraft)}</textarea>
            <div class="composer-bar">
              <div class="composer-left">
                <select id="sec-strategy" class="strategy-select" title="切换路由策略（立即对秘书和网关生效）">
                  ${STRATEGY_OPTIONS.map(([k, label]) => `<option value="${k}" ${state.settings?.routing_strategy === k ? "selected" : ""}>策略：${label}</option>`).join("")}
                </select>
                <span>秘书：${esc(secName)}</span>
                <label class="switch-label"><input type="checkbox" id="quick-auto" ${state.settings?.auto_approve_simple ? "checked" : ""} /> 简单任务自动执行</label>
              </div>
              <div class="actions">
                ${hasPlan ? `<button class="btn btn-send" id="btn-fork" title="复制当前会话上下文，派生一个独立新会话">⑂ 派生新会话</button>` : ""}
                ${running ? `<button class="btn danger btn-send" id="btn-abort" title="立即中断当前请求并结束任务">■ 强制结束</button>` : ""}
                ${pending && !running ? `<button class="btn primary btn-send" id="btn-run">确认执行 ⏎</button>` : ""}
                ${!running ? `<button class="btn ${hasPlan && !pending ? "" : "primary"} btn-send" id="btn-plan">${pending ? "重新规划" : hasPlan ? "插入指令 ⏎" : "生成计划 ⏎"}</button>` : ""}
              </div>
            </div>
          </div>
        </div>` : ""}
      </div>
    </div>
  `;
  const input = document.getElementById("goal-input") as HTMLTextAreaElement | null;
  if (input) {
    const autoGrow = () => {
      input.style.height = "auto";
      input.style.height = Math.min(200, Math.max(68, input.scrollHeight)) + "px";
    };
    input.addEventListener("input", () => {
      state.goalDraft = input.value;
      autoGrow();
    });
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        handleComposerSubmit();
      }
    });
    autoGrow();
  }
  document.getElementById("btn-plan")?.addEventListener("click", () => handleComposerSubmit());
  el.querySelectorAll("[data-wfmode]").forEach((b) => b.addEventListener("click", () => {
    state.wfViewMode = (b as HTMLElement).dataset.wfmode as "3d" | "list";
    renderView();
  }));
  document.getElementById("btn-wf-reset")?.addEventListener("click", (e) => {
    e.stopPropagation();
    wf3d?.resetView();
  });
  document.getElementById("btn-wf-roam")?.addEventListener("click", (e) => {
    e.stopPropagation();
    wf3d?.toggleRoam();
  });
  if (state.wfViewMode === "3d") {
    sync3D(nodesFor3D(state.plan), state.plan?.goal ?? activeProj?.name ?? "新项目");
  } else if (wf3d) {
    wf3d.dispose();
    wf3d = null;
  }
  document.getElementById("sec-strategy")?.addEventListener("change", (e) => {
    void applyStrategy((e.target as HTMLSelectElement).value);
  });
  document.getElementById("btn-approve-yes")?.addEventListener("click", () => { void respondCurrentApproval(true); });
  document.getElementById("btn-approve-no")?.addEventListener("click", () => { void respondCurrentApproval(false); });
  document.getElementById("btn-abort")?.addEventListener("click", () => consoleHandlers.onAbort());
  document.getElementById("btn-fork")?.addEventListener("click", () => { void forkCurrentSpace(); });
  const startNewSpace = () => {
    state.plan = null;
    state.goalDraft = "";
    state.busy = false;
    state.spaceMenuOpen = false;
    state.spaceSearch = "";
    renderView();
    if (state.wfViewMode === "3d") requestAnimationFrame(() => wf3d?.setDraft(""));
    else (document.getElementById("goal-input") as HTMLTextAreaElement)?.focus();
  };
  document.getElementById("btn-new-task")?.addEventListener("click", startNewSpace);
  document.getElementById("btn-new-space-menu")?.addEventListener("click", startNewSpace);
  document.getElementById("btn-space-switch")?.addEventListener("click", (e) => {
    e.stopPropagation();
    state.spaceMenuOpen = !state.spaceMenuOpen;
    renderView();
    if (state.spaceMenuOpen) (document.getElementById("space-search") as HTMLInputElement)?.focus();
  });
  document.getElementById("space-menu-mask")?.addEventListener("click", () => {
    state.spaceMenuOpen = false;
    state.spaceSearch = "";
    renderView();
  });
  document.getElementById("space-search")?.addEventListener("input", (e) => {
    const q = (e.target as HTMLInputElement).value.trim().toLowerCase();
    state.spaceSearch = q;
    el.querySelectorAll<HTMLElement>(".space-item").forEach((item) => {
      item.style.display = !q || (item.dataset.hay ?? "").includes(q) ? "" : "none";
    });
  });
  document.getElementById("space-search")?.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      state.spaceMenuOpen = false;
      state.spaceSearch = "";
      renderView();
    }
  });
  document.getElementById("btn-space-dir")?.addEventListener("click", () => openProjectModal(activeProj ?? null));
  document.getElementById("btn-manage-proj")?.addEventListener("click", () => {
    state.spaceMenuOpen = false;
    openProjectModal(activeProj ?? null);
  });
  document.getElementById("btn-add-proj")?.addEventListener("click", () => {
    state.spaceMenuOpen = false;
    openProjectModal(null);
  });
  document.getElementById("quick-auto")?.addEventListener("change", async (e) => {
    if (!state.settings) return;
    state.settings.auto_approve_simple = (e.target as HTMLInputElement).checked;
    await api.saveSettings(state.settings);
    toast(state.settings.auto_approve_simple ? "已开启简单任务自动执行" : "已关闭自动执行");
  });
  el.querySelectorAll("[data-example]").forEach((d) => {
    d.addEventListener("click", () => {
      state.goalDraft = (d as HTMLElement).dataset.example!;
      if (state.wfViewMode === "3d" && wf3d) {
        wf3d.setDraft(state.goalDraft);
      } else {
        renderView();
        (document.getElementById("goal-input") as HTMLTextAreaElement)?.focus();
      }
    });
  });
  el.querySelectorAll("[data-space]").forEach((d) => {
    d.addEventListener("click", async () => {
      const id = (d as HTMLElement).dataset.space!;
      state.spaceMenuOpen = false;
      state.spaceSearch = "";
      try {
        const fresh = await api.getTask(id);
        state.plan = fresh ?? state.tasks.find((x) => x.id === id) ?? null;
      } catch {
        state.plan = state.tasks.find((x) => x.id === id) ?? null;
      }
      if (state.plan) state.activeProjectId = state.plan.project_id || "proj-default";
      state.busy = state.plan?.status === "running";
      renderView();
      if (state.wfViewMode === "3d") requestAnimationFrame(() => wf3d?.setDraft(state.goalDraft));
    });
  });
  bindPlanButtons();
  scrollChatToBottom(false);
}

function openProjectModal(proj: Project | null) {
  const m = document.getElementById("modal")!;
  m.innerHTML = `
    <div class="modal-mask" id="modal-mask"><div class="modal">
      <h2>${proj ? "编辑项目" : "新建项目"}</h2>
      <div class="form-item"><label>项目名称</label><input id="pr-name" value="${esc(proj?.name ?? "")}" placeholder="如：laura / 汇报" /></div>
      <div class="form-item">
        <label>工作目录（可选，作为上下文提供给秘书）</label>
        <div class="actions" style="flex-wrap:nowrap">
          <input id="pr-path" value="${esc(proj?.path ?? "")}" placeholder="如 D:\projects\laura" style="flex:1" />
          <button class="btn" id="btn-pick-dir">浏览…</button>
        </div>
      </div>
      <div class="actions" style="justify-content:flex-end"><button class="btn" id="btn-cancel">取消</button><button class="btn primary" id="btn-save">保存项目</button></div>
    </div></div>`;
  bindModalDismiss();
  document.getElementById("btn-pick-dir")!.addEventListener("click", async () => {
    const picked = await openDialog({ directory: true, title: "选择项目工作目录" });
    if (typeof picked === "string") {
      (document.getElementById("pr-path") as HTMLInputElement).value = picked;
      const nameInput = document.getElementById("pr-name") as HTMLInputElement;
      if (!nameInput.value.trim()) nameInput.value = picked.split(/[\\/]/).filter(Boolean).pop() ?? "";
    }
  });
  document.getElementById("btn-save")!.addEventListener("click", async () => {
    const name = formVal("pr-name");
    const path = formVal("pr-path");
    if (!name) return toast("项目名称不能为空");
    const id = await api.saveProject({ id: proj?.id ?? null, name, path });
    state.activeProjectId = id;
    closeModal();
    await refresh();
    renderShell();
    toast("项目已保存");
  });
}

function wfStatusBadge(status: string): string {
  const map: Record<string, [string, string]> = {
    pending: ["○ 待派单", ""],
    decomposing: ["⑂ 正在拆解生长…", "running"],
    waiting_children: ["⏳ 等待子节点向上合并", ""],
    running: ["● 执行中…", "running"],
    reviewing: ["🔍 父级审查中…", "running"],
    merged: ["✓ 已向上合并", "done"],
    reassign: ["↻ 审查未过，调整换人", "error"],
    failed: ["✕ 失败", "error"],
    aborted: ["■ 已中止", "error"],
  };
  const [label, cls] = map[status] ?? [status, ""];
  return `<span class="step-state ${cls}">${label}</span>`;
}

function renderWorkflowPlan(p: TaskPlan): string {
  const roots = p.nodes.filter((n) => !n.parent_id);
  const renderNode = (n: WorkflowNode): string => {
    const kids = p.nodes.filter((k) => k.parent_id === n.id).sort((a, b) => a.sort_order - b.sort_order);
    const isRoot = !n.parent_id;
    return `<div class="wf-node ${isRoot ? "wf-root" : ""} status-${esc(n.status)}">
      <div class="wf-card">
        <div class="wf-head">
          <span class="wf-title">${isRoot ? "🎯" : "📦"} ${esc(n.title)}</span>
          ${wfStatusBadge(n.status)}
        </div>
        <div class="wf-meta">
          <span>人手：<strong>${esc(n.worker_label || "待分配")}</strong></span>
          ${n.attempts > 1 ? `<span class="badge pro">第 ${n.attempts} 次尝试</span>` : ""}
        </div>
        ${!isRoot ? `<div class="wf-spec">${esc(n.spec)}</div>` : ""}
        ${n.review_note ? `<div class="wf-review ${n.status === "merged" ? "ok" : ""}">📋 ${esc(n.review_note)}</div>` : ""}
        ${n.output ? `<details class="wf-output"><summary>查看交付物（${n.output.length} 字）</summary><div class="step-output">${esc(n.output)}</div></details>` : ""}
      </div>
      ${kids.length ? `<div class="wf-children">${kids.map(renderNode).join("")}</div>` : ""}
    </div>`;
  };
  return `
    <div class="msg-user"><div class="msg-user-bubble">${esc(p.goal)}</div></div>
    <div class="wf-tree">
      <div class="wf-tree-title">🌱 活工作流（向下拆解 · 独立派单 · 向上审查合并）</div>
      ${roots.map(renderNode).join("")}
    </div>
    ${p.results?.length ? `<div class="msg-assistant"><div class="avatar">✦</div><div class="msg-assistant-body"><div class="msg-name">总控台汇总</div><div class="step-output">${esc(p.results[p.results.length - 1].output)}</div></div></div>` : ""}
  `;
}

function renderPlan(p: TaskPlan): string {
  return `
    <div class="msg-user"><div class="msg-user-bubble">${esc(p.goal)}</div></div>
    <div class="msg-assistant">
      <div class="avatar">✦</div>
      <div class="msg-assistant-body">
        <div class="msg-name">调度秘书 · 分派计划（${p.steps.length} 步）</div>
        <div class="plan-steps">
          ${p.steps.map((s, i) => {
            const r = p.results[i];
            const active = p.status === "running" && p.results.length === i;
            const stateHtml = r
              ? (r.error ? `<span class="step-state error">✕ 失败</span>` : `<span class="step-state done">✓ 已完成</span>`)
              : active ? `<span class="step-state running">● 执行中…</span>` : `<span class="step-state">○ 待执行</span>`;
            return `<div class="plan-step">
              <div class="plan-step-head">
                <div class="plan-step-title">${i + 1}. ${esc(s.title)} ${tierBadge(s.tier)}</div>
                ${stateHtml}
              </div>
              <div class="plan-step-meta">执行者：${esc(s.identity_name)} / ${esc(s.channel_name)} · ${esc(s.model)} · 理由：${esc(s.reason || "按特长匹配")}</div>
              <div class="plan-step-instruction">${esc(s.instruction)}</div>
              ${r ? (r.error ? `<div class="step-error">${esc(r.error)}</div>`
                : `<div class="step-output"><button class="step-copy" data-copy="${i}">复制</button>${esc(r.output)}</div>`) : ""}
            </div>`;
          }).join("")}
        </div>
        ${p.status === "pending" ? `
          <div class="plan-actions">
            <div class="hint">计划已就绪，确认后才会调用各模型 API 执行（不会修改本地文件）。</div>
            <button class="btn primary" id="btn-run-inline" ${state.busy ? "disabled" : ""}>确认执行</button>
          </div>` : ""}
        ${p.status === "aborted" ? `<div class="badge err" style="margin-top:10px">■ 已强制结束（已完成 ${p.results.length}/${p.steps.length} 步）</div>` : ""}
        ${p.status === "done" || p.status === "error" || p.status === "aborted" ? `
          <div class="actions" style="margin-top:12px">
            <button class="btn sm" id="btn-export">导出 Markdown</button>
          </div>` : ""}
      </div>
    </div>`;
}

function scrollChatToBottom(smooth = true) {
  requestAnimationFrame(() => {
    const sc = document.getElementById("chat-scroll");
    if (sc) sc.scrollTo({ top: sc.scrollHeight, behavior: smooth ? "smooth" : "auto" });
  });
}

function bindPlanButtons() {
  const run = () => { if (!state.busy) doRun(); };
  document.getElementById("btn-run")?.addEventListener("click", run);
  document.getElementById("btn-run-inline")?.addEventListener("click", run);
  document.querySelectorAll("[data-copy]").forEach((b) => b.addEventListener("click", () => {
    const idx = Number((b as HTMLElement).dataset.copy);
    const text = state.plan?.results[idx]?.output ?? "";
    navigator.clipboard.writeText(text);
    toast("已复制该步骤产出");
  }));
  document.getElementById("btn-export")?.addEventListener("click", () => {
    const p = state.plan!;
    const md = `# ${p.goal}\n\n` + p.results.map((r, i) => `## ${i + 1}. ${r.title} (${r.identity_name} / ${r.channel_name} / ${r.model})\n\n${r.error ? `**错误：** ${r.error}` : r.output}`).join("\n\n");
    downloadText(`task-${p.id.slice(0, 8)}.md`, md);
  });
}

function handleComposerSubmit() {
  const text = state.goalDraft.trim();
  if (!text) return toast("请先输入内容");
  const p = state.plan;
  if (p?.status === "running") {
    void doInsert(p.id, text);
  } else if (p && (p.status === "done" || p.status === "error" || p.status === "aborted")) {
    void doInsert(p.id, text);
  } else if (p?.status === "pending") {
    void doRun();
  } else {
    void doPlan();
  }
}

async function doInsert(taskId: string, instruction: string) {
  const wasRunning = state.plan?.status === "running";
  state.goalDraft = "";
  try {
    const updated = await api.insertStep(taskId, instruction);
    if (state.plan?.id === taskId) {
      state.plan = updated;
      if (!wasRunning) {
        state.busy = true;
        state.statusText = "正在执行插入的指令…";
        updated.status = "running";
      }
      renderView();
    }
    toast(wasRunning ? "已插入新指令，当前步骤结束后自动执行" : "已追加新指令并开始执行");
  } catch (e) {
    toast(String(e));
  }
}

async function doPlan() {
  const goal = state.goalDraft.trim();
  if (!goal) return toast("请先输入任务目标");
  state.goalDraft = "";
  state.busy = true;
  state.statusText = "秘书正在阅读台账并制定计划…";
  renderView();
  try {
    const created = await api.planTask(goal, state.activeProjectId);
    state.plan = created;
    await refresh();
    state.busy = false;
    renderShell();
    if (state.settings?.auto_approve_simple && created.steps.length <= 2 && state.plan?.id === created.id) {
      await doRun();
    }
  } catch (e) {
    state.busy = false;
    toast(String(e));
    renderShell();
  }
}

async function doRun() {
  if (!state.plan) return;
  state.busy = true;
  state.statusText = "正在按步骤调用模型执行…";
  const id = state.plan.id;
  state.plan.status = "running";
  renderView();
  try {
    const finished = await api.runTask(id);
    if (state.plan?.id === id) state.plan = finished;
    await refresh();
  } catch (e) {
    toast(String(e));
  }
  if (state.plan?.id === id) state.busy = false;
  renderShell();
}

function downloadText(name: string, text: string) {
  const blob = new Blob([text], { type: "text/markdown;charset=utf-8" });
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  URL.revokeObjectURL(a.href);
}

function poolTypeBadge(t: string): string {
  const map: Record<string, string> = { free: "免费池", metered: "计费池", window: "窗口池" };
  return `<span class="badge ${esc(t)}">${map[t] ?? esc(t)}</span>`;
}

function channelSummary(ch: import("./api").ChannelView): { text: string; level: "ok" | "warn" | "err" } {
  const now = Date.now();
  const modelCount = ch.pools.reduce((n, p) => n + p.models.length, 0);
  for (const p of ch.pools) {
    if (!p.enabled) continue;
    if (p.exhausted_until && p.exhausted_until * 1000 > now) {
      return { text: `已熔断 · ${modelCount} 个模型`, level: "err" };
    }
    if (p.remote_week_ratio != null && p.remote_week_ratio >= 0.8) {
      return { text: `7天 ${Math.round(p.remote_week_ratio * 100)}% · ${modelCount} 个模型`, level: "warn" };
    }
    if (p.remote_balance != null) {
      return { text: `余额 ¥${p.remote_balance.toFixed(2)} · ${modelCount} 个模型`, level: p.remote_balance < 1 ? "warn" : "ok" };
    }
  }
  if (ch.kind !== "web-bridge" && !ch.has_key) return { text: `待填 Key · ${modelCount} 个模型`, level: "warn" };
  return { text: `${modelCount} 个模型`, level: "ok" };
}

function renderPoolBlock(_idnId: string, _ch: { id: string; name: string; pools: import("./api").PoolView[] }, p: import("./api").PoolView): string {
  const exhausted = p.exhausted_until && p.exhausted_until * 1000 > Date.now();
  return `<div class="pool-block">
    <div class="pool-head">
      <div class="pool-title">
        ${poolTypeBadge(p.pool_type)}
        <span>${esc(p.name)}</span>
        <span class="muted">成本 ${p.cost_rank}</span>
        ${p.enabled ? (exhausted ? `<span class="badge err">本池耗尽至 ${fmtTs(p.exhausted_until)}</span>` : `<span class="badge ok">可用</span>`) : `<span class="badge">已停用</span>`}
        ${p.quota_synced_at && p.remote_5h_ratio != null ? `<span class="badge ${(p.remote_week_ratio ?? 0) >= 0.8 ? "pro" : "ok"}">官方 5h ${Math.round((p.remote_5h_ratio ?? 0) * 100)}% · 7天 ${Math.round((p.remote_week_ratio ?? 0) * 100)}%</span>` : ""}
        ${p.remote_month_ratio != null ? `<span class="badge">月度 ${Math.round(p.remote_month_ratio * 100)}%</span>` : ""}
        ${p.remote_balance != null ? `<span class="badge ok">余额 ¥${p.remote_balance.toFixed(2)}</span>` : ""}
      </div>
      <div class="pool-usage">
        <div>5h ${bar(p.window_5h_pct, p.tokens_5h, p.window_5h_limit)}</div>
        <button class="btn sm" data-edit-pool="${esc(p.id)}">编辑池</button>
        <button class="btn sm danger" data-del-pool="${esc(p.id)}">删池</button>
      </div>
    </div>
    <div class="model-chips">
      ${p.models.map((m) => `<div class="model-chip ${m.enabled ? "" : "off"}" data-edit-model="${esc(m.id)}" title="模型 ID：${esc(m.model)}&#10;特长：${esc(m.strengths || "通用")}&#10;点击编辑">
        <div class="chip-top">
          <span class="chip-name">${esc(m.display_name || m.model)}</span>
          ${tierBadge(m.tier)}
        </div>
        <div class="chip-sub">${esc(m.model)}</div>
        <div class="chip-tags">${m.strengths.split(",").filter(Boolean).slice(0, 4).map((t) => `<span>${esc(t)}</span>`).join("")}</div>
        <button class="chip-del" data-del-model="${esc(m.id)}" title="删除模型">×</button>
      </div>`).join("") || `<span class="muted" style="font-size:12px">该池下暂无模型，点上方「+ 模型」添加</span>`}
    </div>
  </div>`;
}

function renderAssets(el: HTMLElement) {
  el.innerHTML = `
    <h1 class="page-title">资产台账</h1>
    <p class="page-sub">点击渠道卡片展开额度池与模型详情；再次点击收起。</p>
    <div class="actions" style="margin-bottom:14px">
      <button class="btn primary" id="btn-add">+ 新增账号</button>
      <button class="btn sm" id="btn-expand-all">全部展开 / 收起</button>
    </div>
    ${state.identities.length === 0 ? `<div class="card"><div class="empty">还没有账号，点击「新增账号」开始登记。</div></div>` : state.identities.map((idn) => `
      <div class="acct-group">
        <div class="acct-header">
          <div class="acct-title">
            <span>${esc(idn.name)}</span>
            <span class="badge">${esc(idn.vendor)}</span>
            ${idn.expires_at ? `<span class="muted">到期 ${esc(idn.expires_at)}</span>` : ""}
            ${!idn.enabled ? `<span class="badge">已停用</span>` : ""}
          </div>
          <div class="actions">
            <button class="btn sm" data-edit-idn="${esc(idn.id)}">编辑</button>
            <button class="btn sm primary" data-add-ch="${esc(idn.id)}">+ 渠道</button>
            <button class="btn sm danger" data-del-idn="${esc(idn.id)}">删除</button>
          </div>
        </div>
        <div class="ch-cards">
          ${idn.channels.map((ch) => {
            const open = state.expandedChannels.has(ch.id);
            const sum = channelSummary(ch);
            const letter = (idn.vendor[0] ?? "A").toUpperCase();
            const iconCls = idn.vendor === "DeepSeek" ? "ds" : idn.vendor === "Kimi" ? "kimi" : "custom";
            return `<div class="ch-card ${open ? "open" : ""}">
              <div class="ch-card-head" data-toggle-ch="${esc(ch.id)}">
                <div class="ch-icon ${iconCls}">${ch.kind === "web-bridge" ? "🌐" : esc(letter)}</div>
                <div class="ch-head-main">
                  <div class="ch-name-row">
                    <span class="ch-name">${esc(ch.name)}</span>
                    <span class="pill">${ch.kind === "web-bridge" ? "网页桥" : ch.kind === "anthropic" ? "Anthropic" : "API"}</span>
                    ${ch.kind !== "web-bridge" ? (ch.has_key ? `<span class="pill soft">Key</span>` : `<span class="pill warn">待填 Key</span>`) : `<span class="pill soft">免 Key</span>`}
                    ${(ch.capabilities || "chat").split(",").filter((c) => c && c !== "chat").map((c) => `<span class="pill" style="background:#eef2ff;color:#4338ca;border-color:#dbe4ff">${esc({ search: "搜索", image: "图像", embedding: "向量", audio: "语音" }[c] ?? c)}</span>`).join("")}
                    ${!ch.enabled ? `<span class="pill warn">已停用</span>` : ""}
                  </div>
                  <div class="ch-sub">${esc(ch.base_url)}</div>
                </div>
                <div class="ch-summary">
                  <span class="dot ${sum.level === "ok" ? "ok" : sum.level === "warn" ? "warn" : ""}"></span>
                  <span class="ch-sum-text ${sum.level}">${esc(sum.text)}</span>
                  <span class="chevron">›</span>
                </div>
              </div>
              ${open ? `
                <div class="ch-card-body">
                  <div class="detail-rows">
                    <div class="detail-row"><span class="muted">Base URL</span><span class="mono">${esc(ch.base_url)}</span></div>
                    <div class="detail-row"><span class="muted">接入凭证</span><span>${ch.kind === "web-bridge" ? "独立 Edge 浏览器会话（免 Key）" : ch.has_key ? `API Key（${esc(ch.key_preview)}，DPAPI 加密存储）` : "尚未填写 API Key"}</span></div>
                  </div>
                  <div class="actions" style="margin:10px 0 4px">
                    ${ch.kind === "web-bridge" ? `<button class="btn sm" data-web-login="${esc(idn.vendor)}">🌐 网页登录</button>` : ""}
                    <button class="btn sm" data-test="${esc(ch.id)}">测活</button>
                    <button class="btn sm" data-edit-ch="${esc(ch.id)}">编辑渠道</button>
                    <button class="btn sm" data-add-pool="${esc(idn.id)}|${esc(ch.id)}">+ 额度池</button>
                    <button class="btn sm" data-add-model="${esc(ch.id)}">+ 模型</button>
                    <button class="btn sm danger" data-del-ch="${esc(ch.id)}">删除渠道</button>
                  </div>
                  ${ch.pools.map((p) => renderPoolBlock(idn.id, ch, p)).join("") || `<div class="muted" style="padding:8px 0">尚未配置额度池，点「+ 额度池」添加</div>`}
                </div>` : ""}
            </div>`;
          }).join("") || `<div class="muted" style="padding:6px 0">尚未配置渠道，点右上角「+ 渠道」添加 API 或网页桥</div>`}
        </div>
      </div>`).join("")}
  `;
  el.querySelectorAll("[data-toggle-ch]").forEach((h) => h.addEventListener("click", () => {
    const cid = (h as HTMLElement).dataset.toggleCh!;
    if (state.expandedChannels.has(cid)) state.expandedChannels.delete(cid);
    else state.expandedChannels.add(cid);
    renderView();
  }));
  document.getElementById("btn-expand-all")?.addEventListener("click", () => {
    const all = state.identities.flatMap((i) => i.channels).map((c) => c.id);
    if (state.expandedChannels.size >= all.length) state.expandedChannels.clear();
    else all.forEach((id) => state.expandedChannels.add(id));
    renderView();
  });
  document.getElementById("btn-add")!.addEventListener("click", () => openIdentityModal(null));
  el.querySelectorAll("[data-web-login]").forEach((b) => b.addEventListener("click", async () => {
    const btn = b as HTMLButtonElement;
    btn.disabled = true; btn.textContent = "请在弹出的 Edge 中登录…";
    toast("已打开独立 Edge 窗口，请登录（登录成功后窗口会自动关闭）");
    try {
      const r = await api.openWebLogin(btn.dataset.webLogin || "Kimi");
      toast(r.ok ? "网页登录成功" : `登录未完成：${r.error}`);
    } catch (e) { toast(String(e)); }
    await refresh(); renderView();
  }));
  el.querySelectorAll("[data-edit-idn]").forEach((b) => b.addEventListener("click", () => {
    const a = state.identities.find((x) => x.id === (b as HTMLElement).dataset.editIdn)!;
    openIdentityModal({ id: a.id, name: a.name, vendor: a.vendor, expires_at: a.expires_at, enabled: a.enabled });
  }));
  el.querySelectorAll("[data-del-idn]").forEach((b) => b.addEventListener("click", async () => {
    if (!confirm("确定删除该账号及其所有渠道、额度池与模型？历史用量记录保留。")) return;
    await api.deleteIdentity((b as HTMLElement).dataset.delIdn!);
    await refresh(); renderShell();
  }));
  el.querySelectorAll("[data-add-ch]").forEach((b) => b.addEventListener("click", () => openChannelModal((b as HTMLElement).dataset.addCh!, null)));
  el.querySelectorAll("[data-edit-ch]").forEach((b) => b.addEventListener("click", () => {
    const cid = (b as HTMLElement).dataset.editCh!;
    const idn = state.identities.find((x) => x.channels.some((c) => c.id === cid))!;
    const ch = idn.channels.find((c) => c.id === cid)!;
    openChannelModal(idn.id, { id: ch.id, name: ch.name, kind: ch.kind, base_url: ch.base_url, api_key: "", capabilities: ch.capabilities, enabled: ch.enabled, sort_order: ch.sort_order });
  }));
  el.querySelectorAll("[data-del-ch]").forEach((b) => b.addEventListener("click", async () => {
    if (!confirm("删除该渠道及其下额度池与模型？")) return;
    await api.deleteChannel((b as HTMLElement).dataset.delCh!);
    await refresh(); renderShell();
  }));
  el.querySelectorAll("[data-test]").forEach((b) => b.addEventListener("click", async () => {
    const btn = b as HTMLButtonElement;
    btn.disabled = true; btn.textContent = "测试中…";
    try {
      const r = await api.testChannel(btn.dataset.test!);
      toast(r.ok ? `测活成功 (${r.latency_ms}ms)：${r.reply?.slice(0, 20)}` : `失败：${r.error}`);
    } catch (e) { toast(String(e)); }
    await refresh(); renderView();
  }));
  el.querySelectorAll("[data-add-pool]").forEach((b) => b.addEventListener("click", () => {
    const [iid, cid] = (b as HTMLElement).dataset.addPool!.split("|");
    openPoolModal(iid, cid, null);
  }));
  el.querySelectorAll("[data-edit-pool]").forEach((b) => b.addEventListener("click", () => {
    const pid = (b as HTMLElement).dataset.editPool!;
    for (const idn of state.identities) for (const ch of idn.channels) {
      const p = ch.pools.find((x) => x.id === pid);
      if (p) {
        openPoolModal(idn.id, ch.id, {
          id: p.id, channel_id: ch.id, name: p.name, pool_type: p.pool_type, cost_rank: p.cost_rank,
          window_5h_limit: p.window_5h_limit, window_week_limit: p.window_week_limit,
          window_month_limit: p.window_month_limit, enabled: p.enabled, sort_order: p.sort_order,
        });
        return;
      }
    }
  }));
  el.querySelectorAll("[data-del-pool]").forEach((b) => b.addEventListener("click", async () => {
    if (!confirm("删除该额度池及其下模型？")) return;
    await api.deletePool((b as HTMLElement).dataset.delPool!);
    await refresh(); renderShell();
  }));
  el.querySelectorAll("[data-add-model]").forEach((b) => b.addEventListener("click", () => {
    const cid = (b as HTMLElement).dataset.addModel!;
    const ch = state.identities.flatMap((i) => i.channels).find((c) => c.id === cid)!;
    openModelModal(cid, ch.pools.map((p) => ({ id: p.id, name: p.name })), null);
  }));
  el.querySelectorAll("[data-edit-model]").forEach((b) => b.addEventListener("click", () => {
    const mid = (b as HTMLElement).dataset.editModel!;
    for (const ch of state.identities.flatMap((i) => i.channels)) {
      const m = ch.pools.flatMap((p) => p.models).find((x) => x.id === mid);
      if (m) {
        openModelModal(ch.id, ch.pools.map((p) => ({ id: p.id, name: p.name })), {
          id: m.id, pool_id: m.pool_id, model: m.model, display_name: m.display_name,
          tier: m.tier, strengths: m.strengths, enabled: m.enabled,
        });
        return;
      }
    }
  }));
  el.querySelectorAll("[data-del-model]").forEach((b) => b.addEventListener("click", async (ev) => {
    ev.stopPropagation();
    if (!confirm("删除该模型？")) return;
    await api.deleteModel((b as HTMLElement).dataset.delModel!);
    await refresh(); renderShell();
  }));
}

function closeModal() { document.getElementById("modal")!.innerHTML = ""; }
function bindModalDismiss() {
  document.getElementById("modal-mask")?.addEventListener("click", (ev) => {
    if (ev.target === document.getElementById("modal-mask")) closeModal();
  });
  document.getElementById("btn-cancel")?.addEventListener("click", closeModal);
}
function formVal(id: string): string {
  return (document.getElementById(id) as HTMLInputElement).value.trim();
}

function openIdentityModal(input: IdentityInput | null) {
  const e = input ?? { id: null, name: "", vendor: "Custom", expires_at: null, enabled: true };
  const m = document.getElementById("modal")!;
  m.innerHTML = `
    <div class="modal-mask" id="modal-mask"><div class="modal">
      <h2>${e.id ? "编辑账号" : "新增账号"}</h2>
      <div class="form-row">
        <div><label>账号名称</label><input id="f-name" value="${esc(e.name)}" placeholder="如：我的 Kimi 会员账号" /></div>
        <div><label>厂商</label><input id="f-vendor" value="${esc(e.vendor)}" placeholder="Kimi / DeepSeek / Volcengine..." /></div>
      </div>
      <div class="form-row">
        <div><label>订阅到期日（可选）</label><input id="f-exp" type="date" value="${esc(e.expires_at ?? "")}" /></div>
        <div style="display:flex;align-items:flex-end;padding-bottom:10px"><label><input id="f-enabled" type="checkbox" ${e.enabled ? "checked" : ""} style="width:auto" /> 启用该账号</label></div>
      </div>
      <div class="actions" style="justify-content:flex-end"><button class="btn" id="btn-cancel">取消</button><button class="btn primary" id="btn-save">保存账号</button></div>
    </div></div>`;
  bindModalDismiss();
  document.getElementById("btn-save")!.addEventListener("click", async () => {
    const next: IdentityInput = {
      id: e.id, name: formVal("f-name"), vendor: formVal("f-vendor") || "Custom",
      expires_at: formVal("f-exp") || null,
      enabled: (document.getElementById("f-enabled") as HTMLInputElement).checked,
    };
    if (!next.name) return toast("账号名称不能为空");
    try {
      await api.saveIdentity(next);
      closeModal(); await refresh(); renderShell(); toast("账号已保存，点「+ 渠道」添加 API 或网页桥");
    } catch (err) { toast(String(err)); }
  });
}

function openChannelModal(identityId: string, input: ChannelInput | null) {
  state.editingChannel = { identityId, input };
  const e = input ?? { id: null, name: "", kind: "api", base_url: "", api_key: "", capabilities: "chat", enabled: true, sort_order: 0 };
  state.selectedCaps = new Set((e.capabilities ?? "chat").split(",").map((s) => s.trim()).filter(Boolean));
  if (state.selectedCaps.size === 0) state.selectedCaps.add("chat");
  const CAP_OPTIONS: [string, string][] = [["chat", "对话"], ["search", "搜索"], ["image", "图像"], ["embedding", "向量"], ["audio", "语音"]];
  const m = document.getElementById("modal")!;
  m.innerHTML = `
    <div class="modal-mask" id="modal-mask"><div class="modal">
      <h2>${e.id ? "编辑渠道" : "新增渠道"}</h2>
      ${!e.id ? `<div class="form-item"><label>快速填充渠道模板</label>
        <div class="actions">${Object.entries(CHANNEL_TEMPLATES).map(([k, t]) => `<button class="btn sm" data-tpl="${k}">${esc(t.name)}</button>`).join("")}</div></div>` : ""}
      <div class="form-row">
        <div><label>渠道名称</label><input id="c-name" value="${esc(e.name)}" /></div>
        <div><label>渠道类型</label><select id="c-kind">
          <option value="api" ${e.kind === "api" ? "selected" : ""}>OpenAI 兼容 API</option>
          <option value="anthropic" ${e.kind === "anthropic" ? "selected" : ""}>Anthropic 兼容 API</option>
          <option value="web-bridge" ${e.kind === "web-bridge" ? "selected" : ""}>网页浏览器桥（免 Key）</option>
        </select></div>
      </div>
      <div class="form-item"><label>Base URL</label><input id="c-base" value="${esc(e.base_url)}" placeholder="https://api.deepseek.com/v1" /></div>
      <div class="form-item"><label>API Key（网页桥留空；编辑时留空表示不修改）</label><input id="c-key" type="password" value="" placeholder="sk-..." /></div>
      <div class="form-item"><label>用途 / 能力（通用大模型默认勾选「对话」；单一用途如搜索只勾「搜索」）</label>
        <div class="tags">${CAP_OPTIONS.map(([k, label]) => `<span class="tag ${state.selectedCaps.has(k) ? "on" : ""}" data-cap="${k}">${label}</span>`).join("")}</div>
      </div>
      <div class="form-item"><label><input id="c-enabled" type="checkbox" ${e.enabled ? "checked" : ""} style="width:auto" /> 启用该渠道</label></div>
      <div class="actions" style="justify-content:flex-end"><button class="btn" id="btn-cancel">取消</button><button class="btn primary" id="btn-save">保存渠道</button></div>
    </div></div>`;
  bindModalDismiss();
  m.querySelectorAll("[data-cap]").forEach((t) => t.addEventListener("click", () => {
    const k = (t as HTMLElement).dataset.cap!;
    if (state.selectedCaps.has(k)) state.selectedCaps.delete(k); else state.selectedCaps.add(k);
    t.classList.toggle("on");
  }));
  m.querySelectorAll("[data-tpl]").forEach((b) => b.addEventListener("click", () => {
    openChannelModal(identityId, { ...(state.editingChannel!.input ?? e), ...CHANNEL_TEMPLATES[(b as HTMLElement).dataset.tpl!] });
  }));
  document.getElementById("btn-save")!.addEventListener("click", async () => {
    const next: ChannelInput = {
      id: e.id, name: formVal("c-name"), kind: formVal("c-kind"), base_url: formVal("c-base"),
      api_key: formVal("c-key") || null,
      capabilities: [...state.selectedCaps].join(",") || "chat",
      enabled: (document.getElementById("c-enabled") as HTMLInputElement).checked,
      sort_order: e.sort_order,
    };
    if (!next.name || !next.base_url) return toast("渠道名称和 Base URL 不能为空");
    try {
      await api.saveChannel(identityId, next);
      closeModal(); await refresh(); renderShell(); toast("渠道已保存，可继续添加额度池与模型");
    } catch (err) { toast(String(err)); }
  });
}

function openPoolModal(identityId: string, channelId: string, input: PoolInput | null) {
  const p = input ?? {
    id: null, channel_id: channelId, name: "", pool_type: "free", cost_rank: 0,
    window_5h_limit: 0, window_week_limit: 0, window_month_limit: 0, enabled: true, sort_order: 0,
  };
  const m = document.getElementById("modal")!;
  m.innerHTML = `
    <div class="modal-mask" id="modal-mask"><div class="modal">
      <h2>${p.id ? "编辑额度池" : "新增额度池"}</h2>
      <div class="form-row">
        <div><label>池名称</label><input id="p-name" value="${esc(p.name)}" placeholder="如：快速模型免费池 / 通用计费池" /></div>
        <div><label>池类型</label><select id="p-type">
          <option value="free" ${p.pool_type === "free" ? "selected" : ""}>免费池</option>
          <option value="metered" ${p.pool_type === "metered" ? "selected" : ""}>计费池</option>
          <option value="window" ${p.pool_type === "window" ? "selected" : ""}>窗口池</option>
        </select></div>
      </div>
      <div class="form-row">
        <div><label>成本优先级</label><select id="p-cost">
          <option value="0" ${p.cost_rank === 0 ? "selected" : ""}>0 - 免费（优先消耗）</option>
          <option value="1" ${p.cost_rank === 1 ? "selected" : ""}>1 - 便宜</option>
          <option value="2" ${p.cost_rank === 2 ? "selected" : ""}>2 - 中等</option>
          <option value="3" ${p.cost_rank === 3 ? "selected" : ""}>3 - 贵</option>
        </select></div>
        <div><label>排序（越小越靠前）</label><input id="p-sort" type="number" value="${p.sort_order}" /></div>
      </div>
      <div class="form-row">
        <div><label>5 小时 token 上限（0 = 未知）</label><input id="p-l5" type="number" value="${p.window_5h_limit}" /></div>
        <div><label>每周 token 上限</label><input id="p-lw" type="number" value="${p.window_week_limit}" /></div>
      </div>
      <div class="form-item"><label><input id="p-enabled" type="checkbox" ${p.enabled ? "checked" : ""} style="width:auto" /> 启用该池</label></div>
      <div class="actions" style="justify-content:flex-end"><button class="btn" id="btn-cancel">取消</button><button class="btn primary" id="btn-save">保存池</button></div>
    </div></div>`;
  bindModalDismiss();
  document.getElementById("btn-save")!.addEventListener("click", async () => {
    const next: PoolInput = {
      id: p.id, channel_id: channelId, name: formVal("p-name"), pool_type: formVal("p-type"), cost_rank: Number(formVal("p-cost")),
      window_5h_limit: Number(formVal("p-l5")) || 0, window_week_limit: Number(formVal("p-lw")) || 0,
      window_month_limit: p.window_month_limit, enabled: (document.getElementById("p-enabled") as HTMLInputElement).checked,
      sort_order: Number(formVal("p-sort")) || 0,
    };
    if (!next.name) return toast("池名称不能为空");
    try {
      await api.savePool(identityId, next);
      closeModal(); await refresh(); renderShell(); toast("额度池已保存");
    } catch (err) { toast(String(err)); }
  });
}

function openModelModal(channelId: string, pools: { id: string; name: string }[], input: ModelInput | null) {
  if (pools.length === 0) return toast("请先为该渠道添加一个额度池");
  const md = input ?? {
    id: null, pool_id: pools[0].id, model: "", display_name: "", tier: "standard", strengths: "code,general", enabled: true,
  };
  state.selectedTags = new Set(md.strengths.split(",").map((s) => s.trim()).filter(Boolean));
  const m = document.getElementById("modal")!;
  m.innerHTML = `
    <div class="modal-mask" id="modal-mask"><div class="modal">
      <h2>${md.id ? "编辑模型" : "新增模型"}</h2>
      <div class="form-row">
        <div><label>所属额度池</label><select id="m-pool">${pools.map((p) => `<option value="${esc(p.id)}" ${md.pool_id === p.id ? "selected" : ""}>${esc(p.name)}</option>`).join("")}</select></div>
        <div><label>档位</label><select id="m-tier">
          <option value="pro" ${md.tier === "pro" ? "selected" : ""}>高档 Pro</option>
          <option value="standard" ${md.tier === "standard" ? "selected" : ""}>标准档</option>
          <option value="economy" ${md.tier === "economy" ? "selected" : ""}>经济档</option>
        </select></div>
      </div>
      <div class="form-row">
        <div><label>模型 ID</label><input id="m-model" value="${esc(md.model)}" placeholder="如 deepseek-flash / kimi-for-coding" /></div>
        <div><label>显示名</label><input id="m-disp" value="${esc(md.display_name)}" /></div>
      </div>
      <div class="form-item"><label>特长标签</label>
        <div class="tags">${STRENGTH_OPTIONS.map(([k, label]) => `<span class="tag ${state.selectedTags.has(k) ? "on" : ""}" data-tag="${k}">${label}</span>`).join("")}</div>
      </div>
      <div class="form-item"><label><input id="m-enabled" type="checkbox" ${md.enabled ? "checked" : ""} style="width:auto" /> 启用该模型</label></div>
      <div class="actions" style="justify-content:flex-end"><button class="btn" id="btn-cancel">取消</button><button class="btn primary" id="btn-save">保存模型</button></div>
    </div></div>`;
  bindModalDismiss();
  m.querySelectorAll("[data-tag]").forEach((t) => t.addEventListener("click", () => {
    const k = (t as HTMLElement).dataset.tag!;
    if (state.selectedTags.has(k)) state.selectedTags.delete(k); else state.selectedTags.add(k);
    t.classList.toggle("on");
  }));
  document.getElementById("btn-save")!.addEventListener("click", async () => {
    const next: ModelInput = {
      id: md.id, pool_id: formVal("m-pool"), model: formVal("m-model"), display_name: formVal("m-disp"),
      tier: formVal("m-tier"), strengths: [...state.selectedTags].join(","),
      enabled: (document.getElementById("m-enabled") as HTMLInputElement).checked,
    };
    if (!next.model) return toast("模型 ID 不能为空");
    try {
      await api.saveModel(channelId, next);
      closeModal(); await refresh(); renderShell(); toast("模型已保存");
    } catch (err) { toast(String(err)); }
  });
}

function renderUsage(el: HTMLElement) {
  const s = state.summary;
  el.innerHTML = `
    <h1 class="page-title">用量统计</h1>
    <p class="page-sub">基于本机网关与秘书的实际调用记录记账；遇到上游 429 时会以厂商返回的重置时间校正状态。</p>
    <div class="card">
      <div class="grid-3">
        <div class="stat"><div class="muted">累计调用次数</div><div class="stat-val">${s?.total_calls ?? 0}</div></div>
        <div class="stat"><div class="muted">累计输入 Token</div><div class="stat-val">${(s?.prompt_tokens ?? 0).toLocaleString()}</div></div>
        <div class="stat"><div class="muted">累计输出 Token</div><div class="stat-val">${(s?.completion_tokens ?? 0).toLocaleString()}</div></div>
      </div>
    </div>
    <div class="card">
      <div class="actions" style="justify-content:space-between;margin-bottom:10px">
        <h3 style="margin:0">各额度池消耗</h3>
        <div class="actions">
          <button class="btn sm" id="btn-sync-web-quota">🌐 同步月度总池（网页）</button>
          <button class="btn sm primary" id="btn-sync-quota">↻ 同步 5h / 7天（API）</button>
        </div>
      </div>
      <p class="muted" style="margin-top:0">支持 API Key 查询的官方接口每 5 分钟自动校准一次（如 Kimi Code <code>/v1/usages</code>），窗口将满（≥99.5%）时路由会提前避让。</p>
      ${!s || s.by_pool.length === 0 ? `<div class="empty">暂无启用中的额度池</div>` : `
      <table>
        <thead><tr><th style="width:34%">账号 / 渠道 / 额度池</th><th style="width:22%">5 小时窗口</th><th style="width:24%">周 / 月度窗口</th><th style="width:20%">余额与状态</th></tr></thead>
        <tbody>${s.by_pool.map((p) => {
          const exhausted = p.exhausted_until && p.exhausted_until * 1000 > Date.now();
          const r5 = p.remote_5h_ratio != null ? Math.round(p.remote_5h_ratio * 1000) / 10 : null;
          const rw = p.remote_week_ratio != null ? Math.round(p.remote_week_ratio * 1000) / 10 : null;
          const rm = p.remote_month_ratio != null ? Math.round(p.remote_month_ratio * 1000) / 10 : null;
          const meter = (label: string, pct: number | null, fallback: string) => pct != null
            ? `<div style="display:flex;justify-content:space-between;font-size:12px"><span>${label}</span><strong style="color:${pct >= 80 ? "var(--warn)" : "var(--ok)"}">${pct}%</strong></div><div class="progress" style="width:100%;margin:3px 0 6px"><div class="${pct >= 80 ? "warn" : ""}" style="width:${Math.min(100, pct)}%"></div></div>`
            : `<div class="muted" style="font-size:12px">${label} ${fallback}</div>`;
          return `<tr>
          <td>
            <strong>${esc(p.identity_name)}</strong> <span class="muted">/ ${esc(p.channel_name)}</span>
            <div style="margin-top:3px">${esc(p.pool_name)} ${poolTypeBadge(p.pool_type)}</div>
          </td>
          <td>${p.pool_type === "window" || r5 != null ? meter("5h", r5, p.limit_5h > 0 ? `${p.tokens_5h}/${p.limit_5h}` : "未设上限") : `<span class="muted">—</span>`}</td>
          <td>
            ${p.pool_type === "window" || rw != null ? meter("7天", rw, p.limit_week > 0 ? `${p.tokens_week}/${p.limit_week}` : "未设上限") : ""}
            ${rm != null ? meter("月度", rm, "") : (p.pool_type !== "window" && rw == null ? `<span class="muted">—</span>` : "")}
          </td>
          <td>
            ${p.remote_balance != null ? `<div>余额 <strong style="color:var(--ok)">¥${p.remote_balance.toFixed(2)}</strong></div>` : ""}
            ${exhausted ? `<span class="badge err">已熔断至 ${fmtTs(p.exhausted_until)}</span>` : `<span class="badge ok">可用</span>`}
            ${p.quota_synced_at ? `<div class="muted" style="margin-top:4px">同步 ${new Date(p.quota_synced_at * 1000).toLocaleTimeString("zh-CN", { hour12: false, hour: "2-digit", minute: "2-digit" })}</div>` : ""}
          </td>
        </tr>`; }).join("")}</tbody>
      </table>`}
    </div>
    <div class="card">
      <h3>最近 50 条调用日志</h3>
      ${!s || s.recent_logs.length === 0 ? `<div class="empty">暂无调用记录</div>` : `
      <table>
        <thead><tr><th>时间</th><th>身份 / 池 / 模型</th><th>来源</th><th>Token</th><th>状态</th></tr></thead>
        <tbody>${s.recent_logs.map((l) => `<tr>
          <td class="muted">${fmtTs(l.created_at)}</td>
          <td>${esc(l.identity_name)} / ${esc(l.pool_name)}<br/><span class="muted">${esc(l.model)}</span></td>
          <td>${esc(l.source)}</td>
          <td>${l.prompt_tokens} + ${l.completion_tokens}</td>
          <td><span class="badge ${l.status === "ok" ? "ok" : "err"}">${esc(l.status)}</span></td>
        </tr>`).join("")}</tbody>
      </table>`}
    </div>
  `;
  document.getElementById("btn-sync-web-quota")?.addEventListener("click", async (e) => {
    const btn = e.target as HTMLButtonElement;
    btn.disabled = true; btn.textContent = "正在打开网页读取…";
    try {
      const r = await api.syncWebQuota();
      if (r.ok) {
        toast(`月度共享总池已用 ${r.total_used_pct}%（5h ${r.code_5h_used_pct}% · 7天 ${r.code_7d_used_pct}%）`);
      } else if (r.code === "NEED_LOGIN") {
        toast("浏览器未登录，正在打开 Edge 登录窗口…");
        await api.openWebLogin("Kimi");
        toast("登录完成，请再点一次「同步月度总池」");
      } else {
        toast(r.error ?? "读取失败");
      }
      await refresh(); renderView();
    } catch (err) {
      toast(String(err));
      btn.disabled = false; btn.textContent = "🌐 同步月度总池（网页）";
    }
  });
  document.getElementById("btn-sync-quota")?.addEventListener("click", async (e) => {
    const btn = e.target as HTMLButtonElement;
    btn.disabled = true;
    btn.textContent = "同步中…";
    try {
      const r = await api.syncQuotas();
      const okItems = r.details.filter((d) => d.ok);
      if (okItems.length === 0) {
        toast(r.details[0]?.error ?? "没有可同步的身份（请确认已填 API Key）");
      } else {
        const parts = okItems.map((d) => d.limit_5h_used_pct != null
          ? `${d.identity}: 5h ${d.limit_5h_used_pct}% · 7天 ${d.limit_7d_used_pct}%`
          : `${d.identity}: 余额 ¥${(d as { balance_cny?: number }).balance_cny?.toFixed(2)}`);
        toast(`已同步 ${r.synced_pools} 个池（${parts.join("；")}）`);
      }
      await refresh();
      renderView();
    } catch (err) {
      toast(String(err));
      btn.disabled = false;
      btn.textContent = "↻ 立即从官方同步额度";
    }
  });
}

function renderSettings(el: HTMLElement) {
  const st = state.settings!;
  const gw = state.gw!;
  el.innerHTML = `
    <h1 class="page-title">网关与接入</h1>
    <p class="page-sub">把编程工具的 Base URL 指向本地网关，即可使用 auto / auto-pro 按规则路由与额度切换。</p>
    <div class="card">
      <h3>本地网关状态</h3>
      <p>状态：${gw.running ? `<span class="badge ok">运行中</span>` : `<span class="badge err">未运行</span>`}</p>
      <div class="code-snippet">OpenAI 兼容地址：${esc(gw.base_url)}/v1\nAnthropic 兼容地址：${esc(gw.base_url)}\n本地令牌：${esc(st.gateway_token)}</div>
      <div class="actions">
        <button class="btn" id="btn-copy-openai">复制 OpenAI 地址</button>
        <button class="btn" id="btn-copy-token">复制令牌</button>
        ${gw.downgrade_until ? `<span class="badge pro">临时降级生效至 ${fmtTs(gw.downgrade_until)}</span>` : ""}
      </div>
    </div>
    <div class="card">
      <h3>编程工具接入配置</h3>
      <label>Kimi Code（config.toml 中的 provider）</label>
      <div class="code-snippet">[providers.laura]\ntype = "openai"\nbase_url = "${esc(gw.base_url)}/v1"\napi_key = "${esc(st.gateway_token)}"\n\n# 模型名可填 auto（标准档自动路由）或 auto-pro（重任务高档路由）</div>
      <label>Claude Code（Windows PowerShell 环境变量）</label>
      <div class="code-snippet">setx ANTHROPIC_BASE_URL "${esc(gw.base_url)}"\nsetx ANTHROPIC_AUTH_TOKEN "${esc(st.gateway_token)}"\nsetx ANTHROPIC_MODEL "auto"</div>
    </div>
    <div class="card">
      <h3>路由策略</h3>
      <p class="muted" style="margin-top:0">评分根据模型档位、成本、速度与近 1 小时错误率实时计算；编程工具里也可用 <code>auto:smart</code> / <code>auto:fast</code> / <code>auto:stable</code> / <code>auto:cheap</code> 临时指定策略。</p>
      <div class="tags" style="margin-bottom:12px">
        ${STRATEGY_OPTIONS.map(([k, label]) => `<span class="tag ${st.routing_strategy === k ? "on" : ""}" data-strategy="${k}" style="padding:6px 14px">${label}</span>`).join("")}
      </div>
      ${st.routing_strategy === "custom" ? `
        <div class="form-row">
          <div><label>成本权重 (0~3)</label><input id="w-cost" type="number" step="0.1" min="0" max="3" value="${st.strategy_weights.cost}" /></div>
          <div><label>智能权重 (0~3)</label><input id="w-smart" type="number" step="0.1" min="0" max="3" value="${st.strategy_weights.smart}" /></div>
        </div>
        <div class="form-row">
          <div><label>速度权重 (0~3)</label><input id="w-speed" type="number" step="0.1" min="0" max="3" value="${st.strategy_weights.speed}" /></div>
          <div><label>稳定权重 (0~3)</label><input id="w-stable" type="number" step="0.1" min="0" max="3" value="${st.strategy_weights.stable}" /></div>
        </div>` : ""}
      <div class="actions" style="justify-content:space-between;margin:10px 0 6px">
        <strong style="font-size:13px">实时路由顺序预览</strong>
        <div class="actions">
          ${["auto", "auto-pro", "auto-fast"].map((a) => `<button class="btn sm ${state.previewAlias === a ? "primary" : ""}" data-preview-alias="${a}">${a}</button>`).join("")}
        </div>
      </div>
      <div id="route-preview-list">${renderRoutePreviewRows()}</div>
    </div>
    <div class="card">
      <h3>路由与秘书设置</h3>
      <div class="form-row">
        <div><label>网关端口（保存后重启应用生效）</label><input id="s-port" type="number" value="${st.gateway_port}" /></div>
        <div><label>本地访问令牌</label><input id="s-token" value="${esc(st.gateway_token)}" /></div>
      </div>
      <div class="form-row">
        <div><label>秘书大脑（API 渠道）</label><select id="s-sec-asset">
          <option value="">自动选择可用 API 渠道</option>
          ${state.identities.flatMap((a) => a.channels.filter((c) => c.kind === "api" && c.has_key).map((c) => `<option value="${esc(a.id)}|${esc(c.id)}" ${st.secretary_channel_id === c.id ? "selected" : ""}>${esc(a.name)} / ${esc(c.name)}</option>`)).join("")}
        </select></div>
        <div><label>秘书模型名</label><input id="s-sec-model" value="${esc(st.secretary_model ?? "")}" placeholder="留空则取该渠道首个模型" /></div>
      </div>
      <div class="form-item"><label><input id="s-auto" type="checkbox" ${st.auto_approve_simple ? "checked" : ""} style="width:auto" /> 简单任务自动生成后直接执行（默认关闭）</label></div>
      <button class="btn primary" id="btn-save-settings">保存设置</button>
    </div>
  `;
  document.getElementById("btn-copy-openai")!.addEventListener("click", () => {
    navigator.clipboard.writeText(`${gw.base_url}/v1`);
    toast("已复制 OpenAI 地址");
  });
  document.getElementById("btn-copy-token")!.addEventListener("click", () => {
    navigator.clipboard.writeText(st.gateway_token);
    toast("已复制令牌");
  });
  el.querySelectorAll("[data-strategy]").forEach((t) => t.addEventListener("click", async () => {
    const k = (t as HTMLElement).dataset.strategy!;
    const next: Settings = { ...state.settings!, routing_strategy: k };
    await api.saveSettings(next);
    state.settings = next;
    renderView();
    toast(`已切换路由策略：${(t as HTMLElement).textContent}`);
  }));
  el.querySelectorAll("[data-preview-alias]").forEach((b) => b.addEventListener("click", () => {
    state.previewAlias = (b as HTMLElement).dataset.previewAlias!;
    renderView();
  }));
  document.getElementById("btn-save-settings")!.addEventListener("click", async () => {
    const next: Settings = {
      gateway_port: Number((document.getElementById("s-port") as HTMLInputElement).value) || 18787,
      gateway_token: (document.getElementById("s-token") as HTMLInputElement).value.trim(),
      secretary_identity_id: ((document.getElementById("s-sec-asset") as HTMLSelectElement).value.split("|")[0]) || null,
      secretary_channel_id: ((document.getElementById("s-sec-asset") as HTMLSelectElement).value.split("|")[1]) || null,
      secretary_model: (document.getElementById("s-sec-model") as HTMLInputElement).value.trim() || null,
      auto_approve_simple: (document.getElementById("s-auto") as HTMLInputElement).checked,
      routing_strategy: state.settings!.routing_strategy,
      strategy_weights: {
        cost: document.getElementById("w-cost") ? Number(formVal("w-cost")) || 0 : state.settings!.strategy_weights.cost,
        smart: document.getElementById("w-smart") ? Number(formVal("w-smart")) || 0 : state.settings!.strategy_weights.smart,
        speed: document.getElementById("w-speed") ? Number(formVal("w-speed")) || 0 : state.settings!.strategy_weights.speed,
        stable: document.getElementById("w-stable") ? Number(formVal("w-stable")) || 0 : state.settings!.strategy_weights.stable,
      },
    };
    await api.saveSettings(next);
    await refresh();
    renderShell();
    toast("设置已保存");
  });
}



async function boot() {
  try {
    await refresh();
    renderShell();
    await api.onEvent<{ approval_id: string; task_id: string; command: string; reason: string }>("task://approval", (payload) => {
      state.pendingApproval = payload;
      if (state.view === "secretary" && state.wfViewMode === "3d" && wf3d && state.plan) {
        wf3d.update(nodesFor3D(state.plan), state.plan.goal, buildConsoleData());
      } else if (state.view === "secretary") {
        renderView();
      }
    });
    await api.onEvent("router://quota-exhausted", (payload) => {
      state.quotaAlert = payload;
      renderView();
    });
    await api.onEvent<TaskPlan>("task://progress", (plan) => {
      const idx = state.tasks.findIndex((t) => t.id === plan.id);
      if (idx >= 0) state.tasks[idx] = plan;
      if (state.plan?.id !== plan.id) return;
      state.plan = plan;
      if (state.view === "secretary") {
        if (state.wfViewMode === "3d" && wf3d) {
          wf3d.update(nodesFor3D(plan), plan.goal, buildConsoleData());
          return;
        }
        const area = document.getElementById("chat-timeline");
        if (area) {
          area.innerHTML = plan.nodes?.length ? renderWorkflowPlan(plan) : renderPlan(plan);
          bindPlanButtons();
          scrollChatToBottom(true);
        }
      }
    });
    await api.onEvent<TaskPlan>("task://done", async (plan) => {
      const isCurrent = state.plan?.id === plan.id;
      if (isCurrent) {
        state.busy = false;
        state.plan = plan;
      }
      await refresh();
      if (!isCurrent) return;
      if (state.view === "secretary" && state.wfViewMode === "3d" && wf3d) {
        wf3d.update(nodesFor3D(plan), plan.goal, buildConsoleData());
      } else {
        renderShell();
      }
    });
    window.addEventListener("resize", () => wf3d?.resize());
    setInterval(async () => {
      state.gw = await api.gatewayStatus();
    }, 5000);
  } catch (e) {
    document.getElementById("app")!.innerHTML = `<div style="padding:40px">初始化失败：${esc(e)}</div>`;
  }
}

boot();
