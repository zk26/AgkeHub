//! Agkehub —— 多平台 AI 账号管理中心
//!
//! 架构（规范第一章）：
//! Vue UI → Tauri Commands → Application Services → Platform Registry
//!        → Platform Adapter → Official Platform API → Response Normalizer
//!        → SQLite → Vue UI

mod adapters;
mod api_server;
mod commands;
mod credential;
mod db;
mod desktop_credential;
mod error;
mod external_provider;
mod models;
mod services;
mod state;
mod tray_badge;
mod widget_native;

use adapters::{qoder::QoderAdapter, trae::TraeAdapter, trae_enterprise::TraeEnterpriseAdapter, workbuddy::WorkBuddyAdapter};
use state::AppState;
use std::sync::{Arc, Mutex};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{TrayIconBuilder, TrayIconEvent},
    Manager,
};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// 清理 TEMP 里软件内更新残留的安装包（agkehub-*-setup.exe）。
/// 文件被正在运行的安装向导占用时删除失败直接忽略（下次启动再清）。
fn cleanup_stale_installers() {
    let temp = std::env::temp_dir();
    if let Ok(entries) = std::fs::read_dir(&temp) {
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("agkehub-") && name.ends_with("-setup.exe") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

pub fn run() {
    tauri::Builder::default()
        // 单实例保护：重复启动时唤起已有实例，避免 WebView2 数据目录与数据库被并发占用
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            commands::widget::show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        // 关闭主窗口 = 隐藏到系统托盘，不退出应用
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(|app| {
            let handle = app.handle().clone();

            // 数据目录：安装目录可写 → 便携模式（数据/日志本地化在安装目录 data\），否则 Roaming\AgkeHub
            // 旧版本数据在 Roaming\com.agkehub.app，首次启动自动迁移
            let old_dir = handle.path().app_data_dir()?;
            let (data_dir, portable) = commands::data::resolve_data_dir(&handle)?;
            std::fs::create_dir_all(&data_dir)?;
            if !portable {
                let old_db = old_dir.join("agkehub.db");
                let new_db = data_dir.join("agkehub.db");
                if old_db.exists() && !new_db.exists() {
                    std::fs::copy(&old_db, &new_db)?;
                    eprintln!(
                        "[Agkehub] 已迁移旧版数据：{} → {}",
                        old_dir.display(),
                        data_dir.display()
                    );
                }
            }

            // 数据库
            let db = db::Db::open(&data_dir.join("agkehub.db"))?;

            // HTTP 客户端（全部走 HTTPS + 可配置超时）
            let timeout = db
                .get_setting(services::SET_TIMEOUT_SECONDS)
                .and_then(|s| s.parse().ok())
                .unwrap_or(30u64);
            let http = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(timeout))
                .user_agent(concat!("Agkehub/", env!("CARGO_PKG_VERSION")))
                .build()?;

            // 任务管理器（默认最大并发 3，可在设置中调整）
            let concurrency = db
                .get_setting(services::SET_MAX_CONCURRENCY)
                .and_then(|s| s.parse().ok())
                .unwrap_or(3usize);

            let services = Arc::new(services::Services {
                db,
                creds: credential::CredentialStore,
                http,
                tasks: services::TaskManager::new(concurrency),
                app: Mutex::new(Some(handle.clone())),
            });

            // 注册平台适配器（新平台只需新增 Adapter，无需改动核心系统）
            let registry = Arc::new(adapters::Registry::default());
            registry.register(Arc::new(WorkBuddyAdapter::new(services.clone())))?;
            registry.register(Arc::new(TraeAdapter::new(services.clone())))?;
            registry.register(Arc::new(TraeEnterpriseAdapter::new(
                services.clone(),
            )))?;
            registry.register(Arc::new(QoderAdapter::new(services.clone())))?;

            app.manage(AppState {
                services: services.clone(),
                registry: registry.clone(),
                api_server: api_server::ApiServerState::new(),
            });

            services::logger::log_event(
                &services,
                "info",
                "app",
                "Agkehub 启动完成",
                None,
                None,
            );

            // 自动签到后台循环：启动补签 + 每 30 分钟检查一轮（可在设置中关闭）
            commands::checkin::spawn_auto_checkin_loop(services.clone(), registry.clone());
            commands::schedule::spawn_scheduler_loop(services.clone(), registry.clone());

            // 清理 TEMP 里残留的旧安装包（软件内更新装完不会自动删，累积占空间）
            cleanup_stale_installers();

            // 系统托盘
            let svc_for_tray = services.clone();
            let show_main =
                MenuItem::with_id(app, "show_main", "显示主窗口", true, None::<&str>)?;
            let toggle_widget = MenuItem::with_id(
                app,
                "toggle_widget",
                "固定 / 关闭余额小组件",
                true,
                None::<&str>,
            )?;
            let quit = MenuItem::with_id(app, "quit", "退出 Agkehub", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_main, &toggle_widget, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main-tray")
                .icon(app.default_window_icon().expect("缺少应用图标").clone())
                .menu(&menu)
                .show_menu_on_left_click(true)
                .tooltip("Agkehub — 多平台 AI 账号管理中心")
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "show_main" => commands::widget::show_main(app),
                    "toggle_widget" => {
                        if let Err(e) = commands::widget::toggle_widget_impl(app) {
                            services::logger::log_event(
                                &svc_for_tray,
                                "warn",
                                "widget",
                                &format!("托盘切换小组件失败：{}", e.message),
                                None,
                                None,
                            );
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            // 余额气泡：按设置自动恢复（tray_badge.enabled = "1"）
            if services.db.get_setting("tray_badge.enabled").as_deref() == Some("1") {
                let _ = crate::tray_badge::toggle_badge_impl(app.handle());
            }
            // 桌面小插件：按设置自动恢复（app.auto_widget = "1"）
            if services.db.get_setting("app.auto_widget").as_deref() == Some("1") {
                let _ = crate::widget_native::toggle_widget_impl(app.handle());
            }
            // 左键单击托盘 = 显示主窗口
            tray.on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click { button, .. } = event {
                    if button == tauri::tray::MouseButton::Left {
                        commands::widget::show_main(tray.app_handle());
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // 平台管理
            commands::platform::platform_list,
            commands::platform::platform_get_capabilities,
            commands::platform::platform_register,
            commands::platform::platform_adapter_action,
            // 账号管理
            commands::account::account_add,
            commands::account::account_list,
            commands::account::account_get,
            commands::account::account_update,
            commands::account::account_delete,
            commands::account::account_validate,
            commands::account::account_disconnect,
            commands::account::account_import_desktop,
            commands::account::account_apply_token,
            commands::account::group_list,
            commands::account::group_create,
            // 其他 AI 工具余额
            commands::external::external_providers,
            commands::external::external_entry_list,
            commands::external::external_entry_add,
            commands::external::external_entry_update,
            commands::external::external_entry_delete,
            commands::external::external_manual_set,
            commands::external::external_key_set,
            commands::external::external_query,
            commands::external::external_query_all,
            commands::external::external_transaction_add,
            commands::external::external_transaction_list,
            commands::external::external_record_list,
            commands::external::api_server_start,
            commands::external::api_server_stop,
            commands::external::api_server_status,
            commands::external::api_server_set_port,
            commands::external::external_platform_balances,
            // 桌面小组件
            commands::widget::widget_toggle,
            commands::widget::widget_status,
            commands::widget::widget_open_main,
            commands::widget::widget_reset_size,
            commands::widget::panel_preview_data,
            // 授权
            commands::auth::account_authorize,
            commands::auth::account_authorization_callback,
            commands::auth::account_refresh_token,
            commands::auth::account_revoke_token,
            // 积分
            commands::credit::credit_get,
            commands::credit::credit_refresh_all,
            commands::credit::credit_history,
            commands::credit::credit_trend,
            commands::credit::credit_statistics,
            // 签到
            commands::checkin::checkin_get_status,
            commands::checkin::checkin_get_all_status,
            commands::checkin::checkin_prepare_batch,
            commands::checkin::checkin_execute,
            commands::checkin::checkin_confirm_manual,
            commands::checkin::checkin_history,
            commands::checkin::checkin_open_official,
            // 任务
            commands::task::task_create,
            commands::task::task_get,
            commands::task::task_list,
            commands::task::task_cancel,
            commands::task::task_retry,
            commands::schedule::scheduled_task_list,
            commands::schedule::scheduled_task_save,
            commands::schedule::scheduled_task_delete,
            commands::schedule::scheduled_task_toggle,
            commands::schedule::scheduled_task_run_now,
            commands::task::task_get_progress,
            commands::task::task_get_logs,
            // 日志
            commands::logs::log_list,
            commands::logs::log_get,
            commands::logs::log_clear,
            commands::logs::log_export,
            // 设置
            commands::setting::settings_get_all,
            commands::setting::settings_set,
            commands::setting::platform_credential_set,
            commands::setting::platform_credential_delete,
            commands::setting::database_backup,
            // 外观
            commands::image::image_read_as_data_url,
            // 更新检查
            commands::update::update_check,
            commands::update::update_download_and_install,
            commands::account::account_reorder,
            commands::account::account_set_widget_visible,
            commands::widget::tray_badge_toggle,
            commands::widget::tray_badge_status,
            commands::setting::autostart_get,
            commands::setting::autostart_set,
            commands::credit::credit_query_config_get,
            commands::credit::credit_query_config_set,
            // 数据目录
            commands::data::data_dir_path,
            commands::data::data_dir_open,
        ])
        .run(tauri::generate_context!())
        .expect("Agkehub 运行出错");
}
