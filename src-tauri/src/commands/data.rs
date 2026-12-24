//! 数据目录管理：路径查询与打开（持久化 / 迁移说明见设置页）

use crate::error::{AgResult, AgError};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

/// 数据目录决策：
/// 1) 安装目录可写（NSIS 安装含 uninstall.exe）→ 便携模式，数据放在 exe 目录下 data\（日志/账号数据全部本地化）
/// 2) 否则回退 Roaming\AgkeHub
/// 检测到旧目录存在库而新目录没有时自动迁移。
pub fn resolve_data_dir(app: &AppHandle) -> AgResult<(std::path::PathBuf, bool)> {
    let roaming = {
        let old = app
            .path()
            .app_data_dir()
            .map_err(|e| AgError::internal(format!("获取应用数据目录失败：{e}")))?;
        old.parent()
            .map(|p| p.join("AgkeHub"))
            .unwrap_or_else(|| old.clone())
    };

    // 便携模式：exe 所在目录 + data
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            // NSIS 安装目录特征（避免开发目录/临时目录误判）
            if exe_dir.join("uninstall.exe").exists() {
                let portable = exe_dir.join("data");
                // 可写性探测：创建目录 + 写探针文件
                if std::fs::create_dir_all(&portable).is_ok() {
                    let probe = portable.join(".write_probe");
                    if std::fs::write(&probe, b"ok").is_ok() {
                        let _ = std::fs::remove_file(&probe);
                        // 旧 Roaming 数据迁移到便携目录
                        let src = roaming.join("agkehub.db");
                        let dst = portable.join("agkehub.db");
                        if src.exists() && !dst.exists() {
                            for suffix in ["", "-wal", "-shm"] {
                                let s = roaming.join(format!("agkehub.db{suffix}"));
                                if s.exists() {
                                    let _ = std::fs::copy(
                                        &s,
                                        portable.join(format!("agkehub.db{suffix}")),
                                    );
                                }
                            }
                            eprintln!(
                                "[Agkehub] 便携模式：已迁移数据 {} → {}",
                                roaming.display(),
                                portable.display()
                            );
                        }
                        return Ok((portable, true));
                    }
                }
            }
        }
    }
    Ok((roaming, false))
}

/// 数据目录：便携模式优先，否则 Roaming\AgkeHub（与 lib.rs 启动逻辑一致）
pub fn data_dir(app: &AppHandle) -> AgResult<std::path::PathBuf> {
    Ok(resolve_data_dir(app)?.0)
}

#[tauri::command]
pub fn data_dir_path(app: AppHandle) -> AgResult<crate::models::ApiResponse<String>> {
    Ok(crate::models::ApiResponse::ok(
        data_dir(&app)?.display().to_string(),
    ))
}

/// 在系统文件管理器中打开数据目录
#[tauri::command]
pub fn data_dir_open(app: AppHandle) -> AgResult<crate::models::ApiResponse<String>> {
    let dir = data_dir(&app)?;
    std::fs::create_dir_all(&dir)?;
    app.opener()
        .open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| AgError::internal(format!("打开数据目录失败：{e}")))?;
    Ok(crate::models::ApiResponse::ok(dir.display().to_string()))
}
