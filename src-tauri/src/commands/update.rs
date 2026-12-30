//! 更新检查：GitHub 官方源与 Gitee 镜像并发竞速，先响应成功的源胜出

use crate::error::{AgError, AgResult};
use crate::services::Services;
use serde::Deserialize;
use tauri::{Manager, State};

const DEFAULT_REPO: &str = "zk26/AgkeHub";
/// Gitee 镜像仓库（Release 由 GitHub Actions 自动同步，国内访问快）
const GITEE_REPO: &str = "ikee002/AgkeHub";
const CHECK_TIMEOUT_SECS: u64 = 8;

/// 更新源列表：GitHub 官方 + 常见 GitHub 代理 + Gitee 镜像，并发竞速先到先用
fn candidate_urls() -> Vec<(String, &'static str)> {
    let gh_api = format!("https://api.github.com/repos/{DEFAULT_REPO}/releases/latest");
    vec![
        (gh_api.clone(), "github"),
        // GitHub API 代理（国内常用加速前缀，直接前缀拼接）
        (format!("https://ghfast.top/{gh_api}"), "ghfast"),
        (format!("https://gh-proxy.com/{gh_api}"), "ghproxy"),
        // Gitee 镜像（国内直连最快）
        (
            format!("https://gitee.com/api/v5/repos/{GITEE_REPO}/releases/latest"),
            "gitee",
        ),
    ]
}

#[derive(Debug, Clone, Deserialize)]
struct GhAsset {
    name: Option<String>,
    browser_download_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: Option<String>,
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

/// 检查更新结果
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub release_notes: Option<String>,
    /// 胜出的更新源：github / ghfast / ghproxy / gitee
    pub source: String,
    /// 安装包资产直链（软件内更新用），无则 None
    pub asset_url: Option<String>,
}

fn parse_version(tag: &str) -> String {
    tag.trim().trim_start_matches(['v', 'V']).to_string()
}

fn version_gt(a: &str, b: &str) -> bool {
    let pa: Vec<u64> = a
        .split('.')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let pb: Vec<u64> = b
        .split('.')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x > y {
            return true;
        }
        if x < y {
            return false;
        }
    }
    false
}

/// 拉取单个源的最新 Release（8 秒超时，404 视为该源暂无发布）
async fn fetch_latest(svc: &Services, url: &str) -> AgResult<GhRelease> {
    let resp = svc
        .http
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(CHECK_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|e| AgError::internal(format!("无法连接更新服务器：{e}")))?;
    if resp.status() == 404 {
        return Err(AgError::not_found("该源暂无 Release"));
    }
    if !resp.status().is_success() {
        return Err(AgError::internal(format!(
            "更新服务器返回 {}",
            resp.status()
        )));
    }
    resp.json()
        .await
        .map_err(|e| AgError::internal(format!("解析 Release 信息失败：{e}")))
}

/// 该 Release 是否带可用的安装包资产（任一 *setup.exe）
fn has_installer_asset(rel: &GhRelease) -> bool {
    rel.assets
        .iter()
        .any(|a| a.name.as_deref().map(|n| n.contains("setup.exe")).unwrap_or(false))
}

/// 并发探测所有更新源（GitHub 官方 / ghfast 代理 / gh-proxy 代理 / Gitee 镜像），
/// 按优先级取首个「Release 存在且带安装包资产」的源：Gitee（国内下载最快）> GitHub 官方 > 代理镜像。
/// 源返回了 Release 但没有对应安装包文件（如镜像同步未完成）→ 跳过换下一个源；
/// 所有源都没资产时退回首个可访问源（仅提示前往下载页）。
async fn race_latest(
    svc: &std::sync::Arc<Services>,
) -> AgResult<(GhRelease, &'static str)> {
    let mut tasks = Vec::new();
    for (url, name) in candidate_urls() {
        let svc2 = svc.clone();
        tasks.push(tokio::spawn(async move {
            let r = fetch_latest(&svc2, &url).await;
            (name, r)
        }));
    }
    let mut results: Vec<(&'static str, AgResult<GhRelease>)> = Vec::new();
    for t in tasks {
        if let Ok((name, r)) = t.await {
            results.push((name, r));
        }
    }
    let mut fallback: Option<(GhRelease, &'static str)> = None;
    for prefer in ["gitee", "github", "ghfast", "ghproxy"] {
        if let Some((_, Ok(rel))) = results.iter().find(|(n, _)| *n == prefer) {
            if fallback.is_none() {
                fallback = Some((rel.clone(), prefer));
            }
            // 优先选带安装包资产的源；资产缺失（镜像同步滞后）自动换源
            if has_installer_asset(rel) {
                return Ok((rel.clone(), prefer));
            }
        }
    }
    if let Some((rel, name)) = fallback {
        return Ok((rel, name));
    }
    Err(AgError::internal(
        "检查更新失败：GitHub、代理与 Gitee 镜像均无法访问（或各源均无 Release），请检查网络后重试",
    ))
}

/// 检查更新：双源竞速取最快响应，release_url 指向胜出源（Gitee 源国内下载更快）
/// 检查更新核心逻辑（多源竞速），命令与软件内更新共用
pub async fn update_check_inner(
    svc: &std::sync::Arc<Services>,
) -> AgResult<UpdateCheckResult> {
    let (rel, source) = race_latest(svc).await?;
    let latest = parse_version(&rel.tag_name);
    let current = env!("CARGO_PKG_VERSION").to_string();
    let has_update = version_gt(&latest, &current);
    let release_url = rel.html_url.unwrap_or_else(|| match source {
        "gitee" => format!("https://gitee.com/{GITEE_REPO}/releases"),
        _ => format!("https://github.com/{DEFAULT_REPO}/releases"),
    });
    // 安装包资产直链：优先 x64-setup.exe，其次任意 setup.exe
    let asset_url = rel
        .assets
        .iter()
        .find(|a| {
            a.name
                .as_deref()
                .map(|n| n.contains("x64-setup.exe"))
                .unwrap_or(false)
        })
        .or_else(|| {
            rel.assets
                .iter()
                .find(|a| a.name.as_deref().map(|n| n.contains("setup.exe")).unwrap_or(false))
        })
        .and_then(|a| a.browser_download_url.clone());
    let result = UpdateCheckResult {
        current_version: current,
        latest_version: latest,
        has_update,
        release_url,
        release_notes: rel.body,
        source: source.to_string(),
        asset_url,
    };
    Ok(result)
}

/// 检查更新：多源竞速取最快响应，release_url 指向胜出源（Gitee 源国内下载更快）
#[tauri::command]
pub async fn update_check(
    state: State<'_, crate::state::AppState>,
) -> AgResult<crate::models::ApiResponse<UpdateCheckResult>> {
    Ok(crate::models::ApiResponse::ok(
        update_check_inner(&state.services).await?,
    ))
}

/// 软件内更新：下载安装包到临时目录（进度经 update://progress 事件推送），
/// 完成后启动 NSIS 安装向导（可见界面），用户确认完成更新。
#[tauri::command]
pub async fn update_download_and_install(
    state: State<'_, crate::state::AppState>,
    app: tauri::AppHandle,
) -> AgResult<crate::models::ApiResponse<String>> {
    use tauri::Emitter;
    let svc = &state.services;
    let result = update_check_inner(svc).await?;
    let asset_url = result.asset_url.ok_or_else(|| {
        AgError::not_found("该 Release 未提供安装包资产，请前往下载页手动安装")
    })?;
    let dest = std::env::temp_dir().join(format!(
        "agkehub-{}-setup.exe",
        result.latest_version.replace('.', "-")
    ));

    let resp = svc
        .http
        .get(&asset_url)
        .timeout(std::time::Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| AgError::internal(format!("下载安装包失败：{e}")))?;
    if !resp.status().is_success() {
        return Err(AgError::internal(format!(
            "下载安装包失败：服务器返回 {}",
            resp.status()
        )));
    }
    let total = resp.content_length().unwrap_or(0);
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::File::create(&dest)
        .await
        .map_err(|e| AgError::internal(format!("创建临时文件失败：{e}")))?;
    let mut downloaded: u64 = 0;
    let mut stream = resp;
    while let Some(chunk) = stream
        .chunk()
        .await
        .map_err(|e| AgError::internal(format!("下载中断：{e}")))?
    {
        file.write_all(&chunk)
            .await
            .map_err(|e| AgError::internal(format!("写入临时文件失败：{e}")))?;
        downloaded += chunk.len() as u64;
        let percent = if total > 0 { downloaded * 100 / total } else { 0 };
        let _ = app.emit(
            "update://progress",
            serde_json::json!({ "downloaded": downloaded, "total": total, "percent": percent }),
        );
    }
    file.flush()
        .await
        .map_err(|e| AgError::internal(format!("保存临时文件失败：{e}")))?;
    let _ = app.emit(
        "update://progress",
        serde_json::json!({ "downloaded": downloaded, "total": total, "percent": 100 }),
    );

    // 启动可见的安装向导（不带 /S，用户能看到安装进度与结果），启动后退出本应用；
    // installer.nsh 的 PREINSTALL 钩子会结束残留的旧实例
    let dest_path = dest.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let _ = std::process::Command::new(&dest_path).spawn();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if let Some(h) = app.get_webview_window("main") {
            let _ = h.close();
        }
        app.exit(0);
    });
    Ok(crate::models::ApiResponse::ok(format!(
        "安装向导已启动，请按提示完成更新（安装包：{}）",
        dest.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_version() {
        assert_eq!(parse_version("v2.1.0"), "2.1.0");
        assert_eq!(parse_version("V3.0"), "3.0");
        assert_eq!(parse_version("2.0.0"), "2.0.0");
    }

    #[test]
    fn test_version_gt() {
        assert!(version_gt("2.1.0", "2.0.0"));
        assert!(version_gt("2.0", "2.0.0") == false);
        assert!(version_gt("3.0.0", "2.9.9"));
        assert!(!version_gt("2.0.0", "2.0.0"));
        assert!(!version_gt("2.0", "2.0.0"));
        assert!(version_gt("2.0.1", "2.0.0"));
    }
}
