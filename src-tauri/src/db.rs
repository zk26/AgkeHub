//! SQLite 存储层（对应规范 docs/DATABASE.md）
//!
//! 数据库只保存业务数据与凭证引用，Token 一律存放在系统安全凭证库。

use crate::error::AgResult;
use crate::models::*;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;

pub struct Db {
    conn: Mutex<Connection>,
    pub path: std::path::PathBuf,
}

/// 余额气泡专用快照行
pub struct BadgeAccountRow {
    pub id: String,
    pub name: String,
    pub platform_id: String,
    pub available: Option<f64>,
    pub total: Option<f64>,
    pub unit: String,
    pub checked: Option<bool>,
    pub latest: Option<f64>,
    pub previous: Option<f64>,
}

impl Db {
    pub fn open(path: &Path) -> AgResult<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let db = Self {
            conn: Mutex::new(conn),
            path: path.to_path_buf(),
        };
        db.migrate()?;
        Ok(db)
    }

    /// 获取连接（自动处理互斥）
    pub fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn migrate(&self) -> AgResult<()> {
        let conn = self.conn();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap_or(0);
        if version < 1 {
            conn.execute_batch(SCHEMA_V1)?;
            conn.pragma_update(None, "user_version", 1)?;
        }
        if version < 2 {
            conn.execute_batch(SCHEMA_V2)?;
            conn.pragma_update(None, "user_version", 2)?;
        }
        if version < 3 {
            // 账号手动排序：按现有 created_at DESC 初始化，拖拽后持久化
            conn.execute_batch(SCHEMA_V3)?;
            conn.pragma_update(None, "user_version", 3)?;
        }
        if version < 4 {
            // 小组件可见性：默认全部展示，积分中心卡片可单独隐藏
            conn.execute_batch(SCHEMA_V4)?;
            conn.pragma_update(None, "user_version", 4)?;
        }
        if version < 5 {
            // 定时任务：任务中心支持定时签到 / 定时积分刷新等
            conn.execute_batch(SCHEMA_V5)?;
            conn.pragma_update(None, "user_version", 5)?;
        }
        if version < 6 {
            // AI 工具余额条目头像
            conn.execute_batch(SCHEMA_V6)?;
            conn.pragma_update(None, "user_version", 6)?;
        }
        Ok(())
    }

    // ============ 账号 ============

    pub fn insert_account(&self, a: &Account) -> AgResult<()> {
        let conn = self.conn();
        let next_sort: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(sort_order), 0) + 1 FROM accounts",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        conn.execute(
            "INSERT INTO accounts (id, platform_id, platform_account_id, account_name, nickname,
             avatar_url, account_type, group_id, note, auth_status, enabled, created_at, updated_at, last_verified_at, sort_order, widget_visible)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            params![
                a.id,
                a.platform_id,
                a.platform_account_id,
                a.account_name,
                a.nickname,
                a.avatar_url,
                a.account_type,
                a.group_id,
                a.note,
                a.auth_status.as_str(),
                a.enabled as i64,
                a.created_at,
                a.updated_at,
                a.last_verified_at,
                next_sort,
                a.widget_visible as i64,
            ],
        )?;
        Ok(())
    }

    /// 批量写入账号排序（拖拽排序持久化）
    pub fn set_account_orders(&self, ordered_ids: &[String]) -> AgResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (idx, id) in ordered_ids.iter().enumerate() {
            tx.execute(
                "UPDATE accounts SET sort_order = ?1 WHERE id = ?2",
                params![(idx + 1) as i64, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 单独更新账号的小组件可见性（积分中心复选框）
    pub fn set_account_widget_visible(&self, id: &str, visible: bool) -> AgResult<()> {
        let conn = self.conn();
        conn.execute(
            "UPDATE accounts SET widget_visible = ?1, updated_at = ?2 WHERE id = ?3",
            params![visible as i64, chrono::Local::now().to_rfc3339(), id],
        )?;
        Ok(())
    }

    pub fn update_account(&self, a: &Account) -> AgResult<()> {
        let conn = self.conn();
        conn.execute(
            "UPDATE accounts SET platform_account_id=?1, account_name=?2, nickname=?3, avatar_url=?4,
             account_type=?5, group_id=?6, note=?7, auth_status=?8, enabled=?9, updated_at=?10,
             last_verified_at=?11, widget_visible=?12 WHERE id=?13",
            params![
                a.platform_account_id,
                a.account_name,
                a.nickname,
                a.avatar_url,
                a.account_type,
                a.group_id,
                a.note,
                a.auth_status.as_str(),
                a.enabled as i64,
                a.updated_at,
                a.last_verified_at,
                a.widget_visible as i64,
                a.id,
            ],
        )?;
        Ok(())
    }

    pub fn account_by_id(&self, id: &str) -> AgResult<Option<Account>> {
        let conn = self.conn();
        conn.query_row("SELECT * FROM accounts WHERE id = ?1", params![id], row_to_account)
            .optional()
            .map_err(Into::into)
    }

    pub fn list_accounts(&self, filter: &AccountFilter) -> AgResult<Vec<Account>> {
        let mut sql = String::from("SELECT * FROM accounts WHERE 1=1");
        let mut bind: Vec<String> = Vec::new();
        if let Some(p) = &filter.platform_id {
            sql.push_str(" AND platform_id = ?");
            bind.push(p.clone());
        }
        if let Some(g) = &filter.group_id {
            sql.push_str(" AND group_id = ?");
            bind.push(g.clone());
        }
        if let Some(s) = &filter.auth_status {
            sql.push_str(" AND auth_status = ?");
            bind.push(s.clone());
        }
        if let Some(en) = filter.enabled {
            sql.push_str(" AND enabled = ?");
            bind.push((en as i64).to_string());
        }
        if let Some(k) = &filter.keyword {
            sql.push_str(" AND (account_name LIKE ? OR nickname LIKE ? OR platform_account_id LIKE ?)");
            let like = format!("%{k}%");
            bind.push(like.clone());
            bind.push(like.clone());
            bind.push(like);
        }
        sql.push_str(" ORDER BY sort_order ASC, created_at DESC");

        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind.iter()), row_to_account)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// 余额气泡专用快照：一条 SQL 取完账号、额度、今日签到与最近两次余额，避免 UI 线程逐账号查询。
    pub fn badge_accounts(&self, today: &str) -> AgResult<Vec<BadgeAccountRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT a.id, a.account_name, a.platform_id,
                    c.available_credits, c.total_credits, COALESCE(c.unit, 'credits'),
                    (SELECT status FROM checkin_records
                      WHERE account_id = a.id AND checkin_date = ?1
                      ORDER BY created_at DESC LIMIT 1),
                    (SELECT available_credits FROM credit_history
                      WHERE account_id = a.id ORDER BY recorded_at DESC LIMIT 1),
                    (SELECT available_credits FROM credit_history
                      WHERE account_id = a.id ORDER BY recorded_at DESC LIMIT 1 OFFSET 1)
             FROM accounts a
             LEFT JOIN credits c ON c.account_id = a.id
             WHERE a.enabled = 1
             ORDER BY a.sort_order ASC, a.created_at DESC",
        )?;
        let rows = stmt.query_map(params![today], |r| {
            let status: Option<String> = r.get(6)?;
            Ok(BadgeAccountRow {
                id: r.get(0)?,
                name: r.get(1)?,
                platform_id: r.get(2)?,
                available: r.get(3)?,
                total: r.get(4)?,
                unit: r.get(5)?,
                checked: status.map(|s| s == "success"),
                latest: r.get(7)?,
                previous: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_account(&self, id: &str) -> AgResult<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
        conn.execute("DELETE FROM credits WHERE account_id = ?1", params![id])?;
        conn.execute("DELETE FROM quota_packages WHERE account_id = ?1", params![id])?;
        Ok(())
    }

    /// 删除账号历史数据（用户选择不保留时）
    pub fn delete_account_history(&self, id: &str) -> AgResult<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM credit_history WHERE account_id = ?1", params![id])?;
        conn.execute("DELETE FROM checkin_records WHERE account_id = ?1", params![id])?;
        conn.execute("DELETE FROM usage_events WHERE account_id = ?1", params![id])?;
        Ok(())
    }

    pub fn count_accounts_by_platform(&self, platform_id: &str) -> AgResult<i64> {
        let conn = self.conn();
        conn.query_row(
            "SELECT COUNT(*) FROM accounts WHERE platform_id = ?1",
            params![platform_id],
            |r| r.get(0),
        )
        .map_err(Into::into)
    }

    // ============ 分组 ============

    pub fn list_groups(&self) -> AgResult<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, name FROM groups ORDER BY created_at")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn create_group(&self, id: &str, name: &str) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO groups (id, name, created_at) VALUES (?1, ?2, ?3)",
            params![id, name, now_rfc3339()],
        )?;
        Ok(())
    }

    // ============ 积分 ============

    pub fn upsert_credit(&self, c: &CreditInfo) -> AgResult<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO credits (account_id, platform_id, account_scope, total_credits,
             available_credits, used_credits, unit, data_status, data_source, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(account_id) DO UPDATE SET
               total_credits=excluded.total_credits, available_credits=excluded.available_credits,
               used_credits=excluded.used_credits, unit=excluded.unit,
               data_status=excluded.data_status, data_source=excluded.data_source,
               updated_at=excluded.updated_at, account_scope=excluded.account_scope",
            params![
                c.account_id,
                c.platform_id,
                c.account_scope,
                c.total_credits,
                c.available_credits,
                c.used_credits,
                c.unit,
                c.data_status,
                c.data_source,
                c.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn credit_by_account(&self, account_id: &str) -> AgResult<Option<CreditInfo>> {
        let conn = self.conn();
        conn.query_row("SELECT * FROM credits WHERE account_id = ?1", params![account_id], row_to_credit)
            .optional()
            .map_err(Into::into)
    }

    pub fn append_credit_snapshot(&self, s: &CreditSnapshot) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO credit_history (id, account_id, platform_id, total_credits,
             available_credits, used_credits, unit, recorded_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                s.id,
                s.account_id,
                s.platform_id,
                s.total_credits,
                s.available_credits,
                s.used_credits,
                s.unit,
                s.recorded_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_credit_history(
        &self,
        account_id: &str,
        start: Option<&str>,
        end: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> AgResult<(Vec<CreditSnapshot>, i64)> {
        let conn = self.conn();
        let total: i64 = conn.query_row(
            "SELECT COUNT(*) FROM credit_history WHERE account_id=?1
             AND (?2 IS NULL OR recorded_at >= ?2) AND (?3 IS NULL OR recorded_at <= ?3)",
            params![account_id, start, end],
            |r| r.get(0),
        )?;
        let mut stmt = conn.prepare(
            "SELECT * FROM credit_history WHERE account_id=?1
             AND (?2 IS NULL OR recorded_at >= ?2) AND (?3 IS NULL OR recorded_at <= ?3)
             ORDER BY recorded_at DESC LIMIT ?4 OFFSET ?5",
        )?;
        let rows = stmt.query_map(
            params![account_id, start, end, page_size, (page - 1) * page_size],
            row_to_snapshot,
        )?;
        Ok((rows.collect::<Result<Vec<_>, _>>()?, total))
    }

    /// 按天聚合积分趋势：每个账号每天取当天最后一次刷新的可用余额与已用额度
    /// 返回 (本地日期, account_id, platform_id, available_credits, used_credits)
    pub fn list_credit_trend(
        &self,
        days: i64,
    ) -> AgResult<Vec<(String, String, String, Option<f64>, Option<f64>)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT date(recorded_at, 'localtime') AS day, account_id, platform_id, available_credits, used_credits
             FROM credit_history
             WHERE date(recorded_at, 'localtime') >= date('now', 'localtime', ?1)
               AND (available_credits IS NOT NULL OR used_credits IS NOT NULL)
             GROUP BY day, account_id
             HAVING recorded_at = MAX(recorded_at)
             ORDER BY day ASC",
        )?;
        // day_list 从 today-(days-1) 开始，窗口按本地日期对齐（避免 RFC3339 与
        // datetime 字典序比较产生的 +1 天偏移，导致窗口外一天的行混入）
        let since = format!("-{} days", days - 1);
        let rows = stmt.query_map(params![since], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<f64>>(3)?,
                r.get::<_, Option<f64>>(4)?,
            ))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ============ 配额资源包 ============

    pub fn upsert_quota_package(&self, q: &QuotaPackage) -> AgResult<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO quota_packages (id, account_id, platform_id, name, source, status,
             limit_value, used_value, remaining_value, unit, activated_at, expires_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(id) DO UPDATE SET
               name=excluded.name, source=excluded.source, status=excluded.status,
               limit_value=excluded.limit_value, used_value=excluded.used_value,
               remaining_value=excluded.remaining_value, unit=excluded.unit,
               activated_at=excluded.activated_at, expires_at=excluded.expires_at,
               updated_at=excluded.updated_at, account_id=excluded.account_id",
            params![
                q.id,
                q.account_id,
                q.platform_id,
                q.name,
                q.source,
                q.status,
                q.limit_value,
                q.used_value,
                q.remaining_value,
                q.unit,
                q.activated_at,
                q.expires_at,
                q.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_quota_packages(&self, account_id: &str) -> AgResult<Vec<QuotaPackage>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT * FROM quota_packages WHERE account_id=?1 ORDER BY expires_at")?;
        let rows = stmt.query_map(params![account_id], row_to_quota)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ============ 签到 ============

    pub fn upsert_checkin_record(&self, r: &CheckinRecord) -> AgResult<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO checkin_records (id, account_id, platform_id, checkin_date, status,
             reward, operation_type, verified, source, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(account_id, checkin_date) DO UPDATE SET
               status=excluded.status, reward=excluded.reward,
               operation_type=excluded.operation_type, verified=excluded.verified,
               source=excluded.source, created_at=excluded.created_at",
            params![
                r.id,
                r.account_id,
                r.platform_id,
                r.checkin_date,
                r.status,
                r.reward,
                r.operation_type,
                r.verified as i64,
                r.source,
                r.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn checkin_record(&self, account_id: &str, date: &str) -> AgResult<Option<CheckinRecord>> {
        let conn = self.conn();
        conn.query_row(
            "SELECT * FROM checkin_records WHERE account_id=?1 AND checkin_date=?2",
            params![account_id, date],
            row_to_checkin,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn list_checkin_history(
        &self,
        account_id: Option<&str>,
        platform_id: Option<&str>,
        start: Option<&str>,
        end: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> AgResult<(Vec<CheckinRecord>, i64)> {
        let conn = self.conn();
        let where_clause = "WHERE (?1 IS NULL OR account_id=?1)
             AND (?2 IS NULL OR platform_id=?2)
             AND (?3 IS NULL OR checkin_date >= ?3) AND (?4 IS NULL OR checkin_date <= ?4)";
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM checkin_records {where_clause}"),
            params![account_id, platform_id, start, end],
            |r| r.get(0),
        )?;
        let mut stmt = conn.prepare(&format!(
            "SELECT * FROM checkin_records {where_clause}
             ORDER BY checkin_date DESC, created_at DESC LIMIT ?5 OFFSET ?6"
        ))?;
        let rows = stmt.query_map(
            params![account_id, platform_id, start, end, page_size, (page - 1) * page_size],
            row_to_checkin,
        )?;
        Ok((rows.collect::<Result<Vec<_>, _>>()?, total))
    }

    // ============ 任务 ============

    pub fn insert_task(&self, t: &TaskRecord) -> AgResult<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO tasks (id, task_type, platform_id, account_id, status, progress_total,
             progress_done, payload, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                t.id,
                t.task_type,
                t.platform_id,
                t.account_id,
                t.status,
                t.progress_total,
                t.progress_done,
                t.payload.as_ref().map(|v| v.to_string()),
                t.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn task_by_id(&self, id: &str) -> AgResult<Option<TaskRecord>> {
        let conn = self.conn();
        conn.query_row("SELECT * FROM tasks WHERE id=?1", params![id], row_to_task)
            .optional()
            .map_err(Into::into)
    }

    pub fn list_tasks(
        &self,
        status: Option<&str>,
        task_type: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> AgResult<(Vec<TaskRecord>, i64)> {
        let conn = self.conn();
        let where_clause = "WHERE (?1 IS NULL OR status=?1) AND (?2 IS NULL OR task_type=?2)";
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM tasks {where_clause}"),
            params![status, task_type],
            |r| r.get(0),
        )?;
        let mut stmt = conn.prepare(&format!(
            "SELECT * FROM tasks {where_clause} ORDER BY created_at DESC LIMIT ?3 OFFSET ?4"
        ))?;
        let rows = stmt.query_map(params![status, task_type, page_size, (page - 1) * page_size], row_to_task)?;
        Ok((rows.collect::<Result<Vec<_>, _>>()?, total))
    }

    pub fn update_task_status(&self, id: &str, status: &str, started: bool, finished: bool) -> AgResult<()> {
        let now = now_rfc3339();
        let conn = self.conn();
        conn.execute(
            "UPDATE tasks SET status=?2,
             started_at = CASE WHEN ?3 THEN ?4 ELSE started_at END,
             finished_at = CASE WHEN ?5 THEN ?4 ELSE finished_at END
             WHERE id=?1",
            params![id, status, started, now, finished],
        )?;
        Ok(())
    }

    pub fn set_task_error(&self, id: &str, code: &str, message: &str) -> AgResult<()> {
        self.conn().execute(
            "UPDATE tasks SET error_code=?2, error_message=?3 WHERE id=?1",
            params![id, code, message],
        )?;
        Ok(())
    }

    pub fn set_task_result(&self, id: &str, result: &serde_json::Value) -> AgResult<()> {
        self.conn().execute(
            "UPDATE tasks SET result=?2 WHERE id=?1",
            params![id, result.to_string()],
        )?;
        Ok(())
    }

    pub fn set_task_progress(&self, id: &str, done: i64, total: i64) -> AgResult<()> {
        self.conn().execute(
            "UPDATE tasks SET progress_done=?2, progress_total=?3 WHERE id=?1",
            params![id, done, total],
        )?;
        Ok(())
    }

    pub fn add_task_log(&self, task_id: &str, level: &str, message: &str) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO task_logs (task_id, level, message, created_at) VALUES (?1,?2,?3,?4)",
            params![task_id, level, message, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn task_logs(&self, task_id: &str) -> AgResult<Vec<TaskLogEntry>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, task_id, level, message, created_at FROM task_logs WHERE task_id=?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![task_id], |r| {
            Ok(TaskLogEntry {
                id: r.get(0)?,
                task_id: r.get(1)?,
                level: r.get(2)?,
                message: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ============ 定时任务 ============

    pub fn upsert_scheduled_task(&self, t: &ScheduledTask) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO scheduled_tasks
             (id,name,task_type,schedule_kind,schedule_time,interval_minutes,account_ids,platform_ids,
              enabled,last_run_at,next_run_at,last_result,created_at,updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
             ON CONFLICT(id) DO UPDATE SET
               name=excluded.name, task_type=excluded.task_type, schedule_kind=excluded.schedule_kind,
               schedule_time=excluded.schedule_time, interval_minutes=excluded.interval_minutes,
               account_ids=excluded.account_ids, platform_ids=excluded.platform_ids,
               enabled=excluded.enabled, last_run_at=excluded.last_run_at, next_run_at=excluded.next_run_at,
               last_result=excluded.last_result, updated_at=excluded.updated_at",
            params![
                t.id,
                t.name,
                t.task_type,
                t.schedule_kind,
                t.schedule_time,
                t.interval_minutes,
                t.account_ids,
                t.platform_ids,
                t.enabled as i64,
                t.last_run_at,
                t.next_run_at,
                t.last_result,
                t.created_at,
                t.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_scheduled_tasks(&self) -> AgResult<Vec<ScheduledTask>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id,name,task_type,schedule_kind,schedule_time,interval_minutes,account_ids,platform_ids,
                    enabled,last_run_at,next_run_at,last_result,created_at,updated_at
             FROM scheduled_tasks ORDER BY created_at",
        )?;
        let rows = stmt.query_map([], row_to_scheduled_task)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn scheduled_task_by_id(&self, id: &str) -> AgResult<Option<ScheduledTask>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id,name,task_type,schedule_kind,schedule_time,interval_minutes,account_ids,platform_ids,
                    enabled,last_run_at,next_run_at,last_result,created_at,updated_at
             FROM scheduled_tasks WHERE id=?1",
        )?;
        let row = stmt.query_row(params![id], row_to_scheduled_task).optional()?;
        Ok(row)
    }

    pub fn delete_scheduled_task(&self, id: &str) -> AgResult<()> {
        self.conn()
            .execute("DELETE FROM scheduled_tasks WHERE id=?1", params![id])?;
        Ok(())
    }

    // ============ 应用日志 ============

    pub fn insert_log(
        &self,
        level: &str,
        category: &str,
        message: &str,
        platform_id: Option<&str>,
        account_id: Option<&str>,
    ) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO logs (level, category, message, platform_id, account_id, created_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![level, category, message, platform_id, account_id, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn list_logs(
        &self,
        level: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> AgResult<(Vec<LogEntry>, i64)> {
        let conn = self.conn();
        let where_clause = "WHERE (?1 IS NULL OR level=?1) AND (?2 IS NULL OR category=?2)
             AND (?3 IS NULL OR message LIKE '%'||?3||'%')";
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM logs {where_clause}"),
            params![level, category, keyword],
            |r| r.get(0),
        )?;
        let mut stmt = conn.prepare(&format!(
            "SELECT id, level, category, message, platform_id, account_id, created_at
             FROM logs {where_clause} ORDER BY id DESC LIMIT ?4 OFFSET ?5"
        ))?;
        let rows = stmt.query_map(
            params![level, category, keyword, page_size, (page - 1) * page_size],
            |r| {
                Ok(LogEntry {
                    id: r.get(0)?,
                    level: r.get(1)?,
                    category: r.get(2)?,
                    message: r.get(3)?,
                    platform_id: r.get(4)?,
                    account_id: r.get(5)?,
                    created_at: r.get(6)?,
                })
            },
        )?;
        Ok((rows.collect::<Result<Vec<_>, _>>()?, total))
    }

    pub fn clear_logs(&self) -> AgResult<usize> {
        self.conn().execute("DELETE FROM logs", []).map_err(Into::into)
    }

    // ============ 用量事件 ============

    pub fn insert_usage_event(&self, account_id: &str, platform_id: &str, e: &UsageEvent, raw: &str) -> AgResult<()> {
        self.conn().execute(
            "INSERT OR REPLACE INTO usage_events (id, account_id, platform_id, event_id, ts,
             source, operation, model_tier, credits, cost, raw, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                format!("{}:{}", account_id, e.event_id.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string())),
                account_id,
                platform_id,
                e.event_id,
                e.timestamp,
                e.source,
                e.operation,
                e.model_tier,
                e.credits,
                e.cost,
                raw,
                now_rfc3339(),
            ],
        )?;
        Ok(())
    }

    // ============ 设置 ============

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.conn()
            .query_row("SELECT value FROM settings WHERE key=?1", params![key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// 删除设置键（不存在时静默成功）
    pub fn delete_setting(&self, key: &str) -> AgResult<()> {
        self.conn().execute("DELETE FROM settings WHERE key=?1", params![key])?;
        Ok(())
    }

    pub fn all_settings(&self) -> AgResult<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT key, value FROM settings ORDER BY key")?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ============ 授权会话 ============

    pub fn insert_auth_session(&self, state: &str, account_id: &str, platform_id: &str, redirect_uri: &str, expires_in_seconds: i64) -> AgResult<()> {
        let now = chrono::Utc::now();
        let expires = now + chrono::Duration::seconds(expires_in_seconds);
        self.conn().execute(
            "INSERT INTO auth_sessions (state, account_id, platform_id, redirect_uri, created_at, expires_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![state, account_id, platform_id, redirect_uri, now.to_rfc3339(), expires.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_auth_session(&self, state: &str) -> AgResult<Option<(String, String, String)>> {
        // (account_id, platform_id, redirect_uri)
        let conn = self.conn();
        conn.query_row(
            "SELECT account_id, platform_id, redirect_uri FROM auth_sessions
             WHERE state=?1 AND expires_at > ?2",
            params![state, now_rfc3339()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn delete_auth_session(&self, state: &str) -> AgResult<()> {
        self.conn()
            .execute("DELETE FROM auth_sessions WHERE state=?1", params![state])?;
        Ok(())
    }

    /// 清理过期授权会话
    pub fn cleanup_expired_sessions(&self) -> AgResult<()> {
        self.conn()
            .execute("DELETE FROM auth_sessions WHERE expires_at <= ?1", params![now_rfc3339()])?;
        Ok(())
    }

    /// 数据库备份（VACUUM INTO）
    pub fn backup_to(&self, dest: &Path) -> AgResult<()> {
        self.conn()
            .execute("VACUUM INTO ?1", params![dest.to_string_lossy()])?;
        Ok(())
    }
}

fn row_to_account(r: &rusqlite::Row) -> rusqlite::Result<Account> {
    let auth_status: String = r.get("auth_status")?;
    Ok(Account {
        id: r.get("id")?,
        platform_id: r.get("platform_id")?,
        platform_account_id: r.get("platform_account_id")?,
        account_name: r.get("account_name")?,
        nickname: r.get("nickname")?,
        avatar_url: r.get("avatar_url")?,
        account_type: r.get("account_type")?,
        group_id: r.get("group_id")?,
        note: r.get("note")?,
        auth_status: AuthStatus::from_str(&auth_status),
        enabled: r.get::<_, i64>("enabled")? != 0,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        last_verified_at: r.get("last_verified_at")?,
        sort_order: r.get("sort_order").unwrap_or(0),
        widget_visible: r.get::<_, i64>("widget_visible").unwrap_or(1) != 0,
    })
}

fn row_to_credit(r: &rusqlite::Row) -> rusqlite::Result<CreditInfo> {
    Ok(CreditInfo {
        account_id: r.get("account_id")?,
        platform_id: r.get("platform_id")?,
        account_scope: r.get("account_scope")?,
        total_credits: r.get("total_credits")?,
        available_credits: r.get("available_credits")?,
        used_credits: r.get("used_credits")?,
        unit: r.get("unit")?,
        data_status: r.get("data_status")?,
        data_source: r.get("data_source")?,
        updated_at: r.get("updated_at")?,
    })
}

fn row_to_snapshot(r: &rusqlite::Row) -> rusqlite::Result<CreditSnapshot> {
    Ok(CreditSnapshot {
        id: r.get("id")?,
        account_id: r.get("account_id")?,
        platform_id: r.get("platform_id")?,
        total_credits: r.get("total_credits")?,
        available_credits: r.get("available_credits")?,
        used_credits: r.get("used_credits")?,
        unit: r.get("unit")?,
        recorded_at: r.get("recorded_at")?,
    })
}

fn row_to_quota(r: &rusqlite::Row) -> rusqlite::Result<QuotaPackage> {
    Ok(QuotaPackage {
        id: r.get("id")?,
        account_id: r.get("account_id")?,
        platform_id: r.get("platform_id")?,
        name: r.get("name")?,
        source: r.get("source")?,
        status: r.get("status")?,
        limit_value: r.get("limit_value")?,
        used_value: r.get("used_value")?,
        remaining_value: r.get("remaining_value")?,
        unit: r.get("unit")?,
        activated_at: r.get("activated_at")?,
        expires_at: r.get("expires_at")?,
        updated_at: r.get("updated_at")?,
    })
}

fn row_to_checkin(r: &rusqlite::Row) -> rusqlite::Result<CheckinRecord> {
    Ok(CheckinRecord {
        id: r.get("id")?,
        account_id: r.get("account_id")?,
        platform_id: r.get("platform_id")?,
        checkin_date: r.get("checkin_date")?,
        status: r.get("status")?,
        reward: r.get("reward")?,
        operation_type: r.get("operation_type")?,
        verified: r.get::<_, i64>("verified")? != 0,
        source: r.get("source")?,
        created_at: r.get("created_at")?,
    })
}

fn row_to_task(r: &rusqlite::Row) -> rusqlite::Result<TaskRecord> {
    let payload: Option<String> = r.get("payload")?;
    let result: Option<String> = r.get("result")?;
    Ok(TaskRecord {
        id: r.get("id")?,
        task_type: r.get("task_type")?,
        platform_id: r.get("platform_id")?,
        account_id: r.get("account_id")?,
        status: r.get("status")?,
        error_code: r.get("error_code")?,
        error_message: r.get("error_message")?,
        progress_total: r.get("progress_total")?,
        progress_done: r.get("progress_done")?,
        payload: payload.and_then(|s| serde_json::from_str(&s).ok()),
        result: result.and_then(|s| serde_json::from_str(&s).ok()),
        created_at: r.get("created_at")?,
        started_at: r.get("started_at")?,
        finished_at: r.get("finished_at")?,
    })
}

fn row_to_scheduled_task(r: &rusqlite::Row) -> rusqlite::Result<ScheduledTask> {
    let enabled: i64 = r.get("enabled")?;
    Ok(ScheduledTask {
        id: r.get("id")?,
        name: r.get("name")?,
        task_type: r.get("task_type")?,
        schedule_kind: r.get("schedule_kind")?,
        schedule_time: r.get("schedule_time")?,
        interval_minutes: r.get("interval_minutes")?,
        account_ids: r.get("account_ids")?,
        platform_ids: r.get("platform_ids")?,
        enabled: enabled != 0,
        last_run_at: r.get("last_run_at")?,
        next_run_at: r.get("next_run_at")?,
        last_result: r.get("last_result")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

// ============ 其他 AI 工具余额（external） ============

fn row_to_external_entry(r: &rusqlite::Row) -> rusqlite::Result<ExternalEntry> {
    Ok(ExternalEntry {
        id: r.get(0)?,
        name: r.get(1)?,
        provider_id: r.get(2)?,
        kind: r.get(3)?,
        currency: r.get(4)?,
        note: r.get(5)?,
        enabled: r.get::<_, i64>(6)? != 0,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        avatar: r.get(9)?,
    })
}

impl Db {
    pub fn insert_external_entry(&self, e: &ExternalEntry) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO external_entries (id, name, provider_id, kind, currency, note, enabled, created_at, updated_at, avatar)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![e.id, e.name, e.provider_id, e.kind, e.currency, e.note, e.enabled, e.created_at, e.updated_at, e.avatar],
        )?;
        Ok(())
    }

    pub fn update_external_entry(&self, e: &ExternalEntry) -> AgResult<()> {
        self.conn().execute(
            "UPDATE external_entries SET name=?1, currency=?2, note=?3, enabled=?4, updated_at=?5, avatar=?6 WHERE id=?7",
            params![e.name, e.currency, e.note, e.enabled, e.updated_at, e.avatar, e.id],
        )?;
        Ok(())
    }

    pub fn external_entry_by_id(&self, id: &str) -> AgResult<Option<ExternalEntry>> {
        let conn = self.conn();
        conn.query_row(
            "SELECT id, name, provider_id, kind, currency, note, enabled, created_at, updated_at, avatar
             FROM external_entries WHERE id = ?1",
            params![id],
            |r| row_to_external_entry(r).map_err(Into::into),
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn list_external_entries(&self) -> AgResult<Vec<ExternalEntry>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, provider_id, kind, currency, note, enabled, created_at, updated_at, avatar
             FROM external_entries ORDER BY created_at",
        )?;
        let rows = stmt
            .query_map([], |r| row_to_external_entry(r))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_external_entry(&self, id: &str) -> AgResult<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM external_balance_records WHERE entry_id = ?1", params![id])?;
        conn.execute("DELETE FROM external_transactions WHERE entry_id = ?1", params![id])?;
        conn.execute("DELETE FROM external_entries WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn append_external_record(&self, r: &ExternalBalanceRecord) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO external_balance_records (id, entry_id, balance, currency, source, remark, recorded_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![r.id, r.entry_id, r.balance, r.currency, r.source, r.remark, r.recorded_at],
        )?;
        Ok(())
    }

    pub fn latest_external_record(&self, entry_id: &str) -> AgResult<Option<ExternalBalanceRecord>> {
        let conn = self.conn();
        conn.query_row(
            "SELECT id, entry_id, balance, currency, source, remark, recorded_at
             FROM external_balance_records WHERE entry_id = ?1
             ORDER BY recorded_at DESC LIMIT 1",
            params![entry_id],
            |r| {
                Ok(ExternalBalanceRecord {
                    id: r.get(0)?,
                    entry_id: r.get(1)?,
                    balance: r.get(2)?,
                    currency: r.get(3)?,
                    source: r.get(4)?,
                    remark: r.get(5)?,
                    recorded_at: r.get(6)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn external_records(
        &self,
        entry_id: &str,
        page: i64,
        page_size: i64,
    ) -> AgResult<(Vec<ExternalBalanceRecord>, i64)> {
        let conn = self.conn();
        let total: i64 = conn.query_row(
            "SELECT COUNT(*) FROM external_balance_records WHERE entry_id = ?1",
            params![entry_id],
            |r| r.get(0),
        )?;
        let mut stmt = conn.prepare(
            "SELECT id, entry_id, balance, currency, source, remark, recorded_at
             FROM external_balance_records WHERE entry_id = ?1
             ORDER BY recorded_at DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt
            .query_map(params![entry_id, page_size, (page - 1) * page_size], |r| {
                Ok(ExternalBalanceRecord {
                    id: r.get(0)?,
                    entry_id: r.get(1)?,
                    balance: r.get(2)?,
                    currency: r.get(3)?,
                    source: r.get(4)?,
                    remark: r.get(5)?,
                    recorded_at: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((rows, total))
    }

    pub fn latest_external_balance(&self, entry_id: &str) -> AgResult<Option<f64>> {
        let conn = self.conn();
        conn.query_row(
            "SELECT balance FROM external_balance_records
             WHERE entry_id = ?1 AND balance IS NOT NULL
             ORDER BY recorded_at DESC LIMIT 1",
            params![entry_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn insert_external_transaction(&self, t: &ExternalTransaction) -> AgResult<()> {
        self.conn().execute(
            "INSERT INTO external_transactions (id, entry_id, tx_type, amount, currency, balance_after, remark, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![t.id, t.entry_id, t.tx_type, t.amount, t.currency, t.balance_after, t.remark, t.created_at],
        )?;
        Ok(())
    }

    pub fn external_transactions(
        &self,
        entry_id: &str,
        page: i64,
        page_size: i64,
    ) -> AgResult<(Vec<ExternalTransaction>, i64)> {
        let conn = self.conn();
        let total: i64 = conn.query_row(
            "SELECT COUNT(*) FROM external_transactions WHERE entry_id = ?1",
            params![entry_id],
            |r| r.get(0),
        )?;
        let mut stmt = conn.prepare(
            "SELECT id, entry_id, tx_type, amount, currency, balance_after, remark, created_at
             FROM external_transactions WHERE entry_id = ?1
             ORDER BY created_at DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt
            .query_map(params![entry_id, page_size, (page - 1) * page_size], |r| {
                Ok(ExternalTransaction {
                    id: r.get(0)?,
                    entry_id: r.get(1)?,
                    tx_type: r.get(2)?,
                    amount: r.get(3)?,
                    currency: r.get(4)?,
                    balance_after: r.get(5)?,
                    remark: r.get(6)?,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((rows, total))
    }

    /// 全部启用条目的最新余额（HTTP API 用）
    pub fn external_entries_with_balance(&self) -> AgResult<Vec<(ExternalEntry, Option<f64>, Option<String>)>> {
        let entries = self.list_external_entries()?;
        let mut out = Vec::new();
        for e in entries {
            let latest = self.latest_external_record(&e.id)?;
            out.push((
                e,
                latest.as_ref().and_then(|r| r.balance),
                latest.map(|r| r.recorded_at),
            ));
        }
        Ok(out)
    }
}

const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS groups (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS accounts (
    id TEXT PRIMARY KEY,
    platform_id TEXT NOT NULL,
    platform_account_id TEXT,
    account_name TEXT NOT NULL,
    nickname TEXT,
    avatar_url TEXT,
    account_type TEXT NOT NULL DEFAULT 'personal',
    group_id TEXT,
    note TEXT,
    auth_status TEXT NOT NULL DEFAULT 'pending',
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    last_verified_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_accounts_platform ON accounts(platform_id);
CREATE TABLE IF NOT EXISTS credits (
    account_id TEXT PRIMARY KEY,
    platform_id TEXT NOT NULL,
    account_scope TEXT NOT NULL DEFAULT 'personal',
    total_credits REAL,
    available_credits REAL,
    used_credits REAL,
    unit TEXT NOT NULL DEFAULT 'credits',
    data_status TEXT NOT NULL,
    data_source TEXT,
    updated_at TEXT
);
CREATE TABLE IF NOT EXISTS credit_history (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    platform_id TEXT NOT NULL,
    total_credits REAL,
    available_credits REAL,
    used_credits REAL,
    unit TEXT NOT NULL,
    recorded_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_credit_history_account ON credit_history(account_id, recorded_at);
CREATE TABLE IF NOT EXISTS quota_packages (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    platform_id TEXT NOT NULL,
    name TEXT,
    source TEXT,
    status TEXT,
    limit_value REAL,
    used_value REAL,
    remaining_value REAL,
    unit TEXT,
    activated_at TEXT,
    expires_at TEXT,
    updated_at TEXT
);
CREATE TABLE IF NOT EXISTS checkin_records (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    platform_id TEXT NOT NULL,
    checkin_date TEXT NOT NULL,
    status TEXT NOT NULL,
    reward TEXT,
    operation_type TEXT NOT NULL,
    verified INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(account_id, checkin_date)
);
CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    task_type TEXT NOT NULL,
    platform_id TEXT,
    account_id TEXT,
    status TEXT NOT NULL DEFAULT 'pending',
    error_code TEXT,
    error_message TEXT,
    progress_total INTEGER NOT NULL DEFAULT 0,
    progress_done INTEGER NOT NULL DEFAULT 0,
    payload TEXT,
    result TEXT,
    created_at TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
CREATE TABLE IF NOT EXISTS task_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT NOT NULL,
    level TEXT NOT NULL,
    message TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS usage_events (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    platform_id TEXT NOT NULL,
    event_id TEXT,
    ts TEXT,
    source TEXT,
    operation TEXT,
    model_tier TEXT,
    credits REAL,
    cost REAL,
    raw TEXT,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    level TEXT NOT NULL,
    category TEXT NOT NULL,
    message TEXT NOT NULL,
    platform_id TEXT,
    account_id TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_logs_created ON logs(created_at);
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS auth_sessions (
    state TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    platform_id TEXT NOT NULL,
    redirect_uri TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);
"#;

/// V3：账号手动排序（拖拽排序持久化）
const SCHEMA_V3: &str = r#"
ALTER TABLE accounts ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;
UPDATE accounts SET sort_order = (
  SELECT COUNT(*) + 1 FROM accounts a2 WHERE a2.created_at > accounts.created_at
);
"#;

/// V4：账号在桌面小组件中的可见性（默认展示）
const SCHEMA_V4: &str = r#"
ALTER TABLE accounts ADD COLUMN widget_visible INTEGER NOT NULL DEFAULT 1;
"#;

/// V5：定时任务（任务中心：定时签到 / 定时积分刷新 / 定时校验）
const SCHEMA_V5: &str = r#"
CREATE TABLE IF NOT EXISTS scheduled_tasks (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    task_type TEXT NOT NULL,
    schedule_kind TEXT NOT NULL DEFAULT 'daily',
    schedule_time TEXT,
    interval_minutes INTEGER,
    account_ids TEXT,
    platform_ids TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    last_run_at TEXT,
    next_run_at TEXT,
    last_result TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// V6：AI 工具余额条目头像（base64 data URL，列表与悬浮组件展示）
const SCHEMA_V6: &str = r#"
ALTER TABLE external_entries ADD COLUMN avatar TEXT;
"#;

const SCHEMA_V2: &str = r#"
CREATE TABLE IF NOT EXISTS external_entries (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    provider_id TEXT,
    kind TEXT NOT NULL DEFAULT 'manual',
    currency TEXT NOT NULL DEFAULT 'CNY',
    note TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS external_balance_records (
    id TEXT PRIMARY KEY,
    entry_id TEXT NOT NULL,
    balance REAL,
    currency TEXT NOT NULL,
    source TEXT NOT NULL,
    remark TEXT,
    recorded_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ext_records_entry ON external_balance_records(entry_id, recorded_at);
CREATE TABLE IF NOT EXISTS external_transactions (
    id TEXT PRIMARY KEY,
    entry_id TEXT NOT NULL,
    tx_type TEXT NOT NULL,
    amount REAL NOT NULL,
    currency TEXT NOT NULL,
    balance_after REAL,
    remark TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ext_tx_entry ON external_transactions(entry_id, created_at);
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> Db {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        Db::open(&path).unwrap()
    }

    #[test]
    fn test_account_crud() {
        let db = test_db();
        let id = uuid::Uuid::new_v4().to_string();
        let account = Account {
            id: id.clone(),
            platform_id: "workbuddy".into(),
            platform_account_id: None,
            account_name: "测试账号".into(),
            nickname: None,
            avatar_url: None,
            account_type: "personal".into(),
            group_id: None,
            note: None,
            auth_status: AuthStatus::Pending,
            enabled: true,
            created_at: now_rfc3339(),
            updated_at: now_rfc3339(),
            last_verified_at: None,
            sort_order: 0,
            widget_visible: true,
        };
        db.insert_account(&account).unwrap();
        let loaded = db.account_by_id(&id).unwrap().unwrap();
        assert_eq!(loaded.account_name, "测试账号");
        assert_eq!(loaded.auth_status, AuthStatus::Pending);

        let mut a2 = loaded.clone();
        a2.account_name = "改名".into();
        a2.auth_status = AuthStatus::Authorized;
        db.update_account(&a2).unwrap();
        let loaded2 = db.account_by_id(&id).unwrap().unwrap();
        assert_eq!(loaded2.account_name, "改名");
        assert_eq!(loaded2.auth_status, AuthStatus::Authorized);

        db.delete_account(&id).unwrap();
        assert!(db.account_by_id(&id).unwrap().is_none());
    }

    #[test]
    fn test_auth_session_expiry() {
        let db = test_db();
        db.insert_auth_session("s1", "a1", "workbuddy", "http://127.0.0.1:1/cb", 600).unwrap();
        let s = db.get_auth_session("s1").unwrap().unwrap();
        assert_eq!(s.0, "a1");
        db.delete_auth_session("s1").unwrap();
        assert!(db.get_auth_session("s1").unwrap().is_none());
        // 过期会话不可取
        let conn = db.conn();
        conn.execute(
            "INSERT INTO auth_sessions (state, account_id, platform_id, redirect_uri, created_at, expires_at)
             VALUES ('s2','a1','workbuddy','x','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        drop(conn);
        assert!(db.get_auth_session("s2").unwrap().is_none());
    }

    #[test]
    fn test_settings_roundtrip() {
        let db = test_db();
        assert!(db.get_setting("k").is_none());
        db.set_setting("k", "v1").unwrap();
        db.set_setting("k", "v2").unwrap();
        assert_eq!(db.get_setting("k").unwrap(), "v2");
    }

    #[test]
    fn test_checkin_unique_upsert() {
        let db = test_db();
        let r = CheckinRecord {
            id: uuid::Uuid::new_v4().to_string(),
            account_id: "a1".into(),
            platform_id: "workbuddy".into(),
            checkin_date: "2026-12-15".into(),
            status: "success".into(),
            reward: None,
            operation_type: CHECKIN_OP_MANUAL.into(),
            verified: false,
            source: "user_confirmation".into(),
            created_at: now_rfc3339(),
        };
        db.upsert_checkin_record(&r).unwrap();
        db.upsert_checkin_record(&r).unwrap();
        let (_, total) = db.list_checkin_history(Some("a1"), None, None, None, 1, 10).unwrap();
        assert_eq!(total, 1);
    }
}
