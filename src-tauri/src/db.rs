use chrono::Utc;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::PathBuf;

use crate::crypto;
use crate::models::{
    Channel, ChannelInput, ChannelView, Identity, IdentityBundle, IdentityInput, IdentityView,
    ModelEntry, ModelInput, Pool, PoolInput, PoolUsage, PoolView, Project, ProjectInput, Settings,
    TaskPlan, UsageLog, UsageSummary, WorkflowNode,
};

pub struct Db {
    conn: Mutex<Connection>,
}

pub fn data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let base = PathBuf::from(appdata);
        let laura = base.join("laura");
        let legacy = base.join("ai-router");
        if !laura.exists() && legacy.exists() {
            return legacy;
        }
        laura
    } else {
        PathBuf::from(".laura")
    }
}

fn nid() -> String {
    uuid::Uuid::new_v4().to_string()
}

const POOL_COLS: &str = "id, identity_id, channel_id, name, pool_type, cost_rank, window_5h_limit, window_week_limit, window_month_limit, exhausted_until, enabled, sort_order, remote_5h_ratio, remote_week_ratio, remote_month_ratio, quota_synced_at, remote_5h_reset, remote_week_reset, remote_balance";

impl Db {
    pub fn init() -> Result<Self, String> {
        let dir = data_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("data.db");
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        db.seed_defaults_if_empty()?;
        db.seed_keyless_channels()?;
        db.ensure_project_schema()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn init_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        let db = Self { conn: Mutex::new(conn) };
        db.migrate()?;
        db.ensure_project_schema()?;
        Ok(db)
    }

    fn table_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
            [name],
            |_| Ok(true),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or(false)
    }

    fn has_col(conn: &Connection, table: &str, col: &str) -> bool {
        conn.query_row(
            &format!("SELECT 1 FROM pragma_table_info('{table}') WHERE name='{col}'"),
            [],
            |_| Ok(true),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or(false)
    }

    fn migrate(&self) -> Result<(), String> {
        let needs_v3 = {
            let conn = self.conn.lock();
            Self::table_exists(&conn, "identities") && Self::has_col(&conn, "identities", "protocol")
        };
        if needs_v3 {
            self.migrate_v2_to_v3()?;
        }

        {
            let conn = self.conn.lock();
            if Self::table_exists(&conn, "channels") && !Self::has_col(&conn, "channels", "capabilities") {
                conn.execute_batch("ALTER TABLE channels ADD COLUMN capabilities TEXT NOT NULL DEFAULT 'chat';")
                    .map_err(|e| e.to_string())?;
            }
        }
        let conn = self.conn.lock();
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS identities (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                vendor TEXT NOT NULL DEFAULT 'Custom',
                expires_at TEXT,
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS channels (
                id TEXT PRIMARY KEY,
                identity_id TEXT NOT NULL,
                name TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'api',
                base_url TEXT NOT NULL,
                api_key_enc TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0,
                capabilities TEXT NOT NULL DEFAULT 'chat'
            );
            CREATE INDEX IF NOT EXISTS idx_channels_identity ON channels(identity_id);
            CREATE TABLE IF NOT EXISTS pools (
                id TEXT PRIMARY KEY,
                identity_id TEXT NOT NULL,
                channel_id TEXT,
                name TEXT NOT NULL,
                pool_type TEXT NOT NULL DEFAULT 'window',
                cost_rank INTEGER NOT NULL DEFAULT 2,
                window_5h_limit INTEGER NOT NULL DEFAULT 0,
                window_week_limit INTEGER NOT NULL DEFAULT 0,
                window_month_limit INTEGER NOT NULL DEFAULT 0,
                exhausted_until INTEGER,
                enabled INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0,
                remote_5h_ratio REAL,
                remote_week_ratio REAL,
                remote_month_ratio REAL,
                quota_synced_at INTEGER,
                remote_5h_reset INTEGER,
                remote_week_reset INTEGER,
                remote_balance REAL
            );
            CREATE INDEX IF NOT EXISTS idx_pools_identity ON pools(identity_id);
            CREATE TABLE IF NOT EXISTS models (
                id TEXT PRIMARY KEY,
                channel_id TEXT NOT NULL,
                pool_id TEXT NOT NULL,
                model TEXT NOT NULL,
                display_name TEXT NOT NULL DEFAULT '',
                tier TEXT NOT NULL DEFAULT 'standard',
                strengths TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1
            );
            CREATE INDEX IF NOT EXISTS idx_models_channel ON models(channel_id);
            CREATE TABLE IF NOT EXISTS usage_logs (
                id TEXT PRIMARY KEY,
                identity_id TEXT NOT NULL,
                pool_id TEXT NOT NULL DEFAULT '',
                identity_name TEXT NOT NULL,
                pool_name TEXT NOT NULL DEFAULT '',
                model TEXT NOT NULL,
                source TEXT NOT NULL,
                prompt_tokens INTEGER NOT NULL DEFAULT 0,
                completion_tokens INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                status TEXT NOT NULL,
                detail TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX IF NOT EXISTS idx_usage_pool_time ON usage_logs(pool_id, created_at);
            CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                payload TEXT NOT NULL
            );
            "#,
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn migrate_v2_to_v3(&self) -> Result<(), String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT id, name, vendor, kind, protocol, base_url, api_key_enc, expires_at, enabled, created_at FROM identities")
            .map_err(|e| e.to_string())?;
        let old_ids: Vec<(String, String, String, String, String, String, String, Option<String>, i32, String)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?,
                    r.get(7)?, r.get(8)?, r.get(9)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let mut p_stmt = conn
            .prepare("SELECT id, identity_id, name, pool_type, cost_rank, window_5h_limit, window_week_limit, window_month_limit, exhausted_until, enabled, sort_order, remote_5h_ratio, remote_week_ratio, remote_month_ratio, quota_synced_at, remote_5h_reset, remote_week_reset, remote_balance FROM pools")
            .map_err(|e| e.to_string())?;
        let old_pools: Vec<(String, String, String, String, i32, i64, i64, i64, Option<i64>, i32, i32, Option<f64>, Option<f64>, Option<f64>, Option<i64>, Option<i64>, Option<i64>, Option<f64>)> = p_stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?,
                    r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?, r.get(13)?,
                    r.get(14)?, r.get(15)?, r.get(16)?, r.get(17)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let mut m_stmt = conn
            .prepare("SELECT id, identity_id, pool_id, model, display_name, tier, strengths, enabled FROM models")
            .map_err(|e| e.to_string())?;
        let old_models: Vec<(String, String, String, String, String, String, String, i32)> = m_stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?,
                    r.get(7)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute_batch(
            r#"
            CREATE TABLE identities_v3 (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, vendor TEXT NOT NULL DEFAULT 'Custom',
                expires_at TEXT, enabled INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL
            );
            CREATE TABLE channels (
                id TEXT PRIMARY KEY, identity_id TEXT NOT NULL, name TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'api', base_url TEXT NOT NULL,
                api_key_enc TEXT NOT NULL DEFAULT '', enabled INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )
        .map_err(|e| e.to_string())?;

        let mut vendor_acct: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        for (oid, name, vendor, _kind, protocol, base_url, key_enc, exp, enabled, created) in &old_ids {
            let acct_id = vendor_acct
                .entry(vendor.clone())
                .or_insert_with(|| {
                    let aid = format!("acct-{}", vendor.to_lowercase().replace(' ', "-"));
                    let aname = if vendor.eq_ignore_ascii_case("kimi") {
                        "Kimi 会员账号".to_string()
                    } else if vendor.eq_ignore_ascii_case("deepseek") {
                        "DeepSeek 账号".to_string()
                    } else {
                        format!("{vendor} 账号")
                    };
                    tx.execute(
                        "INSERT INTO identities_v3 (id, name, vendor, expires_at, enabled, created_at) VALUES (?1,?2,?3,?4,?5,?6)",
                        params![aid, aname, vendor, exp, enabled, created],
                    )
                    .ok();
                    aid.clone()
                })
                .clone();
            let ch_kind = if protocol == "web-bridge" { "web-bridge" } else { "api" };
            let ch_name = if protocol == "web-bridge" {
                format!("{vendor} 网页桥")
            } else if name.contains("API") {
                name.clone()
            } else {
                format!("{name} (API)")
            };
            let ch_id = format!("ch-{oid}");
            tx.execute(
                "INSERT INTO channels (id, identity_id, name, kind, base_url, api_key_enc, enabled, sort_order) VALUES (?1,?2,?3,?4,?5,?6,?7,0)",
                params![ch_id, acct_id, ch_name, ch_kind, base_url, key_enc, enabled],
            )
            .map_err(|e| e.to_string())?;
        }

        tx.execute_batch(
            r#"
            CREATE TABLE pools_v3 (
                id TEXT PRIMARY KEY, identity_id TEXT NOT NULL, channel_id TEXT, name TEXT NOT NULL,
                pool_type TEXT NOT NULL DEFAULT 'window', cost_rank INTEGER NOT NULL DEFAULT 2,
                window_5h_limit INTEGER NOT NULL DEFAULT 0, window_week_limit INTEGER NOT NULL DEFAULT 0,
                window_month_limit INTEGER NOT NULL DEFAULT 0, exhausted_until INTEGER,
                enabled INTEGER NOT NULL DEFAULT 1, sort_order INTEGER NOT NULL DEFAULT 0,
                remote_5h_ratio REAL, remote_week_ratio REAL, remote_month_ratio REAL,
                quota_synced_at INTEGER, remote_5h_reset INTEGER, remote_week_reset INTEGER, remote_balance REAL
            );
            CREATE TABLE models_v3 (
                id TEXT PRIMARY KEY, channel_id TEXT NOT NULL, pool_id TEXT NOT NULL,
                model TEXT NOT NULL, display_name TEXT NOT NULL DEFAULT '',
                tier TEXT NOT NULL DEFAULT 'standard', strengths TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1
            );
            "#,
        )
        .map_err(|e| e.to_string())?;

        for p in &old_pools {
            let ch_id = format!("ch-{}", p.1);
            let acct_id: String = tx
                .query_row("SELECT identity_id FROM channels WHERE id=?1", [&ch_id], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            tx.execute(
                &format!("INSERT INTO pools_v3 ({POOL_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)"),
                params![
                    p.0, acct_id, ch_id, p.2, p.3, p.4, p.5, p.6, p.7, p.8, p.9, p.10,
                    p.11, p.12, p.13, p.14, p.15, p.16, p.17
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        for m in &old_models {
            let ch_id = format!("ch-{}", m.1);
            tx.execute(
                "INSERT INTO models_v3 (id, channel_id, pool_id, model, display_name, tier, strengths, enabled) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![m.0, ch_id, m.2, m.3, m.4, m.5, m.6, m.7],
            )
            .map_err(|e| e.to_string())?;
        }

        tx.execute_batch(
            "DROP TABLE identities; DROP TABLE pools; DROP TABLE models; ALTER TABLE identities_v3 RENAME TO identities; ALTER TABLE pools_v3 RENAME TO pools; ALTER TABLE models_v3 RENAME TO models;",
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn seed_defaults_if_empty(&self) -> Result<(), String> {
        let count: i64 = {
            let conn = self.conn.lock();
            conn.query_row("SELECT COUNT(*) FROM identities", [], |r| r.get(0))
                .map_err(|e| e.to_string())?
        };
        if count > 0 {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.conn.lock();
            conn.execute(
                "INSERT INTO identities (id,name,vendor,enabled,created_at) VALUES ('seed-kimi-account','Kimi 会员账号','Kimi',1,?1)",
                [&now],
            )
            .map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT INTO identities (id,name,vendor,enabled,created_at) VALUES ('seed-deepseek-account','DeepSeek 账号','DeepSeek',1,?1)",
                [&now],
            )
            .map_err(|e| e.to_string())?;
            conn.execute_batch(
                r#"
                INSERT INTO channels (id,identity_id,name,kind,base_url,enabled,sort_order) VALUES
                  ('ch-kimi-api','seed-kimi-account','Kimi Code API','api','https://api.kimi.com/coding/v1',1,0),
                  ('ch-kimi-web','seed-kimi-account','Kimi 网页桥','web-bridge','https://www.kimi.com',1,1),
                  ('ch-ds-api','seed-deepseek-account','DeepSeek 开放平台 API','api','https://api.deepseek.com/v1',1,0),
                  ('ch-ds-web','seed-deepseek-account','DeepSeek 网页桥','web-bridge','https://chat.deepseek.com',1,1);
                INSERT INTO pools (id,identity_id,channel_id,name,pool_type,cost_rank,sort_order,enabled) VALUES
                  ('seed-kimi-sub','seed-kimi-account','ch-kimi-api','会员共享池（5h 滚动 + 周限额 + 月度总额）','window',1,0,1),
                  ('seed-kimi-extra','seed-kimi-account','ch-kimi-api','加油包兜底池（按量扣余额）','metered',3,1,0),
                  ('seed-kimi-web-pool','seed-kimi-account','ch-kimi-web','网页会员共享池（扣月度总池，不占 Code 窗口）','metered',1,0,1),
                  ('seed-ds-api-pool','seed-deepseek-account','ch-ds-api','按量计费池','metered',1,0,1),
                  ('seed-ds-web-pool','seed-deepseek-account','ch-ds-web','网页免费对话池（免费，不占 API 余额）','free',0,0,1);
                "#,
            )
            .map_err(|e| e.to_string())?;
        }
        for (ch, pool, list) in [
            ("ch-kimi-api", "seed-kimi-sub", vec![
                ("kimi-for-coding", "K2.8 Preview", "standard", "long-context,code,agent,zh"),
                ("kimi-for-coding-highspeed", "K2.7 Code Highspeed (Pro档起)", "pro", "fast,code,agent,zh"),
                ("k3.1-pro", "K3.1 Pro", "pro", "architecture,refactor,complex-code,reasoning,long-context"),
                ("k3.1-pro-highspeed", "K3.1 Pro Highspeed (2x消耗)", "pro", "fast,architecture,complex-code,agent"),
            ]),
            ("ch-kimi-web", "seed-kimi-web-pool", vec![
                ("web-fast", "Kimi 网页·快速（免费）", "economy", "general,zh,fast,free,chat"),
                ("web-k28", "Kimi 网页·K2.8 Preview", "standard", "general,zh,long-context,code,chat"),
                ("web-k31-pro", "Kimi 网页·K3.1 Pro", "pro", "architecture,refactor,complex-code,reasoning,long-context,chat"),
            ]),
            ("ch-ds-api", "seed-ds-api-pool", vec![
                ("deepseek-flash", "DeepSeek V4.1 Flash", "economy", "fast,code,cheap,general,zh"),
                ("deepseek-v4-pro", "DeepSeek V4 Pro", "pro", "reasoning,code,math,complex-code"),
            ]),
            ("ch-ds-web", "seed-ds-web-pool", vec![
                ("ds-web-chat", "DeepSeek 网页·快速", "economy", "general,zh,code,fast,free,chat"),
                ("ds-web-think", "DeepSeek 网页·深度思考", "standard", "reasoning,math,code,zh,free"),
            ]),
        ] {
            for (m, disp, tier, tags) in list {
                self.save_model(ch, ModelInput {
                    id: Some(format!("seed-{m}")), pool_id: pool.into(), model: m.into(),
                    display_name: disp.into(), tier: tier.into(), strengths: tags.into(), enabled: true,
                })?;
            }
        }
        Ok(())
    }

    fn ensure_project_schema(&self) -> Result<(), String> {
        {
            let conn = self.conn.lock();
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS workflow_nodes (
                    id TEXT PRIMARY KEY,
                    task_id TEXT NOT NULL,
                    parent_id TEXT,
                    title TEXT NOT NULL,
                    spec TEXT NOT NULL DEFAULT '',
                    depth INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL DEFAULT 'pending',
                    channel_id TEXT NOT NULL DEFAULT '',
                    model TEXT NOT NULL DEFAULT '',
                    worker_label TEXT NOT NULL DEFAULT '',
                    output TEXT NOT NULL DEFAULT '',
                    review_note TEXT NOT NULL DEFAULT '',
                    attempts INTEGER NOT NULL DEFAULT 0,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    updated_at INTEGER NOT NULL DEFAULT 0
                );
                CREATE INDEX IF NOT EXISTS idx_wf_task ON workflow_nodes(task_id);
                CREATE TABLE IF NOT EXISTS projects (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    path TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL
                );
                INSERT OR IGNORE INTO projects (id, name, path, created_at) VALUES ('proj-default', '默认项目', '', 0);
                "#,
            )
            .map_err(|e| e.to_string())?;
            if !Self::has_col(&conn, "tasks", "project_id") {
                conn.execute_batch("ALTER TABLE tasks ADD COLUMN project_id TEXT NOT NULL DEFAULT 'proj-default';")
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub fn upsert_node(&self, n: &WorkflowNode) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute(
            r#"INSERT INTO workflow_nodes (id, task_id, parent_id, title, spec, depth, status, channel_id, model, worker_label, output, review_note, attempts, sort_order, updated_at)
               VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
               ON CONFLICT(id) DO UPDATE SET title=excluded.title, spec=excluded.spec, status=excluded.status,
                 channel_id=excluded.channel_id, model=excluded.model, worker_label=excluded.worker_label,
                 output=excluded.output, review_note=excluded.review_note, attempts=excluded.attempts, updated_at=excluded.updated_at"#,
            params![
                n.id, n.task_id, n.parent_id, n.title, n.spec, n.depth, n.status, n.channel_id, n.model,
                n.worker_label, n.output, n.review_note, n.attempts, n.sort_order, n.updated_at
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_nodes(&self, task_id: &str) -> Result<Vec<WorkflowNode>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT id, task_id, parent_id, title, spec, depth, status, channel_id, model, worker_label, output, review_note, attempts, sort_order, updated_at FROM workflow_nodes WHERE task_id=?1 ORDER BY depth ASC, sort_order ASC, updated_at ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([task_id], |r| {
                Ok(WorkflowNode {
                    id: r.get(0)?, task_id: r.get(1)?, parent_id: r.get(2)?, title: r.get(3)?,
                    spec: r.get(4)?, depth: r.get(5)?, status: r.get(6)?, channel_id: r.get(7)?,
                    model: r.get(8)?, worker_label: r.get(9)?, output: r.get(10)?,
                    review_note: r.get(11)?, attempts: r.get(12)?, sort_order: r.get(13)?, updated_at: r.get(14)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT id, name, path, created_at FROM projects ORDER BY created_at ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok(Project { id: r.get(0)?, name: r.get(1)?, path: r.get(2)?, created_at: r.get(3)? }))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn save_project(&self, input: ProjectInput) -> Result<String, String> {
        let id = input.id.unwrap_or_else(nid);
        let now = Utc::now().timestamp();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO projects (id, name, path, created_at) VALUES (?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET name=excluded.name, path=excluded.path",
            params![id, input.name, input.path, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(id)
    }

    pub fn delete_project(&self, id: &str) -> Result<(), String> {
        if id == "proj-default" {
            return Err("默认项目不能删除".into());
        }
        let conn = self.conn.lock();
        conn.execute("UPDATE tasks SET project_id = 'proj-default' WHERE project_id = ?1", [id]).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM projects WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn seed_keyless_channels(&self) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.conn.lock();
            conn.execute(
                "INSERT OR IGNORE INTO identities (id,name,vendor,enabled,created_at) VALUES ('acct-keyless','免 Key 公共渠道','Public',1,?1)",
                [&now],
            )
            .map_err(|e| e.to_string())?;
        }
        self.save_channel("acct-keyless", ChannelInput {
            id: Some("ch-keyless-kilo".into()),
            name: "Kilo 免费网关".into(),
            kind: "api".into(),
            base_url: "https://api.kilo.ai/api/gateway/v1".into(),
            api_key: None,
            capabilities: Some("chat".into()),
            enabled: true,
            sort_order: 0,
        })?;
        self.save_channel("acct-keyless", ChannelInput {
            id: Some("ch-keyless-ovh".into()),
            name: "OVH 匿名推理".into(),
            kind: "api".into(),
            base_url: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1".into(),
            api_key: None,
            capabilities: Some("chat".into()),
            enabled: true,
            sort_order: 1,
        })?;
        self.save_channel("acct-keyless", ChannelInput {
            id: Some("ch-keyless-aihorde".into()),
            name: "AI Horde 社区算力".into(),
            kind: "api".into(),
            base_url: "https://oai.aihorde.net/v1".into(),
            api_key: Some("0000000000".into()),
            capabilities: Some("chat".into()),
            enabled: true,
            sort_order: 2,
        })?;
        self.save_channel("acct-keyless", ChannelInput {
            id: Some("ch-keyless-parallel".into()),
            name: "Parallel 网页搜索".into(),
            kind: "api".into(),
            base_url: "https://api.parallel.ai/v1".into(),
            api_key: None,
            capabilities: Some("search".into()),
            enabled: true,
            sort_order: 3,
        })?;
        self.save_pool("acct-keyless", PoolInput {
            id: Some("pool-keyless-parallel".into()),
            channel_id: Some("ch-keyless-parallel".into()),
            name: "搜索专用池（仅供搜索调用，不参与对话）".into(),
            pool_type: "free".into(),
            cost_rank: 0,
            window_5h_limit: 0,
            window_week_limit: 0,
            window_month_limit: 0,
            enabled: true,
            sort_order: 0,
        })?;
        for (id, ch, name, cost, sort) in [
            ("pool-keyless-kilo", "ch-keyless-kilo", "Kilo 免费共享池", 0, 0),
            ("pool-keyless-ovh", "ch-keyless-ovh", "OVH 匿名池（限 2 次/分钟）", 0, 0),
            ("pool-keyless-aihorde", "ch-keyless-aihorde", "AI Horde 志愿者队列（慢速兜底）", 2, 0),
        ] {
            self.save_pool("acct-keyless", PoolInput {
                id: Some(id.into()), channel_id: Some(ch.into()), name: name.into(),
                pool_type: "free".into(), cost_rank: cost,
                window_5h_limit: 0, window_week_limit: 0, window_month_limit: 0,
                enabled: true, sort_order: sort,
            })?;
        }
        for (ch, pool, m, disp, tier, tags) in [
            ("ch-keyless-kilo", "pool-keyless-kilo", "kilo-auto/free", "Kilo Auto Free", "standard", "general,agent,reasoning,free"),
            ("ch-keyless-kilo", "pool-keyless-kilo", "z-ai/glm-5.3:free", "GLM 5.3 (Kilo 免费)", "pro", "code,agent,reasoning,zh,free"),
            ("ch-keyless-kilo", "pool-keyless-kilo", "nvidia/nemotron-3.5-lightning:free", "Nemotron 3.5 Lightning (免费)", "economy", "fast,general,code,free"),
            ("ch-keyless-kilo", "pool-keyless-kilo", "nvidia/nemotron-3-ultra-550b-a55b:free", "Nemotron 3 Ultra 550B (免费)", "pro", "reasoning,code,complex-code,free"),
            ("ch-keyless-ovh", "pool-keyless-ovh", "Meta-Llama-3_3-70B-Instruct", "Llama 3.3 70B (OVH 免费)", "standard", "general,code,fast,free"),
            ("ch-keyless-ovh", "pool-keyless-ovh", "DeepSeek-V4.1-Flash-1017", "DeepSeek V4.1 Flash (OVH 免费)", "economy", "fast,code,cheap,free"),
            ("ch-keyless-ovh", "pool-keyless-ovh", "Mistral-Small-3.2-24B-Instruct-2506", "Mistral Small 3.2 24B (OVH)", "standard", "general,code,free"),
            ("ch-keyless-ovh", "pool-keyless-ovh", "gpt-oss-120b", "GPT-OSS 120B (OVH 免费)", "pro", "reasoning,code,complex-code,free"),
            ("ch-keyless-aihorde", "pool-keyless-aihorde", "koboldcpp/Qwen3-1.7B", "Qwen3 1.7B (Horde 社区)", "economy", "general,free"),
            ("ch-keyless-aihorde", "pool-keyless-aihorde", "koboldcpp/Qwen3-8B", "Qwen3 8B (Horde 社区)", "economy", "general,code,free"),
            ("ch-keyless-aihorde", "pool-keyless-aihorde", "koboldcpp/Qwen3-14B", "Qwen3 14B (Horde 社区)", "standard", "general,code,free"),
        ] {
            self.save_model(ch, ModelInput {
                id: Some(format!("seed-kless-{m}")), pool_id: pool.into(), model: m.into(),
                display_name: disp.into(), tier: tier.into(), strengths: tags.into(), enabled: true,
            })?;
        }
        Ok(())
    }

    fn row_to_identity(row: &rusqlite::Row<'_>) -> rusqlite::Result<Identity> {
        Ok(Identity {
            id: row.get(0)?,
            name: row.get(1)?,
            vendor: row.get(2)?,
            expires_at: row.get(3)?,
            enabled: row.get::<_, i32>(4)? != 0,
            created_at: row.get(5)?,
        })
    }

    fn row_to_channel(row: &rusqlite::Row<'_>) -> rusqlite::Result<Channel> {
        Ok(Channel {
            id: row.get(0)?,
            identity_id: row.get(1)?,
            name: row.get(2)?,
            kind: row.get(3)?,
            base_url: row.get(4)?,
            api_key_enc: row.get(5)?,
            enabled: row.get::<_, i32>(6)? != 0,
            sort_order: row.get(7)?,
            capabilities: row.get(8)?,
        })
    }

    fn row_to_pool(row: &rusqlite::Row<'_>) -> rusqlite::Result<Pool> {
        Ok(Pool {
            id: row.get(0)?,
            identity_id: row.get(1)?,
            channel_id: row.get(2)?,
            name: row.get(3)?,
            pool_type: row.get(4)?,
            cost_rank: row.get(5)?,
            window_5h_limit: row.get(6)?,
            window_week_limit: row.get(7)?,
            window_month_limit: row.get(8)?,
            exhausted_until: row.get(9)?,
            enabled: row.get::<_, i32>(10)? != 0,
            sort_order: row.get(11)?,
            remote_5h_ratio: row.get(12)?,
            remote_week_ratio: row.get(13)?,
            remote_month_ratio: row.get(14)?,
            quota_synced_at: row.get(15)?,
            remote_5h_reset: row.get(16)?,
            remote_week_reset: row.get(17)?,
            remote_balance: row.get(18)?,
        })
    }

    fn row_to_model(row: &rusqlite::Row<'_>) -> rusqlite::Result<ModelEntry> {
        Ok(ModelEntry {
            id: row.get(0)?,
            channel_id: row.get(1)?,
            pool_id: row.get(2)?,
            model: row.get(3)?,
            display_name: row.get(4)?,
            tier: row.get(5)?,
            strengths: row.get(6)?,
            enabled: row.get::<_, i32>(7)? != 0,
        })
    }

    pub fn list_bundles_raw(&self) -> Result<Vec<IdentityBundle>, String> {
        let conn = self.conn.lock();
        let mut i_stmt = conn
            .prepare("SELECT id, name, vendor, expires_at, enabled, created_at FROM identities ORDER BY created_at ASC")
            .map_err(|e| e.to_string())?;
        let identities = i_stmt
            .query_map([], Self::row_to_identity)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut c_stmt = conn
            .prepare("SELECT id, identity_id, name, kind, base_url, api_key_enc, enabled, sort_order, capabilities FROM channels ORDER BY sort_order ASC, rowid ASC")
            .map_err(|e| e.to_string())?;
        let channels = c_stmt
            .query_map([], Self::row_to_channel)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let p_sql = format!("SELECT {POOL_COLS} FROM pools ORDER BY sort_order ASC, rowid ASC");
        let mut p_stmt = conn.prepare(&p_sql).map_err(|e| e.to_string())?;
        let pools = p_stmt
            .query_map([], Self::row_to_pool)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut m_stmt = conn
            .prepare("SELECT id, channel_id, pool_id, model, display_name, tier, strengths, enabled FROM models ORDER BY rowid ASC")
            .map_err(|e| e.to_string())?;
        let models = m_stmt
            .query_map([], Self::row_to_model)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(identities
            .into_iter()
            .map(|identity| IdentityBundle {
                channels: channels.iter().filter(|c| c.identity_id == identity.id).cloned().collect(),
                pools: pools.iter().filter(|p| p.identity_id == identity.id).cloned().collect(),
                models: models
                    .iter()
                    .filter(|m| channels.iter().any(|c| c.identity_id == identity.id && c.id == m.channel_id))
                    .cloned()
                    .collect(),
                identity,
            })
            .collect())
    }

    pub fn get_bundle(&self, id: &str) -> Result<IdentityBundle, String> {
        self.list_bundles_raw()?
            .into_iter()
            .find(|b| b.identity.id == id)
            .ok_or_else(|| format!("身份 {id} 不存在"))
    }

    pub fn get_channel(&self, channel_id: &str) -> Result<(Identity, Channel, Vec<Pool>, Vec<ModelEntry>), String> {
        for b in self.list_bundles_raw()? {
            if let Some(ch) = b.channels.iter().find(|c| c.id == channel_id) {
                return Ok((b.identity.clone(), ch.clone(), b.pools.clone(), b.models.clone()));
            }
        }
        Err(format!("渠道 {channel_id} 不存在"))
    }

    pub fn list_identities_view(&self) -> Result<Vec<IdentityView>, String> {
        let now = Utc::now().timestamp();
        let since_5h = now - 5 * 3600;
        let since_week = now - 7 * 86400;
        Ok(self
            .list_bundles_raw()?
            .into_iter()
            .map(|b| {
                let channels = b
                    .channels
                    .into_iter()
                    .map(|ch| {
                        let plain = crypto::decrypt(&ch.api_key_enc).unwrap_or_default();
                        let pools = b
                            .pools
                            .iter()
                            .filter(|p| p.channel_id.as_deref() == Some(ch.id.as_str()) || p.channel_id.is_none())
                            .map(|p| {
                                let t5 = self.window_tokens(&p.id, since_5h).unwrap_or(0);
                                let tw = self.window_tokens(&p.id, since_week).unwrap_or(0);
                                let pct = if p.window_5h_limit > 0 {
                                    ((t5 as f64 / p.window_5h_limit as f64) * 1000.0).round() / 10.0
                                } else {
                                    0.0
                                };
                                let models = b
                                    .models
                                    .iter()
                                    .filter(|m| m.channel_id == ch.id && m.pool_id == p.id)
                                    .cloned()
                                    .collect();
                                PoolView {
                                    id: p.id.clone(),
                                    name: p.name.clone(),
                                    pool_type: p.pool_type.clone(),
                                    cost_rank: p.cost_rank,
                                    window_5h_limit: p.window_5h_limit,
                                    window_week_limit: p.window_week_limit,
                                    window_month_limit: p.window_month_limit,
                                    exhausted_until: p.exhausted_until,
                                    enabled: p.enabled,
                                    sort_order: p.sort_order,
                                    remote_5h_ratio: p.remote_5h_ratio,
                                    remote_week_ratio: p.remote_week_ratio,
                                    remote_month_ratio: p.remote_month_ratio,
                                    quota_synced_at: p.quota_synced_at,
                                    remote_balance: p.remote_balance,
                                    tokens_5h: t5,
                                    tokens_week: tw,
                                    window_5h_pct: pct,
                                    models,
                                }
                            })
                            .collect();
                        ChannelView {
                            id: ch.id,
                            name: ch.name,
                            kind: ch.kind,
                            base_url: ch.base_url,
                            has_key: !plain.is_empty(),
                            key_preview: crypto::mask_key(&plain),
                            capabilities: ch.capabilities,
                            enabled: ch.enabled,
                            sort_order: ch.sort_order,
                            pools,
                        }
                    })
                    .collect();
                IdentityView {
                    id: b.identity.id,
                    name: b.identity.name,
                    vendor: b.identity.vendor,
                    expires_at: b.identity.expires_at,
                    enabled: b.identity.enabled,
                    created_at: b.identity.created_at,
                    channels,
                }
            })
            .collect())
    }

    pub fn upsert_identity(&self, input: IdentityInput) -> Result<String, String> {
        let now = Utc::now().to_rfc3339();
        let id = input.id.unwrap_or_else(nid);
        let conn = self.conn.lock();
        let exists: bool = conn
            .query_row("SELECT 1 FROM identities WHERE id = ?1", [&id], |_| Ok(true))
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(false);
        if exists {
            conn.execute(
                "UPDATE identities SET name=?2, vendor=?3, expires_at=?4, enabled=?5 WHERE id=?1",
                params![id, input.name, input.vendor, input.expires_at, input.enabled as i32],
            )
            .map_err(|e| e.to_string())?;
        } else {
            conn.execute(
                "INSERT INTO identities (id, name, vendor, expires_at, enabled, created_at) VALUES (?1,?2,?3,?4,?5,?6)",
                params![id, input.name, input.vendor, input.expires_at, input.enabled as i32, now],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(id)
    }

    pub fn delete_identity(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM models WHERE channel_id IN (SELECT id FROM channels WHERE identity_id=?1)", [id]).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM pools WHERE identity_id = ?1", [id]).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM channels WHERE identity_id = ?1", [id]).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM identities WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn save_channel(&self, identity_id: &str, input: ChannelInput) -> Result<String, String> {
        let id = input.id.clone().unwrap_or_else(nid);
        let existing_key = if input.id.is_some() {
            let conn = self.conn.lock();
            conn.query_row("SELECT api_key_enc FROM channels WHERE id=?1", [&id], |r| r.get::<_, String>(0))
                .optional()
                .ok()
                .flatten()
        } else {
            None
        };
        let key_enc = match input.api_key {
            Some(k) if !k.trim().is_empty() => crypto::encrypt(k.trim())?,
            _ => existing_key.unwrap_or_default(),
        };
        let conn = self.conn.lock();
        let exists: bool = conn
            .query_row("SELECT 1 FROM channels WHERE id = ?1", [&id], |_| Ok(true))
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(false);
        let caps = input.capabilities.unwrap_or_else(|| "chat".into());
        if exists {
            conn.execute(
                "UPDATE channels SET name=?2, kind=?3, base_url=?4, api_key_enc=?5, enabled=?6, sort_order=?7, capabilities=?8 WHERE id=?1",
                params![id, input.name, input.kind, input.base_url, key_enc, input.enabled as i32, input.sort_order, caps],
            )
            .map_err(|e| e.to_string())?;
        } else {
            conn.execute(
                "INSERT INTO channels (id, identity_id, name, kind, base_url, api_key_enc, enabled, sort_order, capabilities) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![id, identity_id, input.name, input.kind, input.base_url, key_enc, input.enabled as i32, input.sort_order, caps],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(id)
    }

    pub fn delete_channel(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM models WHERE channel_id = ?1", [id]).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM pools WHERE channel_id = ?1", [id]).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM channels WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn save_pool(&self, identity_id: &str, input: PoolInput) -> Result<String, String> {
        let id = input.id.unwrap_or_else(nid);
        let channel_id = input.channel_id.or_else(|| {
            let conn = self.conn.lock();
            conn.query_row("SELECT id FROM channels WHERE identity_id=?1 ORDER BY sort_order LIMIT 1", [identity_id], |r| r.get(0))
                .optional()
                .ok()
                .flatten()
        });
        let channel_id = channel_id.ok_or("该身份下还没有渠道，请先添加渠道")?;
        let conn = self.conn.lock();
        let exists: bool = conn
            .query_row("SELECT 1 FROM pools WHERE id = ?1", [&id], |_| Ok(true))
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(false);
        if exists {
            conn.execute(
                "UPDATE pools SET channel_id=?2, name=?3, pool_type=?4, cost_rank=?5, window_5h_limit=?6, window_week_limit=?7, window_month_limit=?8, enabled=?9, sort_order=?10 WHERE id=?1",
                params![id, channel_id, input.name, input.pool_type, input.cost_rank, input.window_5h_limit, input.window_week_limit, input.window_month_limit, input.enabled as i32, input.sort_order],
            )
            .map_err(|e| e.to_string())?;
        } else {
            conn.execute(
                "INSERT INTO pools (id, identity_id, channel_id, name, pool_type, cost_rank, window_5h_limit, window_week_limit, window_month_limit, enabled, sort_order) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![id, identity_id, channel_id, input.name, input.pool_type, input.cost_rank, input.window_5h_limit, input.window_week_limit, input.window_month_limit, input.enabled as i32, input.sort_order],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(id)
    }

    pub fn delete_pool(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM models WHERE pool_id = ?1", [id]).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM pools WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn save_model(&self, channel_id: &str, input: ModelInput) -> Result<String, String> {
        let id = input.id.unwrap_or_else(nid);
        let conn = self.conn.lock();
        let exists: bool = conn
            .query_row("SELECT 1 FROM models WHERE id = ?1", [&id], |_| Ok(true))
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(false);
        if exists {
            conn.execute(
                "UPDATE models SET pool_id=?2, model=?3, display_name=?4, tier=?5, strengths=?6, enabled=?7 WHERE id=?1",
                params![id, input.pool_id, input.model, input.display_name, input.tier, input.strengths, input.enabled as i32],
            )
            .map_err(|e| e.to_string())?;
        } else {
            conn.execute(
                "INSERT INTO models (id, channel_id, pool_id, model, display_name, tier, strengths, enabled) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![id, channel_id, input.pool_id, input.model, input.display_name, input.tier, input.strengths, input.enabled as i32],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(id)
    }

    pub fn delete_model(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM models WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_remote_quota(
        &self,
        pool_id: &str,
        r5: Option<f64>,
        rw: Option<f64>,
        rm: Option<f64>,
        balance: Option<f64>,
        synced_at: i64,
        reset5: Option<i64>,
        resetw: Option<i64>,
    ) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE pools SET remote_5h_ratio=COALESCE(?2, remote_5h_ratio), remote_week_ratio=COALESCE(?3, remote_week_ratio), remote_month_ratio=COALESCE(?4, remote_month_ratio), remote_balance=COALESCE(?5, remote_balance), quota_synced_at=?6, remote_5h_reset=COALESCE(?7, remote_5h_reset), remote_week_reset=COALESCE(?8, remote_week_reset) WHERE id=?1",
            params![pool_id, r5, rw, rm, balance, synced_at, reset5, resetw],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_pool_exhausted(&self, pool_id: &str, until: Option<i64>) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("UPDATE pools SET exhausted_until = ?2 WHERE id = ?1", params![pool_id, until])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_identity_expiry(&self, id: &str, expires: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("UPDATE identities SET expires_at = ?2 WHERE id = ?1", params![id, expires])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn pool_error_counts(&self, since_ts: i64) -> Result<std::collections::HashMap<String, i64>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT pool_id, COUNT(*) FROM usage_logs WHERE created_at >= ?1 AND status IN ('error','quota_exceeded') GROUP BY pool_id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([since_ts], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().collect())
    }

    pub fn window_tokens(&self, pool_id: &str, since_ts: i64) -> Result<i64, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT COALESCE(SUM(prompt_tokens + completion_tokens), 0) FROM usage_logs WHERE pool_id = ?1 AND created_at >= ?2 AND status != 'quota_exceeded'",
            params![pool_id, since_ts],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    }

    pub fn insert_usage(&self, log: &UsageLog) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO usage_logs (id, identity_id, pool_id, identity_name, pool_name, model, source, prompt_tokens, completion_tokens, created_at, status, detail) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                log.id, log.identity_id, log.pool_id, log.identity_name, log.pool_name, log.model,
                log.source, log.prompt_tokens, log.completion_tokens, log.created_at, log.status, log.detail
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn usage_summary(&self) -> Result<UsageSummary, String> {
        let bundles = self.list_bundles_raw()?;
        let now = Utc::now().timestamp();
        let since_5h = now - 5 * 3600;
        let since_week = now - 7 * 86400;
        let since_month = now - 30 * 86400;
        let mut by_pool = Vec::new();
        for b in &bundles {
            for p in b.pools.iter().filter(|p| p.enabled) {
                let ch_name = b
                    .channels
                    .iter()
                    .find(|c| Some(&c.id) == p.channel_id.as_ref())
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| "默认渠道".into());
                let t5 = self.window_tokens(&p.id, since_5h)?;
                let tw = self.window_tokens(&p.id, since_week)?;
                let tm = self.window_tokens(&p.id, since_month)?;
                let pct = |u: i64, l: i64| if l > 0 { ((u as f64 / l as f64) * 1000.0).round() / 10.0 } else { 0.0 };
                by_pool.push(PoolUsage {
                    pool_id: p.id.clone(),
                    identity_name: b.identity.name.clone(),
                    channel_name: ch_name,
                    pool_name: p.name.clone(),
                    pool_type: p.pool_type.clone(),
                    tokens_5h: t5,
                    tokens_week: tw,
                    tokens_month: tm,
                    limit_5h: p.window_5h_limit,
                    limit_week: p.window_week_limit,
                    limit_month: p.window_month_limit,
                    exhausted_until: p.exhausted_until,
                    window_5h_pct: pct(t5, p.window_5h_limit),
                    remote_5h_ratio: p.remote_5h_ratio,
                    remote_week_ratio: p.remote_week_ratio,
                    remote_month_ratio: p.remote_month_ratio,
                    quota_synced_at: p.quota_synced_at,
                    remote_5h_reset: p.remote_5h_reset,
                    remote_week_reset: p.remote_week_reset,
                    remote_balance: p.remote_balance,
                });
            }
        }
        let (total_calls, prompt_tokens, completion_tokens) = {
            let conn = self.conn.lock();
            conn.query_row(
                "SELECT COUNT(*), COALESCE(SUM(prompt_tokens),0), COALESCE(SUM(completion_tokens),0) FROM usage_logs WHERE status != 'quota_exceeded'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?
        };
        let recent_logs = {
            let conn = self.conn.lock();
            let mut stmt = conn
                .prepare("SELECT id, identity_id, pool_id, identity_name, pool_name, model, source, prompt_tokens, completion_tokens, created_at, status, detail FROM usage_logs ORDER BY created_at DESC LIMIT 50")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(UsageLog {
                        id: r.get(0)?,
                        identity_id: r.get(1)?,
                        pool_id: r.get(2)?,
                        identity_name: r.get(3)?,
                        pool_name: r.get(4)?,
                        model: r.get(5)?,
                        source: r.get(6)?,
                        prompt_tokens: r.get(7)?,
                        completion_tokens: r.get(8)?,
                        created_at: r.get(9)?,
                        status: r.get(10)?,
                        detail: r.get(11)?,
                    })
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            rows
        };
        Ok(UsageSummary {
            total_calls,
            total_tokens: prompt_tokens + completion_tokens,
            prompt_tokens,
            completion_tokens,
            by_pool,
            recent_logs,
        })
    }

    pub fn get_settings(&self) -> Result<Settings, String> {
        let conn = self.conn.lock();
        let raw: Option<String> = conn
            .query_row("SELECT payload FROM settings WHERE id = 1", [], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        match raw {
            Some(s) => Ok(serde_json::from_str(&s).unwrap_or_default()),
            None => Ok(Settings::default()),
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), String> {
        let payload = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO settings (id, payload) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
            [payload],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn save_task(&self, task: &TaskPlan) -> Result<(), String> {
        let payload = serde_json::to_string(task).map_err(|e| e.to_string())?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO tasks (id, payload, created_at, project_id) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(id) DO UPDATE SET payload = excluded.payload, project_id = excluded.project_id",
            params![task.id, payload, task.created_at, if task.project_id.is_empty() { "proj-default" } else { &task.project_id }],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_task(&self, id: &str) -> Result<Option<TaskPlan>, String> {
        let raw: Option<(String, String)> = {
            let conn = self.conn.lock();
            conn.query_row("SELECT payload, project_id FROM tasks WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()
                .map_err(|e| e.to_string())?
        };
        match raw {
            Some((s, pid)) => {
                let mut t: TaskPlan = serde_json::from_str(&s).map_err(|e| e.to_string())?;
                t.project_id = pid;
                t.nodes = self.list_nodes(id).unwrap_or_default();
                Ok(Some(t))
            }
            None => Ok(None),
        }
    }

    pub fn list_tasks(&self) -> Result<Vec<TaskPlan>, String> {
        let rows = {
            let conn = self.conn.lock();
            let mut stmt = conn
                .prepare("SELECT payload, project_id FROM tasks ORDER BY created_at DESC LIMIT 200")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            rows
        };
        Ok(rows
            .into_iter()
            .filter_map(|(s, pid)| {
                let mut t: TaskPlan = serde_json::from_str(&s).ok()?;
                t.project_id = pid;
                t.nodes = self.list_nodes(&t.id).unwrap_or_default();
                Some(t)
            })
            .collect())
    }
}
