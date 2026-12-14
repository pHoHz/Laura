use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

use crate::AppState;

pub fn tool_definitions() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "读取项目目录内指定文件的文本内容（相对项目根目录的路径）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "相对路径，如 src/main.rs"}
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "在项目目录内创建或覆盖写入文件（自动创建父目录）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "相对路径，如 src/main.rs"},
                        "content": {"type": "string", "description": "完整文件内容"}
                    },
                    "required": ["path", "content"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_files",
                "description": "列出项目目录内的文件和子目录（可指定相对子目录）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "相对子目录，默认 . 表示根目录"}
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "在项目根目录内执行 shell 命令（查看/测试类直接执行；安装依赖、删除、git 变更等需用户批准）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": {"type": "string", "description": "要执行的命令，如 cargo test 或 npm test"}
                    },
                    "required": ["command"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "finish",
                "description": "完成当前工作单并提交交付报告",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "report": {"type": "string", "description": "交付摘要：完成了什么、改动文件列表、验证结果"}
                    },
                    "required": ["report"]
                }
            }
        }
    ])
}

pub fn safe_resolve(root: &str, rel: &str) -> Result<PathBuf, String> {
    if root.trim().is_empty() {
        return Err("当前项目未绑定工作目录，无法操作文件".into());
    }
    let root_path = Path::new(root);
    let canon_root = root_path
        .canonicalize()
        .map_err(|e| format!("项目目录不可访问 {root}: {e}"))?;
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        let canon = rel_path.canonicalize().map_err(|e| e.to_string())?;
        if !canon.starts_with(&canon_root) {
            return Err(format!("禁止访问项目目录外的路径：{rel}"));
        }
        return Ok(canon);
    }
    let mut clean = PathBuf::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(s) => clean.push(s),
            Component::CurDir => {}
            Component::ParentDir => return Err(format!("禁止越界路径（..）：{rel}")),
            _ => return Err(format!("非法路径：{rel}")),
        }
    }
    let joined = canon_root.join(&clean);
    if joined.exists() {
        let canon = joined.canonicalize().map_err(|e| e.to_string())?;
        if !canon.starts_with(&canon_root) {
            return Err(format!("禁止通过符号链接访问项目外路径：{rel}"));
        }
        Ok(canon)
    } else {
        if let Some(parent) = joined.parent() {
            if parent.exists() {
                let cp = parent.canonicalize().map_err(|e| e.to_string())?;
                if !cp.starts_with(&canon_root) {
                    return Err(format!("禁止写入项目外路径：{rel}"));
                }
            }
        }
        Ok(joined)
    }
}

fn is_risky_command(cmd: &str) -> Option<&'static str> {
    let l = cmd.to_lowercase();
    let rules: &[(&str, &str)] = &[
        ("rm ", "删除文件"),
        ("del ", "删除文件"),
        ("rmdir", "删除目录"),
        ("rd /", "删除目录"),
        ("remove-item", "删除文件"),
        ("git push", "推送远程仓库"),
        ("git commit", "提交代码变更"),
        ("git reset", "重置版本库"),
        ("git checkout --", "覆盖工作区"),
        ("npm install", "安装/修改依赖"),
        ("npm i ", "安装/修改依赖"),
        ("pnpm add", "安装/修改依赖"),
        ("yarn add", "安装/修改依赖"),
        ("pip install", "安装 Python 依赖"),
        ("cargo add", "添加 Rust 依赖"),
        ("cargo publish", "发布 crate"),
        ("format ", "格式化磁盘"),
        ("shutdown", "关机/重启"),
        ("taskkill", "终止进程"),
    ];
    for (pat, reason) in rules {
        if l.contains(pat) {
            return Some(reason);
        }
    }
    None
}

pub async fn request_approval(state: &AppState, task_id: &str, command: &str, reason: &str) -> bool {
    let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
    let approval_id = uuid::Uuid::new_v4().to_string();
    state
        .pending_approvals
        .lock()
        .insert(approval_id.clone(), (task_id.to_string(), tx));
    if let Some(app) = &state.app {
        use tauri::Emitter;
        let _ = app.emit(
            "task://approval",
            json!({
                "approval_id": approval_id,
                "task_id": task_id,
                "command": command,
                "reason": reason,
            }),
        );
    }
    match tokio::time::timeout(std::time::Duration::from_secs(180), rx).await {
        Ok(Ok(v)) => v,
        _ => false,
    }
}

pub async fn execute_tool(
    state: &AppState,
    task_id: &str,
    root: &str,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    match name {
        "read_file" => {
            let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let p = safe_resolve(root, rel)?;
            let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
            if meta.len() > 200_000 {
                return Err(format!("文件过大（{} 字节），请分段读取或换小文件", meta.len()));
            }
            std::fs::read_to_string(&p).map_err(|e| format!("读取失败：{e}"))
        }
        "write_file" => {
            let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let p = safe_resolve(root, rel)?;
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&p, content).map_err(|e| format!("写入失败：{e}"))?;
            Ok(format!("已写入 {}（{} 字节）", p.display(), content.len()))
        }
        "list_files" => {
            let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            let p = safe_resolve(root, rel)?;
            let mut entries = Vec::new();
            for entry in std::fs::read_dir(&p).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name().to_string_lossy().to_string();
                if matches!(name.as_str(), "node_modules" | "target" | ".git" | "dist" | "__pycache__") {
                    continue;
                }
                let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                entries.push(if is_dir { format!("{name}/") } else { name });
            }
            entries.sort();
            entries.truncate(200);
            Ok(entries.join("\n"))
        }
        "run_command" => {
            let cmd = args.get("command").and_then(|v| v.as_str()).unwrap_or("").trim();
            if cmd.is_empty() {
                return Err("空命令".into());
            }
            if let Some(reason) = is_risky_command(cmd) {
                let approved = request_approval(state, task_id, cmd, reason).await;
                if !approved {
                    return Err(format!("用户拒绝了高危命令（{reason}）：{cmd}"));
                }
            }
            let root_path = Path::new(root);
            if !root_path.is_dir() {
                return Err(format!("项目目录不存在：{root}"));
            }
            let mut proc = tokio::process::Command::new("cmd.exe");
            proc.arg("/C").arg(cmd).current_dir(root_path).kill_on_drop(true);
            #[cfg(windows)]
            {
                proc.creation_flags(0x08000000);
            }
            let out = tokio::time::timeout(std::time::Duration::from_secs(90), proc.output())
                .await
                .map_err(|_| "命令执行超时（90s）".to_string())?
                .map_err(|e| e.to_string())?;
            let mut text = format!(
                "exit_code={}\n{}{}",
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if text.chars().count() > 6000 {
                let head: String = text.chars().take(3000).collect();
                let tail: String = text.chars().rev().take(2500).collect::<Vec<_>>().into_iter().rev().collect();
                text = format!("{head}\n...\n[输出已截断]\n...\n{tail}");
            }
            Ok(text)
        }
        "finish" => Ok(args.get("report").and_then(|v| v.as_str()).unwrap_or("已完成").to_string()),
        _ => Err(format!("未知工具：{name}")),
    }
}
