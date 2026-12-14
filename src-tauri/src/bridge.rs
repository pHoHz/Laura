use serde_json::Value;
use std::process::Stdio;

use crate::AppState;

fn bridge_script(file: &str) -> Result<std::path::PathBuf, String> {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../bridge").join(file);
    p.canonicalize()
        .map_err(|e| format!("找不到浏览器桥脚本 {}: {e}", p.display()))
}

pub async fn run_bridge(state: &AppState, script_file: &str, args: &[&str]) -> Result<Value, String> {
    let _guard = state.bridge_lock.lock().await;
    let script = bridge_script(script_file)?;
    let node = if cfg!(windows) { "node.exe" } else { "node" };

    let mut cmd = tokio::process::Command::new(node);
    cmd.kill_on_drop(true);
    cmd.arg(&script)
        .args(args)
        .current_dir(script.parent().unwrap())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000);
    }

    let fut = cmd.output();
    let output = tokio::time::timeout(std::time::Duration::from_secs(200), fut)
        .await
        .map_err(|_| "浏览器桥执行超时（200s）".to_string())?
        .map_err(|e| format!("启动 node 失败：{e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stdout
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .ok_or_else(|| format!("浏览器桥无 JSON 输出：{} {}", stdout.trim(), stderr.trim()))?;
    serde_json::from_str::<Value>(line).map_err(|e| format!("解析桥输出失败：{e}；原文：{line}"))
}
