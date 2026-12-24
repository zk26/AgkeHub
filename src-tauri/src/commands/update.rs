//! 更新检查：GitHub 官方源与 Gitee 镜像并发竞速，先响应成功的源胜出

use crate::error::{AgError, AgResult};
use crate::services::Services;
use serde::Deserialize;
use tauri::State;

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
struct GhRelease {
    tag_name: String,
    html_url: Option<String>,
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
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
    /// 胜出的更新源：github / gitee
    pub source: String,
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

/// 并发探测所有更新源（GitHub 官方 / ghfast 代理 / gh-proxy 代理 / Gitee 镜像），
/// 按优先级取首个成功源：Gitee（国内下载最快）> GitHub 官方 > 代理镜像。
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
    for prefer in ["gitee", "github", "ghfast", "ghproxy"] {
        if let Some((_, Ok(rel))) = results.iter().find(|(n, _)| *n == prefer) {
            return Ok((rel.clone(), prefer));
        }
    }
    Err(AgError::internal(
        "检查更新失败：GitHub、代理与 Gitee 镜像均无法访问（或各源均无 Release），请检查网络后重试",
    ))
}

/// 检查更新：双源竞速取最快响应，release_url 指向胜出源（Gitee 源国内下载更快）
#[tauri::command]
pub async fn update_check(
    state: State<'_, crate::state::AppState>,
) -> AgResult<crate::models::ApiResponse<UpdateCheckResult>> {
    let svc = &state.services;
    let (rel, source) = race_latest(svc).await?;
    let latest = parse_version(&rel.tag_name);
    let current = env!("CARGO_PKG_VERSION").to_string();
    let has_update = version_gt(&latest, &current);
    let release_url = rel.html_url.unwrap_or_else(|| match source {
        "gitee" => format!("https://gitee.com/{GITEE_REPO}/releases"),
        _ => format!("https://github.com/{DEFAULT_REPO}/releases"),
    });
    let result = UpdateCheckResult {
        current_version: current,
        latest_version: latest,
        has_update,
        release_url,
        release_notes: rel.body,
        source: source.to_string(),
    };
    Ok(crate::models::ApiResponse::ok(result))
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
