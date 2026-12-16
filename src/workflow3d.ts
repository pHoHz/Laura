import * as THREE from "three";
import { CSS3DObject, CSS3DRenderer } from "three/examples/jsm/renderers/CSS3DRenderer.js";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import type { WorkflowNode } from "./api";

const S = 100;
const X_STEP = 5.2 * S;
const Y_STEP = 4.1 * S;
const TASK_W = 3.0 * S;
const DIALOG_OFFSET_Y = -1.58 * S;

export interface ButlerMessage {
  role: "user" | "butler" | "system" | "error";
  text: string;
}

export interface ButlerConsoleData {
  draft: string;
  placeholder: string;
  running: boolean;
  pending: boolean;
  hasPlan: boolean;
  statusText: string;
  strategy: string;
  strategies: [string, string][];
  autoApprove: boolean;
  secretaryName: string;
  messages: ButlerMessage[];
  approval: { command: string; reason: string } | null;
}

export interface ButlerConsoleHandlers {
  onDraft: (text: string) => void;
  onSubmit: () => void;
  onConfirmRun: () => void;
  onAbort: () => void;
  onFork: () => void;
  onStrategy: (val: string) => void;
  onAutoApprove: (val: boolean) => void;
  onApproval: (ok: boolean) => void;
  onRoamChange?: (active: boolean) => void;
}

interface NodeEntry {
  group: THREE.Group;
  taskObj: CSS3DObject;
  dialogObj: CSS3DObject;
  taskEl: HTMLElement;
  dialogEl: HTMLElement;
  frame: THREE.LineSegments;
  hitMesh: THREE.Mesh;
  plates: THREE.Mesh[];
  vLine: THREE.Line;
  lastTaskHtml: string;
  lastDialogHtml: string;
  targetPos: THREE.Vector3;
  bornAt: number;
}

interface LinkEntry {
  childId: string;
  line: THREE.Line;
}

export interface Workflow3DHandle {
  update: (nodes: WorkflowNode[], goal: string, consoleData?: ButlerConsoleData) => void;
  setDraft: (text: string) => void;
  resetView: () => void;
  toggleRoam: () => void;
  resize: () => void;
  dispose: () => void;
}

function esc(s: unknown): string {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]!));
}

function clip(s: string, max: number): string {
  const clean = (s ?? "").replace(/\s+/g, " ").trim();
  return clean.length > max ? clean.slice(0, max) + "…" : clean;
}

function statusMeta(status: string): [string, string] {
  switch (status) {
    case "running": return ["● 执行中", "#2563eb"];
    case "reviewing": return ["🔍 审查中", "#7c3aed"];
    case "decomposing": return ["⑂ 拆解中", "#2563eb"];
    case "waiting_children": return ["⏳ 等待合并", "#64748b"];
    case "merged": return ["✓ 已向上合并", "#16a34a"];
    case "reassign": return ["↻ 换人重试", "#d97706"];
    case "failed": return ["✕ 失败", "#dc2626"];
    case "aborted": return ["■ 已中止", "#dc2626"];
    default: return ["○ 待派单", "#64748b"];
  }
}

function taskCardHtml(n: WorkflowNode, goal: string, childStats?: [number, number]): string {
  const [label, color] = statusMeta(n.status);
  const isRoot = !n.parent_id;
  const stats = childStats && childStats[1] > 0 ? ` · 子任务 ${childStats[0]}/${childStats[1]}` : "";
  const worker = n.worker_label || n.model || (isRoot ? clip(goal, 32) : "待分配人手");
  return `<div class="wf3d-task ${isRoot ? "root" : ""}">
    <div class="wf3d-task-head">
      <span class="wf3d-task-title">${isRoot ? "🎯" : "📦"} ${esc(n.title)}</span>
      <span class="wf3d-task-status" style="color:${color}">${label}</span>
    </div>
    <div class="wf3d-task-worker">${esc(worker)}${esc(stats)}</div>
  </div>`;
}

function dialogCardHtml(n: WorkflowNode, childStats?: [number, number]): string {
  const isRoot = !n.parent_id;
  const out = clip(n.output ?? "", 260);
  const note = clip(n.review_note ?? "", 180);
  const attempt = n.attempts > 1 ? `（第 ${n.attempts} 次尝试）` : "";
  let bubbles = "";
  if (isRoot) {
    bubbles += `<div class="wf3d-bubble butler"><b>管家 → 父智能体</b><br/>${esc(clip(n.spec, 180))}</div>`;
    if (n.status === "decomposing") {
      bubbles += `<div class="wf3d-bubble think"><b>父智能体 · 思考</b><br/>正在分析目标结构，判断是否需要拆分子任务…</div>`;
    } else if (childStats && childStats[1] > 0 && n.status !== "merged") {
      bubbles += `<div class="wf3d-bubble think"><b>父智能体 · 统筹</b><br/>已拆出 ${childStats[1]} 个子任务，当前完成并合并 ${childStats[0]} 个。</div>`;
    }
    if (out) bubbles += `<div class="wf3d-bubble agent"><b>父智能体 → 管家</b><br/>${esc(out)}</div>`;
    if (note) bubbles += `<div class="wf3d-bubble review"><b>汇总 / 审查</b><br/>${esc(note)}</div>`;
  } else {
    bubbles += `<div class="wf3d-bubble butler"><b>父智能体 → 子智能体${attempt}</b><br/>${esc(clip(n.spec, 180))}</div>`;
    if (n.status === "running") {
      bubbles += `<div class="wf3d-bubble think"><b>子智能体 · 执行中</b><br/>${esc(n.worker_label || n.model || "正在处理工作单")} 正在项目目录内读写与验证…</div>`;
    } else if (n.status === "reviewing") {
      bubbles += `<div class="wf3d-bubble think"><b>父智能体 · 审查中</b><br/>正在核对交付成果是否符合父级目标…</div>`;
    }
    if (out) bubbles += `<div class="wf3d-bubble agent"><b>子智能体 → 父智能体</b><br/>${esc(out)}</div>`;
    if (note) bubbles += `<div class="wf3d-bubble review"><b>父智能体 · 审查</b><br/>${esc(note)}</div>`;
  }
  return `<div class="wf3d-dialog ${isRoot ? "root" : ""}">
    <div class="wf3d-dialog-title">${isRoot ? "管家 ↔ 父智能体 · 思考与统筹" : "父智能体 ↔ 子智能体 · 派单与审查"}</div>
    <div class="wf3d-bubbles">${bubbles || '<div class="wf3d-empty">等待对话…</div>'}</div>
  </div>`;
}

interface LayoutResult {
  pos: Map<string, THREE.Vector3>;
  childStats: Map<string, [number, number]>;
  center: THREE.Vector3;
  width: number;
  height: number;
}

function computeLayout(nodes: WorkflowNode[]): LayoutResult {
  const pos = new Map<string, THREE.Vector3>();
  const childStats = new Map<string, [number, number]>();
  const byParent = new Map<string, WorkflowNode[]>();
  for (const n of nodes) {
    const key = n.parent_id ?? "__root__";
    if (!byParent.has(key)) byParent.set(key, []);
    byParent.get(key)!.push(n);
  }
  for (const list of byParent.values()) list.sort((a, b) => a.sort_order - b.sort_order);

  let leafY = 0;
  const visit = (n: WorkflowNode): number => {
    const kids = byParent.get(n.id) ?? [];
    const done = kids.filter((k) => k.status === "merged").length;
    childStats.set(n.id, [done, kids.length]);
    let y: number;
    if (kids.length === 0) {
      y = leafY;
      leafY -= Y_STEP;
    } else {
      const ys = kids.map((k) => visit(k));
      y = (ys[0] + ys[ys.length - 1]) / 2;
    }
    pos.set(n.id, new THREE.Vector3(n.depth * X_STEP, y, 0));
    return y;
  };
  for (const r of byParent.get("__root__") ?? []) visit(r);

  if (pos.size === 0) {
    return { pos, childStats, center: new THREE.Vector3(-1.2 * S, -0.6 * S, 0), width: 6 * S, height: 4 * S };
  }
  const box = new THREE.Box3();
  for (const p of pos.values()) {
    box.expandByPoint(p.clone().add(new THREE.Vector3(-TASK_W / 2, -2.6 * S, 0)));
    box.expandByPoint(p.clone().add(new THREE.Vector3(TASK_W / 2, 0.4 * S, 0)));
  }
  const center = box.getCenter(new THREE.Vector3());
  const size = box.getSize(new THREE.Vector3());
  return { pos, childStats, center, width: size.x, height: size.y };
}

export function mountWorkflow3D(
  container: HTMLElement,
  initialConsole?: ButlerConsoleData,
  handlers?: ButlerConsoleHandlers
): Workflow3DHandle {
  const width = container.clientWidth || 900;
  const height = container.clientHeight || 560;
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0xf8fafc);
  scene.fog = new THREE.Fog(0xf8fafc, 16 * S, 40 * S);

  const EYE_HEIGHT = 1.65 * S;
  const GRAVITY = 22 * S;
  const JUMP_SPEED = 8.2 * S;
  const WALK_SPEED = 5.5 * S;

  const camera = new THREE.PerspectiveCamera(48, width / height, 2, 60000);
  camera.position.set(-1.2 * S, -3.4 * S, 10.2 * S);

  const webgl = new THREE.WebGLRenderer({ antialias: true });
  webgl.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  webgl.setSize(width, height);
  webgl.domElement.style.position = "absolute";
  webgl.domElement.style.inset = "0";
  container.appendChild(webgl.domElement);

  const cssRenderer = new CSS3DRenderer();
  cssRenderer.setSize(width, height);
  cssRenderer.domElement.style.position = "absolute";
  cssRenderer.domElement.style.inset = "0";
  cssRenderer.domElement.style.pointerEvents = "none";
  container.appendChild(cssRenderer.domElement);

  scene.add(new THREE.HemisphereLight(0xffffff, 0xe2e8f0, 1.4));
  const dirLight = new THREE.DirectionalLight(0xffffff, 1.2);
  dirLight.position.set(4 * S, 10 * S, 6 * S);
  scene.add(dirLight);

  const grid = new THREE.GridHelper(120 * S, 120, 0xf1a3a3, 0xe6ebf2);
  (grid.material as THREE.Material).transparent = true;
  (grid.material as THREE.Material).opacity = 0.55;
  grid.position.y = -3.6 * S;
  scene.add(grid);

  const entries = new Map<string, NodeEntry>();
  const links: LinkEntry[] = [];
  const linkGroup = new THREE.Group();
  scene.add(linkGroup);

  const raycaster = new THREE.Raycaster();
  const pointer = new THREE.Vector2();
  const tmpVecA = new THREE.Vector3();
  const tmpVecB = new THREE.Vector3();
  let focusedId: string | null = null;
  let currentSpaceKey = "";
  let groundY = -5.1 * S;
  let velocityY = 0;
  let onGround = true;
  let jumpQueued = false;
  let layoutSize = { width: 6.6 * S, height: 4.0 * S };
  const layoutCenter = new THREE.Vector3(-1.2 * S, -0.6 * S, 0);

  const CONSOLE_FOLLOW_DIST = 6.2 * S;
  const CONSOLE_TILT = -0.4;
  const spaceAnchor = new THREE.Vector3(-1.2 * S, -3.75 * S, 2.4 * S);
  const consoleGroup = new THREE.Group();
  consoleGroup.rotation.order = "YXZ";
  consoleGroup.position.set(-1.2 * S, -4.8 * S, 8.6 * S);
  scene.add(consoleGroup);
  let consoleCollapsed = false;

  const consoleEl = document.createElement("div");
  consoleEl.className = "wf3d-console";
  consoleEl.style.position = "absolute";
  consoleEl.innerHTML = `
    <div class="wf3d-console-head">
      <span class="wf3d-console-title">✦ 调度秘书 · 空间指挥台</span>
      <span class="wf3d-console-status"></span>
      <button class="wf3d-console-focus" data-act="toggle" title="收起指挥台">▾</button>
    </div>
    <div class="wf3d-console-msgs"></div>
    <div class="wf3d-console-approval" style="display:none"></div>
    <textarea class="wf3d-console-input" rows="2"></textarea>
    <div class="wf3d-console-bar">
      <div class="wf3d-console-left">
        <div class="wf3d-strat">
          <button class="wf3d-strat-btn" data-act="strat"></button>
          <div class="wf3d-strat-menu" style="display:none"></div>
        </div>
        <label class="wf3d-auto" title="计划不超过 2 步时自动开始执行"><input type="checkbox" data-act="auto" /> 自动执行</label>
        <span class="wf3d-sec-name"></span>
      </div>
      <div class="wf3d-console-actions"></div>
    </div>
  `;
  for (const ev of ["pointerdown", "pointerup", "pointermove", "wheel", "click", "dblclick", "contextmenu"]) {
    consoleEl.addEventListener(ev, (e) => e.stopPropagation());
  }
  const consoleObj = new CSS3DObject(consoleEl);
  consoleGroup.add(consoleObj);

  const consolePlateGeo = new THREE.BoxGeometry(5.84 * S, 2.28 * S, 0.05 * S);
  const consolePlate = new THREE.Mesh(
    consolePlateGeo,
    new THREE.MeshStandardMaterial({ color: 0xffffff, roughness: 0.5, metalness: 0.02, transparent: true, opacity: 0.32 })
  );
  consolePlate.position.set(0, 0, -2.6);
  consoleGroup.add(consolePlate);
  const consoleFrame = new THREE.LineSegments(
    new THREE.EdgesGeometry(consolePlateGeo),
    new THREE.LineBasicMaterial({ color: 0xef4444 })
  );
  consoleFrame.position.set(0, 0, -2.6);
  consoleGroup.add(consoleFrame);

  new GLTFLoader().load("sparrow.glb", (gltf) => {
    const model = gltf.scene;
    model.traverse((o) => {
      if (o instanceof THREE.Mesh) {
        o.frustumCulled = false;
        o.geometry.computeVertexNormals();
        o.material = new THREE.MeshStandardMaterial({
          vertexColors: true,
          roughness: 0.85,
          metalness: 0.0,
        });
      }
    });
    const box = new THREE.Box3().setFromObject(model);
    const size = box.getSize(new THREE.Vector3());
    model.scale.setScalar((1.0 * S) / (size.y || 1));
    const box2 = new THREE.Box3().setFromObject(model);
    model.position.set(
      -(box2.min.x + box2.max.x) / 2,
      -box2.min.y,
      -(box2.min.z + box2.max.z) / 2
    );
    const perch = new THREE.Group();
    perch.add(model);
    perch.position.set(-2.62 * S, 1.14 * S, 0.05 * S);
    perch.rotation.x = -CONSOLE_TILT;
    consoleGroup.add(perch);
  });

  const inputEl = consoleEl.querySelector(".wf3d-console-input") as HTMLTextAreaElement;
  const msgsEl = consoleEl.querySelector(".wf3d-console-msgs") as HTMLElement;
  const statusEl = consoleEl.querySelector(".wf3d-console-status") as HTMLElement;
  const approvalEl = consoleEl.querySelector(".wf3d-console-approval") as HTMLElement;
  const stratBtn = consoleEl.querySelector(".wf3d-strat-btn") as HTMLButtonElement;
  const stratMenu = consoleEl.querySelector(".wf3d-strat-menu") as HTMLElement;
  const autoChk = consoleEl.querySelector("[data-act=auto]") as HTMLInputElement;
  const secNameEl = consoleEl.querySelector(".wf3d-sec-name") as HTMLElement;
  const actionsEl = consoleEl.querySelector(".wf3d-console-actions") as HTMLElement;

  let lastMsgSig = "";
  let lastActionsSig = "";
  let lastApprovalSig = "";
  let lastStrategy = "";

  const updateConsole = (d: ButlerConsoleData) => {
    if (inputEl.value !== d.draft) inputEl.value = d.draft;
    if (inputEl.placeholder !== d.placeholder) inputEl.placeholder = d.placeholder;
    statusEl.textContent = d.statusText ? `● ${d.statusText}` : d.running ? "● 执行中" : "○ 空闲";
    statusEl.className = `wf3d-console-status ${d.statusText || d.running ? "busy" : ""}`;

    const msgSig = JSON.stringify(d.messages);
    if (msgSig !== lastMsgSig) {
      lastMsgSig = msgSig;
      msgsEl.innerHTML = d.messages.map((m) => {
        const who = m.role === "user" ? "你" : m.role === "butler" ? "管家" : m.role === "error" ? "异常" : "状态";
        return `<div class="wf3d-cmsg ${m.role}"><b>${who}</b><span>${esc(m.text)}</span></div>`;
      }).join("");
      msgsEl.scrollTop = msgsEl.scrollHeight;
    }

    const apSig = d.approval ? JSON.stringify(d.approval) : "";
    if (apSig !== lastApprovalSig) {
      lastApprovalSig = apSig;
      if (d.approval) {
        approvalEl.style.display = "";
        approvalEl.innerHTML = `<span class="wf3d-ap-text" title="${esc(d.approval.command)}">⚠️ ${esc(d.approval.reason)}：<code>${esc(clip(d.approval.command, 60))}</code></span>
          <button class="wf3d-mini-btn ok" data-act="ap-yes">允许</button>
          <button class="wf3d-mini-btn no" data-act="ap-no">拒绝</button>`;
      } else {
        approvalEl.style.display = "none";
        approvalEl.innerHTML = "";
      }
    }

    const stratLabel = d.strategies.find(([k]) => k === d.strategy)?.[1] ?? d.strategy;
    stratBtn.textContent = `策略：${stratLabel} ▾`;
    if (lastStrategy !== d.strategy) {
      lastStrategy = d.strategy;
      stratMenu.innerHTML = d.strategies.map(([k, label]) =>
        `<button class="wf3d-strat-item ${k === d.strategy ? "active" : ""}" data-strat="${esc(k)}">${esc(label)}</button>`
      ).join("");
    }
    autoChk.checked = d.autoApprove;
    secNameEl.textContent = `秘书：${d.secretaryName}`;

    const actSig = `${d.hasPlan}|${d.running}|${d.pending}`;
    if (actSig !== lastActionsSig) {
      lastActionsSig = actSig;
      const sendLabel = d.pending ? "重新规划 ⏎" : d.hasPlan ? "插入指令 ⏎" : "生成计划 ⏎";
      actionsEl.innerHTML = `
        ${d.hasPlan ? `<button class="wf3d-btn" data-act="fork" title="复制当前空间上下文，派生独立新空间">⑂ 派生</button>` : ""}
        ${d.running ? `<button class="wf3d-btn danger" data-act="abort">■ 强制结束</button>` : ""}
        ${d.pending && !d.running ? `<button class="wf3d-btn primary" data-act="run">确认执行 ⏎</button>` : ""}
        ${!d.running ? `<button class="wf3d-btn ${d.hasPlan && !d.pending ? "" : "primary"}" data-act="send">${sendLabel}</button>` : ""}
      `;
    }
  };

  inputEl.addEventListener("focus", () => {
    if (document.pointerLockElement === container) document.exitPointerLock();
  });
  inputEl.addEventListener("input", () => handlers?.onDraft(inputEl.value));
  inputEl.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      handlers?.onSubmit();
    }
  });
  consoleEl.addEventListener("click", (e) => {
    const btn = (e.target as HTMLElement).closest("button") as HTMLElement | null;
    if (!btn) return;
    btn.blur();
    const strat = btn.dataset.strat;
    if (strat) {
      stratMenu.style.display = "none";
      handlers?.onStrategy(strat);
      return;
    }
    switch (btn.dataset.act) {
      case "toggle": toggleConsole(); break;
      case "strat": stratMenu.style.display = stratMenu.style.display === "none" ? "" : "none"; break;
      case "send": handlers?.onSubmit(); break;
      case "run": handlers?.onConfirmRun(); break;
      case "abort": handlers?.onAbort(); break;
      case "fork": handlers?.onFork(); break;
      case "ap-yes": handlers?.onApproval(true); break;
      case "ap-no": handlers?.onApproval(false); break;
    }
  });
  autoChk.addEventListener("change", () => handlers?.onAutoApprove(autoChk.checked));
  if (initialConsole) updateConsole(initialConsole);

  const clearLinks = () => {
    for (const l of links) {
      linkGroup.remove(l.line);
      l.line.geometry.dispose();
      (l.line.material as THREE.Material).dispose();
    }
    links.length = 0;
  };

  const updateLinkGeometry = (l: LinkEntry) => {
    const child = entries.get(l.childId);
    if (!child) return;
    const parentId = child.group.userData.parentId as string | null;
    const parent = parentId ? entries.get(parentId) : null;
    if (!parent) return;
    const p = parent.group.position;
    const c = child.group.position;
    const a = new THREE.Vector3(p.x + 1.52 * S, p.y, p.z - 2.2);
    const b = new THREE.Vector3(c.x - 1.52 * S, c.y, c.z - 2.2);
    const midX = (a.x + b.x) / 2;
    l.line.geometry.setFromPoints([a, new THREE.Vector3(midX, a.y, a.z), new THREE.Vector3(midX, b.y, b.z), b]);
  };

  const toggleConsole = () => {
    consoleCollapsed = !consoleCollapsed;
    consoleEl.classList.toggle("collapsed", consoleCollapsed);
    consolePlate.scale.y = consoleCollapsed ? 0.14 : 1;
    consoleFrame.scale.y = consoleCollapsed ? 0.14 : 1;
    const btn = consoleEl.querySelector("[data-act=toggle]") as HTMLButtonElement;
    btn.textContent = consoleCollapsed ? "▸" : "▾";
    btn.title = consoleCollapsed ? "展开指挥台" : "收起指挥台";
    if (consoleCollapsed && document.activeElement === inputEl) inputEl.blur();
  };

  const keysDown = new Set<string>();
  const lookEuler = new THREE.Euler(0, 0, 0, "YXZ");
  const fwdVec = new THREE.Vector3();
  const rightVec = new THREE.Vector3();
  let isLooking = false;
  let lookPointerId: number | null = null;
  let roamActive = false;
  let lookYaw = 0;
  let lookPitch = 0.1;
  let speedScale = 1;
  let downX = 0;
  let downY = 0;
  let downBtn = -1;

  const consoleYOffset = () => (consoleCollapsed ? -1.84 * S : -0.88 * S);

  const snapConsoleToCamera = () => {
    const fx = -Math.sin(lookYaw);
    const fz = -Math.cos(lookYaw);
    consoleGroup.position.set(
      camera.position.x + fx * CONSOLE_FOLLOW_DIST,
      camera.position.y + consoleYOffset(),
      camera.position.z + fz * CONSOLE_FOLLOW_DIST
    );
    consoleGroup.rotation.set(CONSOLE_TILT, lookYaw, 0);
  };

  const respawn = () => {
    velocityY = 0;
    onGround = true;
    jumpQueued = false;
    lookYaw = 0;
    lookPitch = 0.12;
    camera.quaternion.setFromEuler(lookEuler.set(lookPitch, lookYaw, 0, "YXZ"));
    const backDist = Math.max(8.2 * S, layoutSize.height * 1.15 + 3.5 * S);
    camera.position.set(spaceAnchor.x, groundY + EYE_HEIGHT, spaceAnchor.z + backDist);
    snapConsoleToCamera();
  };

  const resetView = () => {
    focusedId = null;
    respawn();
    entries.forEach((e) => (e.frame.material as THREE.LineBasicMaterial).color.setHex(e.group.userData.isRoot ? 0xdc2626 : 0xef4444));
  };

  const isTyping = () => {
    const el = document.activeElement as HTMLElement | null;
    if (!el) return false;
    const tag = el.tagName;
    return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || el.isContentEditable;
  };

  const onPointerDown = (ev: PointerEvent) => {
    downX = ev.clientX;
    downY = ev.clientY;
    downBtn = ev.button;
    if ((ev.button === 2 || ev.button === 0) && !roamActive) {
      if (ev.button === 2) {
        ev.preventDefault();
        if (isTyping()) (document.activeElement as HTMLElement).blur();
      }
      isLooking = true;
      lookPointerId = ev.pointerId;
      container.setPointerCapture(ev.pointerId);
      container.style.cursor = "none";
    }
  };

  const onPointerMove = (ev: PointerEvent) => {
    if (!roamActive && (!isLooking || ev.pointerId !== lookPointerId)) return;
    lookYaw -= ev.movementX * 0.0025;
    lookPitch = THREE.MathUtils.clamp(lookPitch - ev.movementY * 0.0025, -1.45, 1.45);
    camera.quaternion.setFromEuler(lookEuler.set(lookPitch, lookYaw, 0, "YXZ"));
  };

  const stopLooking = (ev: PointerEvent) => {
    if (isLooking && ev.pointerId === lookPointerId) {
      isLooking = false;
      lookPointerId = null;
      if (!roamActive) container.style.cursor = "";
      if (container.hasPointerCapture(ev.pointerId)) container.releasePointerCapture(ev.pointerId);
    }
  };

  const onWheel = (ev: WheelEvent) => {
    ev.preventDefault();
    ev.stopPropagation();
    speedScale = THREE.MathUtils.clamp(speedScale * (ev.deltaY > 0 ? 0.88 : 1.14), 0.4, 3);
  };

  const onContextMenu = (ev: Event) => ev.preventDefault();

  const onKeyDown = (ev: KeyboardEvent) => {
    if (ev.code === "Escape") {
      if (isTyping()) (document.activeElement as HTMLElement).blur();
      keysDown.clear();
      jumpQueued = false;
      return;
    }
    if (isTyping() || ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (["KeyW", "KeyA", "KeyS", "KeyD", "Space", "ShiftLeft", "ShiftRight"].includes(ev.code)) {
      keysDown.add(ev.code);
      if (ev.code === "Space") {
        jumpQueued = true;
        ev.preventDefault();
      }
    } else if (ev.code === "KeyR" && !ev.repeat) {
      resetView();
    }
  };
  const onKeyUp = (ev: KeyboardEvent) => keysDown.delete(ev.code);
  const onWindowBlur = () => { keysDown.clear(); jumpQueued = false; isLooking = false; lookPointerId = null; container.style.cursor = ""; };

  const onPointerLockChange = () => {
    roamActive = document.pointerLockElement === container;
    keysDown.clear();
    jumpQueued = false;
    container.style.cursor = roamActive ? "none" : "";
    handlers?.onRoamChange?.(roamActive);
  };

  const toggleRoam = () => {
    if (document.pointerLockElement === container) {
      document.exitPointerLock();
    } else {
      if (isTyping()) (document.activeElement as HTMLElement).blur();
      container.requestPointerLock();
    }
  };

  container.addEventListener("pointerdown", onPointerDown);
  container.addEventListener("wheel", onWheel, { passive: false, capture: true });
  container.addEventListener("contextmenu", onContextMenu);
  document.addEventListener("pointermove", onPointerMove);
  document.addEventListener("pointerup", stopLooking);
  document.addEventListener("pointercancel", stopLooking);
  document.addEventListener("pointerlockchange", onPointerLockChange);
  window.addEventListener("keydown", onKeyDown);
  window.addEventListener("keyup", onKeyUp);
  window.addEventListener("blur", onWindowBlur);

  const onClick = (ev: MouseEvent) => {
    if (downBtn !== 0 || roamActive || Math.hypot(ev.clientX - downX, ev.clientY - downY) > 6) return;
    const rect = container.getBoundingClientRect();
    pointer.x = ((ev.clientX - rect.left) / rect.width) * 2 - 1;
    pointer.y = -((ev.clientY - rect.top) / rect.height) * 2 + 1;
    raycaster.setFromCamera(pointer, camera);
    const meshes: THREE.Object3D[] = [];
    entries.forEach((e) => meshes.push(e.hitMesh));
    const hit = raycaster.intersectObjects(meshes, false)[0];
    if (hit) {
      focusedId = hit.object.userData.nodeId as string;
      entries.forEach((e, eid) => {
        (e.frame.material as THREE.LineBasicMaterial).color.setHex(
          eid === focusedId ? 0x2563eb : e.group.userData.isRoot ? 0xdc2626 : 0xef4444
        );
      });
    }
  };
  container.addEventListener("click", onClick);

  let raf = 0;
  let lastFrameTime = performance.now();
  const animate = () => {
    raf = requestAnimationFrame(animate);
    const now = performance.now();
    const dt = Math.min(0.05, (now - lastFrameTime) / 1000);
    lastFrameTime = now;

    const eyeY = groundY + EYE_HEIGHT;
    let mx = 0, mz = 0;
    if (!isTyping()) {
      if (keysDown.has("KeyW")) mz -= 1;
      if (keysDown.has("KeyS")) mz += 1;
      if (keysDown.has("KeyA")) mx -= 1;
      if (keysDown.has("KeyD")) mx += 1;
      if ((keysDown.has("Space") || jumpQueued) && onGround) {
        velocityY = JUMP_SPEED;
        onGround = false;
      }
    }
    jumpQueued = false;
    if (mx !== 0 || mz !== 0) {
      const sprint = keysDown.has("ShiftLeft") || keysDown.has("ShiftRight") ? 2.2 : 1;
      const step = WALK_SPEED * speedScale * sprint * dt;
      fwdVec.set(-Math.sin(lookYaw), 0, -Math.cos(lookYaw));
      rightVec.set(Math.cos(lookYaw), 0, -Math.sin(lookYaw));
      const len = Math.hypot(mx, mz);
      camera.position.addScaledVector(fwdVec, (-mz / len) * step);
      camera.position.addScaledVector(rightVec, (mx / len) * step);
    }
    if (!onGround) {
      velocityY -= GRAVITY * dt;
      camera.position.y += velocityY * dt;
      if (camera.position.y <= eyeY) {
        camera.position.y = eyeY;
        velocityY = 0;
        onGround = true;
      }
    } else {
      camera.position.y = eyeY;
    }

    let moving = false;
    entries.forEach((e) => {
      const t = Math.min(1, (now - e.bornAt) / 550);
      const ease = 1 - Math.pow(1 - t, 3);
      e.group.scale.setScalar(0.55 + 0.45 * ease);
      if (e.group.position.distanceToSquared(e.targetPos) > 0.01) {
        e.group.position.lerp(e.targetPos, 0.14);
        moving = true;
      } else {
        e.group.position.copy(e.targetPos);
      }
    });
    if (moving || links.length > 0) {
      for (const l of links) updateLinkGeometry(l);
    }
    const fx = -Math.sin(lookYaw);
    const fz = -Math.cos(lookYaw);
    consoleGroup.position.set(
      camera.position.x + fx * CONSOLE_FOLLOW_DIST,
      camera.position.y + consoleYOffset(),
      camera.position.z + fz * CONSOLE_FOLLOW_DIST
    );
    consoleGroup.rotation.set(CONSOLE_TILT, lookYaw, 0);

    camera.getWorldDirection(tmpVecA);
    consoleGroup.visible = tmpVecB.copy(consoleGroup.position).sub(camera.position).dot(tmpVecA) > 20;
    entries.forEach((e) => {
      e.group.visible = tmpVecB.copy(e.group.position).sub(camera.position).dot(tmpVecA) > 40;
    });

    webgl.render(scene, camera);
    cssRenderer.render(scene, camera);
  };
  animate();

  const update = (nodes: WorkflowNode[], goal: string, consoleData?: ButlerConsoleData) => {
    if (consoleData) updateConsole(consoleData);
    const layout = computeLayout(nodes);
    layoutSize = { width: layout.width, height: layout.height };
    layoutCenter.copy(layout.center);
    spaceAnchor.set(layout.center.x, layout.center.y - layout.height / 2 - 1.15 * S, 2.4 * S);
    grid.position.y = spaceAnchor.y - 1.38 * S;
    groundY = grid.position.y;
    if (onGround) camera.position.y = groundY + EYE_HEIGHT;

    const spaceKey = nodes.find((n) => !n.parent_id)?.id ?? "preview";
    if (spaceKey !== currentSpaceKey) {
      currentSpaceKey = spaceKey;
      respawn();
    }

    const seen = new Set<string>();
    nodes.forEach((n, idx) => {
      seen.add(n.id);
      const pos = layout.pos.get(n.id) ?? new THREE.Vector3(idx * X_STEP, 0, 0);
      const stats = layout.childStats.get(n.id);
      const tHtml = taskCardHtml(n, goal, stats);
      const dHtml = dialogCardHtml(n, stats);
      let entry = entries.get(n.id);
      if (!entry) {
        const group = new THREE.Group();
        group.userData.nodeId = n.id;
        group.userData.parentId = n.parent_id;
        group.userData.isRoot = !n.parent_id;

        const taskWrap = document.createElement("div");
        taskWrap.innerHTML = tHtml;
        const taskEl = taskWrap.firstElementChild as HTMLElement;
        taskEl.style.position = "absolute";
        const taskObj = new CSS3DObject(taskEl);
        taskObj.position.set(0, 0, 0);
        group.add(taskObj);

        const dialogWrap = document.createElement("div");
        dialogWrap.innerHTML = dHtml;
        const dialogEl = dialogWrap.firstElementChild as HTMLElement;
        dialogEl.style.position = "absolute";
        const dialogObj = new CSS3DObject(dialogEl);
        dialogObj.position.set(0, DIALOG_OFFSET_Y, 0);
        group.add(dialogObj);

        const taskPlateGeo = new THREE.BoxGeometry(TASK_W + 2, 0.66 * S, 0.04 * S);
        const taskPlate = new THREE.Mesh(
          taskPlateGeo,
          new THREE.MeshStandardMaterial({ color: 0xffffff, roughness: 0.65, metalness: 0.02 })
        );
        taskPlate.position.set(0, 0, -2.2);
        group.add(taskPlate);
        const frame = new THREE.LineSegments(
          new THREE.EdgesGeometry(taskPlateGeo),
          new THREE.LineBasicMaterial({ color: n.parent_id ? 0xef4444 : 0xdc2626 })
        );
        frame.position.set(0, 0, -2.2);
        group.add(frame);

        const dialogPlateGeo = new THREE.BoxGeometry(3.42 * S, 2.02 * S, 0.04 * S);
        const dialogPlate = new THREE.Mesh(
          dialogPlateGeo,
          new THREE.MeshStandardMaterial({ color: 0xffffff, roughness: 0.65, metalness: 0.02 })
        );
        dialogPlate.position.set(0, DIALOG_OFFSET_Y, -2.2);
        group.add(dialogPlate);
        const dialogFrame = new THREE.LineSegments(
          new THREE.EdgesGeometry(dialogPlateGeo),
          new THREE.LineBasicMaterial({ color: 0x3b82f6, transparent: true, opacity: 0.9 })
        );
        dialogFrame.position.set(0, DIALOG_OFFSET_Y, -2.2);
        group.add(dialogFrame);

        const hitMesh = new THREE.Mesh(
          new THREE.PlaneGeometry(TASK_W, 0.7 * S),
          new THREE.MeshBasicMaterial({ transparent: true, opacity: 0, depthWrite: false })
        );
        hitMesh.userData.nodeId = n.id;
        group.add(hitMesh);

        const vGeo = new THREE.BufferGeometry().setFromPoints([
          new THREE.Vector3(0, -0.33 * S, -2.2),
          new THREE.Vector3(0, -0.57 * S, -2.2),
        ]);
        const vLine = new THREE.Line(
          vGeo,
          new THREE.LineBasicMaterial({ color: 0x3b82f6 })
        );
        group.add(vLine);

        group.position.copy(pos).add(new THREE.Vector3(0, 0.9 * S, 0));
        group.scale.setScalar(0.55);
        scene.add(group);
        entry = {
          group, taskObj, dialogObj, taskEl, dialogEl, frame, hitMesh,
          plates: [taskPlate, dialogPlate, dialogFrame], vLine,
          lastTaskHtml: tHtml, lastDialogHtml: dHtml,
          targetPos: pos.clone(), bornAt: performance.now(),
        };
        entries.set(n.id, entry);
        if (n.parent_id) {
          const line = new THREE.Line(
            new THREE.BufferGeometry(),
            new THREE.LineBasicMaterial({ color: 0xef4444 })
          );
          linkGroup.add(line);
          const link = { childId: n.id, line };
          links.push(link);
          updateLinkGeometry(link);
        }
      } else {
        entry.group.userData.parentId = n.parent_id;
        if (entry.lastTaskHtml !== tHtml) {
          entry.taskEl.innerHTML = tHtml;
          entry.lastTaskHtml = tHtml;
        }
        if (entry.lastDialogHtml !== dHtml) {
          entry.dialogEl.innerHTML = dHtml;
          entry.lastDialogHtml = dHtml;
        }
      }
      entry.targetPos.copy(pos);
    });

    entries.forEach((e, id) => {
      if (!seen.has(id)) {
        scene.remove(e.group);
        e.group.traverse((o) => {
          if (o instanceof THREE.Mesh || o instanceof THREE.Line || o instanceof THREE.LineSegments) {
            o.geometry.dispose();
            (o.material as THREE.Material).dispose();
          }
        });
        entries.delete(id);
      }
    });
    for (let i = links.length - 1; i >= 0; i--) {
      if (!seen.has(links[i].childId)) {
        linkGroup.remove(links[i].line);
        links[i].line.geometry.dispose();
        (links[i].line.material as THREE.Material).dispose();
        links.splice(i, 1);
      }
    }
  };

  const setDraft = (text: string) => {
    inputEl.value = text;
    handlers?.onDraft(text);
    inputEl.focus();
  };

  const resize = () => {
    const w = container.clientWidth || 900;
    const h = container.clientHeight || 560;
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    webgl.setSize(w, h);
    cssRenderer.setSize(w, h);
  };

  const dispose = () => {
    cancelAnimationFrame(raf);
    if (document.pointerLockElement === container) document.exitPointerLock();
    container.removeEventListener("pointerdown", onPointerDown);
    container.removeEventListener("wheel", onWheel, { capture: true });
    container.removeEventListener("contextmenu", onContextMenu);
    container.removeEventListener("click", onClick);
    document.removeEventListener("pointermove", onPointerMove);
    document.removeEventListener("pointerup", stopLooking);
    document.removeEventListener("pointercancel", stopLooking);
    document.removeEventListener("pointerlockchange", onPointerLockChange);
    window.removeEventListener("keydown", onKeyDown);
    window.removeEventListener("keyup", onKeyUp);
    window.removeEventListener("blur", onWindowBlur);
    keysDown.clear();
    clearLinks();
    entries.forEach((e) => scene.remove(e.group));
    entries.clear();
    scene.remove(consoleGroup);
    webgl.dispose();
    container.innerHTML = "";
  };

  return { update, setDraft, resetView, toggleRoam, resize, dispose };
}
