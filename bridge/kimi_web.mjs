import { chromium } from "playwright-core";
import path from "node:path";
import fs from "node:fs";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PROFILE_DIR = path.join(__dirname, "profile");
const EDGE_EXE = "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe";

function out(obj) {
  process.stdout.write(JSON.stringify(obj) + "\n");
}

function argVal(name, fallback = "") {
  const i = process.argv.indexOf(name);
  return i >= 0 && process.argv[i + 1] ? process.argv[i + 1] : fallback;
}

async function launch() {
  fs.mkdirSync(PROFILE_DIR, { recursive: true });
  return chromium.launchPersistentContext(PROFILE_DIR, {
    executablePath: EDGE_EXE,
    headless: false,
    viewport: { width: 1100, height: 760 },
    args: ["--disable-blink-features=AutomationControlled", "--no-proxy-server"],
    ignoreDefaultArgs: ["--enable-automation"],
  });
}

async function waitLoggedIn(page, timeoutMs = 15000) {
  const editor = page.locator('[contenteditable="true"], textarea').first();
  try {
    await editor.waitFor({ state: "visible", timeout: timeoutMs });
    return true;
  } catch {
    return false;
  }
}

async function cmdLogin() {
  const ctx = await launch();
  const page = ctx.pages()[0] ?? (await ctx.newPage());
  await page.goto("https://www.kimi.com/", { waitUntil: "domcontentloaded" });
  const deadline = Date.now() + 600000;
  let ok = false;
  while (Date.now() < deadline) {
    await page.waitForTimeout(2000);
    const text = await page.locator("body").innerText().catch(() => "");
    const loggedOutHint = text.includes("登录以同步历史会话");
    const hasAvatar = (await page.locator('img[src*="avatar"], [class*="user-info"], [class*="avatar"]').count()) > 0;
    if (!loggedOutHint && (hasAvatar || /Allegretto|Andante|登月者|Plus|Pro/.test(text))) {
      ok = true;
      break;
    }
  }
  await ctx.close();
  out(ok ? { ok: true } : { ok: false, error: "等待登录超时" });
}

async function cmdSyncQuota() {
  const ctx = await launch();
  const page = ctx.pages()[0] ?? (await ctx.newPage());
  try {
    await page.goto("https://www.kimi.com/settings/subscription", { waitUntil: "domcontentloaded" });
    const ok = await page
      .getByText(/总使用量/)
      .first()
      .waitFor({ state: "visible", timeout: 20000 })
      .then(() => true)
      .catch(() => false);
    if (!ok) {
      out({ ok: false, code: "NEED_LOGIN", error: "浏览器未登录 Kimi，请先点击「打开网页登录」" });
      return;
    }
    await page.waitForTimeout(800);
    const text = await page.locator("body").innerText();
    const total = text.match(/总使用量\s*([\d.]+)%/);
    const m5 = text.match(/5\s*小时用量[\s\S]*?Code\s*([\d.]+)%/);
    const m7 = text.match(/7\s*天用量[\s\S]*?Code\s*([\d.]+)%/);
    const exp = text.match(/有效期至[：:]\s*([\d-]+)/);
    out({
      ok: true,
      total_used_pct: total ? Number(total[1]) : null,
      code_5h_used_pct: m5 ? Number(m5[1]) : null,
      code_7d_used_pct: m7 ? Number(m7[1]) : null,
      expires_at: exp ? exp[1] : null,
    });
  } finally {
    await ctx.close();
  }
}

const MODEL_MAP = {
  fast: "快速",
  k28: "K2.8 Preview",
  "k31-pro": "K3.1 Pro",
  k3: "K3",
};

function matchesModel(text, target) {
  const first = text.trim().split("\n")[0].trim();
  if (target === "K3") return first === "K3";
  return first.startsWith(target);
}

async function selectWebModel(page, mode) {
  if (mode === "current") return "当前模型";
  const target = MODEL_MAP[mode] ?? mode;
  const trigger = page.locator(".current-model:visible").last();
  const currentText = (await trigger.innerText().catch(() => "")).trim();
  if (matchesModel(currentText, target)) {
    return target;
  }
  let step = "trigger";
  try {
    await trigger.click({ timeout: 6000 });
    await page.waitForTimeout(600);
    step = "menuitem";
    const menu = page.locator('div[role="menu"]:visible').last();
    const escaped = target.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    await menu.locator('[class*="item"], [role="menuitem"], [role="menuitemradio"]').filter({ hasText: new RegExp("^" + escaped) }).first().click({ timeout: 6000 });
    await page.waitForTimeout(500);
    if (await menu.isVisible().catch(() => false)) {
      await page.keyboard.press("Escape");
    }
    const after = (await trigger.innerText().catch(() => "")).trim();
    if (!matchesModel(after, target)) {
      throw new Error(`切换后模型为「${after.replace(/\n/g, " ")}」，非目标「${target}」`);
    }
    return target;
  } catch (e) {
    await page.keyboard.press("Escape").catch(() => {});
    throw new Error(`切换网页模型失败(${step})，已中止发送：` + String(e?.message ?? e).split("\n")[0].slice(0, 100));
  }
}

async function cmdAsk() {
  const mode = argVal("--mode", "fast");
  const prompt = argVal("--prompt", "");
  if (!prompt.trim()) {
    out({ ok: false, error: "prompt 为空" });
    return;
  }
  const ctx = await launch();
  const page = ctx.pages()[0] ?? (await ctx.newPage());
  try {
    await page.goto("https://www.kimi.com/", { waitUntil: "domcontentloaded" });
    const logged = await waitLoggedIn(page, 20000);
    if (!logged) {
      out({ ok: false, code: "NEED_LOGIN", error: "浏览器未登录 Kimi，请先点击「打开网页登录」" });
      return;
    }
    const usedModel = await selectWebModel(page, mode);
    const editor = page.locator('[contenteditable="true"]').first();
    await editor.click();
    await page.keyboard.insertText(prompt);
    await page.waitForTimeout(200);

    const beforeCount = await page.locator('[class*="segment"], [class*="message"], [class*="markdown"]').count();
    await page.keyboard.press("Enter");

    await page.waitForTimeout(1500);
    let lastText = "";
    let stableRounds = 0;
    const deadline = Date.now() + 150000;
    while (Date.now() < deadline) {
      await page.waitForTimeout(1200);
      const stopVisible = await page
        .locator('button:has-text("停止"), [aria-label*="停止"], [class*="stop"]')
        .first()
        .isVisible()
        .catch(() => false);
      const candidates = page.locator(".markdown, [class*='markdown-body'], [class*='segment-content'], [class*='message-content']");
      const n = await candidates.count();
      let cur = "";
      if (n > beforeCount) {
        cur = (await candidates.nth(n - 1).innerText()).trim();
      } else if (n > 0) {
        cur = (await candidates.nth(n - 1).innerText()).trim();
      }
      if (cur && cur === lastText && !stopVisible) {
        stableRounds += 1;
        if (stableRounds >= 2) break;
      } else {
        stableRounds = 0;
        lastText = cur;
      }
    }
    if (!lastText) {
      const body = await page.locator("body").innerText();
      out({ ok: false, error: "未读取到回复内容", tail: body.slice(-800) });
      return;
    }
    out({ ok: true, model: usedModel, text: lastText });
  } finally {
    await ctx.close();
  }
}

const cmd = process.argv[2];
try {
  if (cmd === "login") await cmdLogin();
  else if (cmd === "sync-quota") await cmdSyncQuota();
  else if (cmd === "ask") await cmdAsk();
  else out({ ok: false, error: "unknown command" });
} catch (e) {
  out({ ok: false, error: String(e?.message ?? e) });
}
