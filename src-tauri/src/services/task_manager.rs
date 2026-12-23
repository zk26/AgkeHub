//! 批量任务管理（对应规范第八章：并发、幂等、任务记录）

use crate::error::{AgError, AgResult};
use crate::models::now_rfc3339;
use crate::services::{logger, Services};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

pub struct TaskManager {
    handles: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    semaphore: std::sync::RwLock<Arc<Semaphore>>,
    max_concurrency: Mutex<usize>,
}

impl TaskManager {
    pub fn new(max_concurrency: usize) -> Self {
        let n = max_concurrency.max(1);
        Self {
            handles: Mutex::new(HashMap::new()),
            semaphore: std::sync::RwLock::new(Arc::new(Semaphore::new(n))),
            max_concurrency: Mutex::new(n),
        }
    }

    pub fn max_concurrency(&self) -> usize {
        *self.max_concurrency.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 动态调整并发上限（对尚未开始的任务生效）
    pub fn set_concurrency(&self, n: usize) {
        let n = n.max(1);
        *self.max_concurrency.lock().unwrap_or_else(|p| p.into_inner()) = n;
        *self.semaphore.write().unwrap_or_else(|p| p.into_inner()) =
            Arc::new(Semaphore::new(n));
    }

    fn semaphore(&self) -> Arc<Semaphore> {
        Arc::clone(&self.semaphore.read().unwrap_or_else(|p| p.into_inner()))
    }

    /// 创建并调度任务：先落库为 pending，运行时受全局并发信号量限制
    pub fn spawn<F>(
        &self,
        services: &Arc<Services>,
        task_type: &str,
        platform_id: Option<String>,
        account_id: Option<String>,
        payload: serde_json::Value,
        fut: F,
    ) -> AgResult<String>
    where
        F: Future<Output = AgResult<serde_json::Value>> + Send + 'static,
    {
        let task_id = uuid::Uuid::new_v4().to_string();
        let record = crate::models::TaskRecord {
            id: task_id.clone(),
            task_type: task_type.to_string(),
            platform_id: platform_id.clone(),
            account_id: account_id.clone(),
            status: "pending".into(),
            error_code: None,
            error_message: None,
            progress_total: 0,
            progress_done: 0,
            payload: Some(payload),
            result: None,
            created_at: now_rfc3339(),
            started_at: None,
            finished_at: None,
        };
        services.db.insert_task(&record)?;
        services
            .db
            .add_task_log(&task_id, "info", "任务已创建，等待调度")?;

        let svc = Arc::clone(services);
        let semaphore = self.semaphore();
        let tid = task_id.clone();
        let tt = task_type.to_string();
        let pid = platform_id.clone();
        let aid = account_id.clone();

        let handle = tokio::spawn(async move {
            let _permit = semaphore.acquire_owned().await;
            let _ = svc.db.update_task_status(&tid, "running", true, false);
            let _ = svc.db.add_task_log(&tid, "info", "任务开始执行");
            logger::log_event(
                &svc,
                "info",
                "task",
                &format!("任务 {tt} 开始执行"),
                pid.as_deref(),
                aid.as_deref(),
            );
            match fut.await {
                Ok(result) => {
                    let _ = svc.db.set_task_result(&tid, &result);
                    let _ = svc.db.update_task_status(&tid, "succeeded", false, true);
                    let _ = svc.db.add_task_log(&tid, "info", "任务成功完成");
                }
                Err(e) => {
                    let _ = svc.db.set_task_error(&tid, e.code.as_str(), &e.message);
                    let _ = svc.db.update_task_status(&tid, "failed", false, true);
                    let _ = svc
                        .db
                        .add_task_log(&tid, "error", &format!("[{}] {}", e.code.as_str(), e.message));
                    logger::log_event(
                        &svc,
                        "error",
                        "task",
                        &format!("任务 {tt} 失败：{}", e.message),
                        pid.as_deref(),
                        aid.as_deref(),
                    );
                }
            }
        });

        self.handles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(task_id.clone(), handle);
        Ok(task_id)
    }

    /// 取消任务
    pub fn cancel(&self, services: &Services, task_id: &str) -> AgResult<()> {
        let handle = self
            .handles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(task_id);
        match handle {
            Some(h) => {
                h.abort();
                services
                    .db
                    .update_task_status(task_id, "cancelled", false, true)?;
                services
                    .db
                    .set_task_error(task_id, "CANCELLED", "任务已被用户取消")?;
                services.db.add_task_log(task_id, "warn", "任务已被用户取消")?;
                Ok(())
            }
            None => {
                let task = services
                    .db
                    .task_by_id(task_id)?
                    .ok_or_else(|| AgError::not_found("任务不存在"))?;
                if task.status == "pending" || task.status == "running" {
                    services
                        .db
                        .update_task_status(task_id, "cancelled", false, true)?;
                    services
                        .db
                        .set_task_error(task_id, "CANCELLED", "任务已被用户取消")?;
                    Ok(())
                } else {
                    Err(AgError::validation("任务已结束，无法取消"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semaphore_respects_concurrency() {
        let tm = TaskManager::new(3);
        assert_eq!(tm.max_concurrency(), 3);
        let tm2 = TaskManager::new(0);
        assert_eq!(tm2.max_concurrency(), 1);
    }
}
