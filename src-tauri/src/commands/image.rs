//! 图片资源读取（外观设置：自定义背景图）

use crate::error::{AgError, AgResult};
use base64::Engine;
use std::path::Path;
use tauri::State;

const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

fn mime_for(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

/// 读取本地图片并返回 data URL（前端负责压缩后存储）
#[tauri::command]
pub fn image_read_as_data_url(
    _state: State<'_, crate::state::AppState>,
    path: String,
) -> AgResult<crate::models::ApiResponse<String>> {
    let p = Path::new(&path);
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .ok_or_else(|| AgError::validation("文件缺少扩展名"))?;
    let mime = mime_for(ext).ok_or_else(|| {
        AgError::validation("仅支持 jpg / png / webp / bmp / gif 图片")
    })?;
    let meta = std::fs::metadata(p).map_err(|e| {
        AgError::not_found(format!("无法读取文件：{e}"))
    })?;
    if meta.len() > MAX_IMAGE_BYTES {
        return Err(AgError::validation("图片超过 20MB，请选择较小的文件"));
    }
    let data = std::fs::read(p)
        .map_err(|e| AgError::internal(format!("读取图片失败：{e}")))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&data);
    Ok(crate::models::ApiResponse::ok(format!("data:{mime};base64,{b64}")))
}
