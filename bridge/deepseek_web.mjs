import { chromium } from "playwright-core";
import path from "node:path";
import fs from "node:fs";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PROFILE_DIR = path.join(__dirname, "ds-profile");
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

async function cmdLogin() {
  const ctx = await launch();
  const page = ctx.pages()[0] ?? (await ctx.newPage());
  await page.goto("https://chat.deepseek.com/", { waitUntil: "domcontentloaded" });
  const deadline = Date.now() + 600000;
  let ok = false;
  while (Date.now() < deadline) {
    await page.waitForTimeout(2000);
    if (!page.url().includes("/sign_in")) {
      const editor = page.locator("textarea, [contenteditable='true']").first();
      if (await editor.isVisible().catch(() => false)) {
        ok = true;
        break;
      }
    }
  }
  await ctx.close();
  out(ok ? { ok: true } : { ok: false, error: "等待登录超时" });
}

async function cmdAsk() {
  const mode = argVal("--mode", "chat");
  const prompt = argVal("--prompt", "");
  if (!prompt.trim()) {
    out({ ok: false, error: "prompt 为空" });
    return;
  }
  const ctx = await launch();
  const page = ctx.pages()[0] ?? (await ctx.newPage());
  try {
    await page.goto("https://chat.deepseek.com/", { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(2000);
    if (page.url().includes("/sign_in")) {
      out({ ok: false, code: "NEED_LOGIN", error: "DeepSeek 网页未登录，请先点击「打开网页登录」" });
      return;
    }
    const editor = page.locator("textarea:visible, [contenteditable='true']:visible").first();
    await editor.waitFor({ state: "visible", timeout: 15000 });

    if (mode === "think") {
      const thinkBtn = page.locator("text=/深度思考|DeepThink|Think/i").first();
      if (await thinkBtn.isVisible().catch(() => false)) {
        await thinkBtn.click({ timeout: 5000 }).catch(() => {});
      }
    }

    await editor.click();
    await page.keyboard.insertText(prompt);
    await page.waitForTimeout(200);

    const md = page.locator(".ds-markdown, [class*='markdown']");
    const beforeCount = await md.count();
    await page.keyboard.press("Enter");
    await page.waitForTimeout(1500);

    let lastText = "";
    let stable = 0;
    const deadline = Date.now() + 150000;
    while (Date.now() < deadline) {
      await page.waitForTimeout(1200);
      const stopVisible = await page
        .locator('[aria-label*="停止"], [class*="stop"], div:has-text("停止生成")')
        .last()
        .isVisible()
        .catch(() => false);
      const n = await md.count();
      const cur = n > 0 ? (await md.nth(n - 1).innerText()).trim() : "";
      if (n > beforeCount && cur && cur === lastText && !stopVisible) {
        stable += 1;
        if (stable >= 2) break;
      } else {
        stable = 0;
        if (n > beforeCount) lastText = cur;
      }
    }
    if (!lastText) {
      const tail = (await page.locator("body").innerText()).slice(-800);
      out({ ok: false, error: "未读取到 DeepSeek 回复", tail });
      return;
    }
    out({ ok: true, model: mode === "think" ? "网页·深度思考" : "网页·快速", text: lastText });
  } finally {
    await ctx.close();
  }
}

const cmd = process.argv[2];
try {
  if (cmd === "login") await cmdLogin();
  else if (cmd === "ask") await cmdAsk();
  else out({ ok: false, error: "unknown command" });
} catch (e) {
  out({ ok: false, error: String(e?.message ?? e) });
}
