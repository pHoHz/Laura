use chrono::Utc;
use serde_json::{json, Value};

use crate::AppState;

fn parse_ts(v: Option<&Value>) -> Option<i64> {
    let s = v?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp())
}

pub async fn sync_all(state: &AppState) -> Result<Value, String> {
    let bundles = state.db.list_bundles_raw()?;
    let now = Utc::now().timestamp();
    let mut details = Vec::new();
    let mut synced = 0usize;

    for b in bundles {
        let idn = &b.identity;
        if !idn.enabled {
            continue;
        }
        for ch in b.channels.iter().filter(|c| c.enabled && c.kind == "api" && !c.api_key_enc.is_empty()) {
            let is_kimi_code = ch.base_url.contains("api.kimi");
            let is_deepseek_api = ch.base_url.contains("api.deepseek.com");
            if !is_kimi_code && !is_deepseek_api {
                continue;
            }
            let key = crate::crypto::decrypt(&ch.api_key_enc)?;
            let ch_pools: Vec<_> = b.pools.iter().filter(|p| p.enabled && p.channel_id.as_deref() == Some(ch.id.as_str())).collect();
            if is_deepseek_api {
                let url = crate::gateway::openai_url(&ch.base_url, "user/balance");
                if let Ok(resp) = state.http.get(&url).header("Authorization", format!("Bearer {key}")).timeout(std::time::Duration::from_secs(15)).send().await {
                    if let Ok(val) = resp.json::<Value>().await {
                        let bal = val["balance_infos"][0]["total_balance"].as_str().and_then(|s| s.parse::<f64>().ok());
                        let avail = val["is_available"].as_bool().unwrap_or(true);
                        for p in &ch_pools {
                            state.db.update_remote_quota(&p.id, None, None, None, bal, now, None, None)?;
                            synced += 1;
                        }
                        details.push(json!({"identity": format!("{} / {}", idn.name, ch.name), "ok": true, "balance_cny": bal, "available": avail}));
                    }
                }
                continue;
            }

            let url = crate::gateway::openai_url(&ch.base_url, "usages");
            let resp = match state.http.get(&url).header("Authorization", format!("Bearer {key}")).timeout(std::time::Duration::from_secs(15)).send().await {
                Ok(r) => r,
                Err(e) => {
                    details.push(json!({"identity": ch.name, "ok": false, "error": e.to_string()}));
                    continue;
                }
            };
            if !resp.status().is_success() {
                details.push(json!({"identity": ch.name, "ok": false, "error": format!("HTTP {}", resp.status())}));
                continue;
            }
            let val: Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => {
                    details.push(json!({"identity": ch.name, "ok": false, "error": e.to_string()}));
                    continue;
                }
            };
            let r5 = val["usages"]["limit_5h"]["used_ratio"].as_f64();
            let rw = val["usages"]["limit_7d"]["used_ratio"].as_f64();
            let reset5 = parse_ts(val["usages"]["limit_5h"].get("reset_time"));
            let resetw = parse_ts(val["usages"]["limit_7d"].get("reset_time"));
            let booster = val["booster_wallet"]["status"].as_str().unwrap_or("UNKNOWN").to_string();

            for p in &ch_pools {
                if p.pool_type == "window" {
                    state.db.update_remote_quota(&p.id, r5, rw, None, None, now, reset5, resetw)?;
                    synced += 1;
                }
            }
            details.push(json!({
                "identity": format!("{} / {}", idn.name, ch.name),
                "ok": true,
                "limit_5h_used_pct": r5.map(|r| (r * 1000.0).round() / 10.0),
                "limit_7d_used_pct": rw.map(|r| (r * 1000.0).round() / 10.0),
                "reset_5h": reset5,
                "reset_7d": resetw,
                "booster_status": booster,
            }));
        }
    }
    Ok(json!({"synced_pools": synced, "synced_at": now, "details": details}))
}
