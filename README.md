# Laura

Laura 是一个运行在本地桌面端的空间化多智能体（Multi-Agent）AI 调度与订阅额度管理平台。它把分散的模型订阅、公用 API 与免 Key 渠道统一抽象为「账号 → 渠道 → 额度池 → 模型」四层台账，并通过本地 OpenAI 兼容网关与 3D 空间工作流，实现按任务拆解、派单、独立审查与向上合并的闭环调度。

## 核心特性

- **四层资产台账**：账号（Identity）→ 渠道（Channel）→ 额度池（Pool）→ 模型（Model），支持对话、搜索、图像、嵌入、音频等能力标签；密钥使用 Windows DPAPI 本地加密存储。
- **实时额度同步**：自动同步官方窗口比例（5 小时 / 7 天 / 月度总池）与按量余额；网页订阅额度可通过浏览器桥同步。
- **智能路由与防静默降级**：支持手动、均衡、最智能、最快、最稳定、最省钱、自定义七种策略，以及 `auto:smart` / `auto:fast` / `auto:cheap` 等别名；同档额度耗尽时默认拦截并提示，不静默跨档降级。
- **活工作流引擎**：根任务自动向下拆解为自包含子任务（独立上下文与验收标准），分派不同算力渠道执行，由独立模型审查，合格则向上合并，不合格自动换人重试。
- **3D 空间工作台**：基于 Three.js（WebGL + CSS3D）的沉浸式空间界面，支持地面角色行走、跳跃、环视与悬浮式 3D 指挥台；同一目标在同一空间内持续生长，不同目标相互隔离。
- **本地项目沙箱**：绑定项目工作目录后，可在目录内读写代码、执行命令与运行测试；高危命令需用户在指挥台审批后执行。
- **OpenAI 兼容网关**：内置本地网关（默认 `127.0.0.1:18787`），可供 Kimi Code、Claude Code、Cline、OpenCode 等客户端接入。

## 技术栈

- **桌面框架**：Tauri 2（Rust + WebView2）
- **后端**：Rust（Axum 本地网关、Tokio 异步调度、Rusqlite 持久化、Reqwest 流式转发）
- **前端**：TypeScript + Vite + Three.js（WebGLRenderer + CSS3DRenderer）
- **网页桥**：Node.js + playwright-core（调用本机 Edge 浏览器同步网页订阅额度）

## 本地开发

### 环境要求

- Node.js 18+
- Rust 工具链（stable）
- Windows 10/11（WebView2 运行时）

### 启动与构建

```bash
npm install
npm run tauri dev      # 开发模式
npm run build          # 前端构建
npx tauri build        # 生产构建（生成安装包与 laura.exe）
```

### 运行测试

```bash
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

## 数据与隐私说明

- 所有账号、额度池与任务数据均保存在本机 `%APPDATA%\laura\data.db`（若存在旧版 `%APPDATA%\ai-router` 目录则自动兼容沿用）。
- API Key 仅存储于本机数据库，经 Windows DPAPI 加密，不会上传至任何第三方服务器。
- `bridge/profile`、`bridge/ds-profile` 为网页桥本地浏览器会话目录，包含登录 Cookie，已被 `.gitignore` 排除，请勿提交或分享。
