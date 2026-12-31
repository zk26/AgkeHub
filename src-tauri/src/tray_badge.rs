//! 余额气泡 + 悬停详情面板（原生 Win32，无 WebView）
//!
//! - 气泡：胶囊小窗悬浮在任务栏上方，圆环 = 当前账号额度百分比
//! - 详情：仅鼠标悬停时显示，离开自动隐藏；支持拖动气泡自定义位置
//! - 活跃账号识别：按配置间隔强制刷新一轮积分，对比最近两次快照

use crate::error::{AgError, AgResult};
use crate::models::AccountFilter;
use crate::state::AppState;
use crate::widget_native::{
    clamp_to_work_area, decode_bg_png, decode_logo, logo_key, make_font, platform_logos,
    round_fill, scale, text, LogoBitmap, WidgetTheme, WHITE,
};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWM_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, Ellipse, EndPaint, GetDC, GetDIBits, InvalidateRect, ReleaseDC,
    SelectObject, SetBkMode, AlphaBlend, AC_SRC_OVER, AC_SRC_ALPHA, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, BI_RGB, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, HDC, HFONT, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassW, SendMessageW, SetCursor, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    GWLP_USERDATA, HWND_NOTOPMOST, HWND_TOPMOST, HTCAPTION, IDC_ARROW, IDC_HAND, LWA_ALPHA,
    SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOW,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_PAINT, WM_SETCURSOR, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

static BADGE_HWND: AtomicIsize = AtomicIsize::new(0);
static PANEL_HWND: AtomicIsize = AtomicIsize::new(0);
static REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

const TIMER_RELOAD: usize = 1; // 30s 读 DB 快照
const TIMER_REFRESH: usize = 2; // 60s tick：距上次刷新超过配置间隔（badge.refresh_secs）才强制刷新
const TIMER_HIDE_PANEL: usize = 3; // 悬停离开延迟
const WM_BADGE_RELOAD: u32 = WM_APP + 11;
const WM_BADGE_APPEARANCE: u32 = WM_APP + 12;
const APP_ICON_PNG: &[u8] = include_bytes!("../icons/32x32.png");

const ENABLE_KEY: &str = "tray_badge.enabled";
const ACTIVE_KEY: &str = "tray_badge.active_account";
const REFRESHED_KEY: &str = "tray_badge.last_refresh";
/// 上次强制刷新的 unix 时间戳（间隔判断用）
const REFRESHED_AT_KEY: &str = "tray_badge.last_refresh_at";
/// 面板账号列表可见行数（超出部分滚轮滚动）
const PANEL_LIST_MAX_ROWS: usize = 4;
const POSITION_KEY: &str = "bubble.position";
const BG_IMAGE_KEY: &str = "bubble.bg_image";
const OPACITY_KEY: &str = "bubble.opacity";

const BADGE_W: i32 = 148;
/// 默认高度 42 = 旧版 34 的 1.25 倍（可用 bubble.height / bubble.width 调整）
const BADGE_H: i32 = 42;
const PANEL_W: i32 = 430;
const PANEL_H: i32 = 560;

// 面板固定深色玻璃配色（图三）
fn dark_theme() -> WidgetTheme {
    WidgetTheme {
        bg: COLORREF(0x1C1420),     // 深蓝紫底（BBGGRR）
        panel: COLORREF(0x2A1F33),
        accent: COLORREF(0xD07FFF), // 紫
        text: WHITE,
        sub: COLORREF(0x98A0B0),
        border: COLORREF(0x3C3248),
        btn: COLORREF(0x3A2E48),
        light: false,
    }
}

/// 主题 + 用户自定义字体色覆盖（派生次要色）。跟随模式用 widget 主题调色板，否则固定深色玻璃
fn themed(st: &BadgeState) -> WidgetTheme {
    let mut th = if st.theme_follow {
        crate::widget_native::theme_palette(&st.theme_id)
    } else {
        dark_theme()
    };
    if let Some(c) = st.text_override {
        let (r, g, b) = (c.0 & 0xFF, (c.0 >> 8) & 0xFF, (c.0 >> 16) & 0xFF);
        let dark = |x: u32| (x * 55 / 100) as u32;
        th.text = c;
        th.sub = COLORREF((dark(b) << 16) | (dark(g) << 8) | dark(r));
    }
    th
}

/// 面板细节配色：跟随主题时从调色板派生；深色玻璃模式固定值；
/// 设了自定义背景图时从字体色派生（固定黄色百分比/深色轨道在浅色背景上不可读）
/// （返回：圆环底环 / 百分比与进度条 / 进度条轨道 / 活跃行底色 / 非活跃状态点）
fn panel_detail_colors(st: &BadgeState, th: &WidgetTheme) -> (COLORREF, COLORREF, COLORREF, COLORREF, COLORREF) {
    if st.theme_follow {
        (
            th.border,
            th.accent,
            th.border,
            th.panel,
            th.sub,
        )
    } else if st.bg.is_some() {
        (
            th.sub,
            th.accent,
            th.sub,
            crate::widget_native::card_base(th, st.card_color),
            th.sub,
        )
    } else {
        (
            COLORREF(0x2E2838),
            CYAN,
            COLORREF(0x3A3448),
            COLORREF(0x403052),
            COLORREF(0x555060),
        )
    }
}

/// 卡片填充基色（不预混，供 round_fill_alpha 用）：自定义颜色，默认主题面板色
fn badge_card_base(th: &WidgetTheme, st: &BadgeState) -> COLORREF {
    crate::widget_native::card_base(th, st.card_color)
}

/// 面板进度条青色（图三）
const CYAN: COLORREF = COLORREF(0x30D8F0);

/// 账号行数据
struct BadgeRow {
    id: String,
    name: String,
    platform_id: String,
    available: Option<f64>,
    total: Option<f64>,
    unit: String,
    /// 今日签到：true=已签，false=未签/未知，None=平台不支持
    checked: Option<bool>,
}

struct BadgeState {
    app: AppHandle,
    svc: Arc<crate::services::Services>,
    dpi: u32,
    font_big: HFONT,
    font_title: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    logo: Option<LogoBitmap>,
    bg: Option<LogoBitmap>,
    bg_fingerprint: u64,
    /// 数据指纹：reload 后未变化则跳过重绘（常驻窗口资源占用极低）
    data_fp: u64,
    alpha: u8,
    rows: Vec<BadgeRow>,
    active_id: String,
    updated: String,
    hover: bool,
    /// 面板内悬停的账号行（命中区）
    row_rects: Vec<(String, RECT)>,
    btn_refresh: RECT,
    btn_detail: RECT,
    btn_sort: RECT,
    busy: bool,
    /// 面板账号列表滚动偏移（行数）
    list_scroll: usize,
    /// 字体色覆盖（bubble.text_color）与卡片颜色/不透明度（bubble.card_*）
    text_override: Option<COLORREF>,
    card_color: Option<COLORREF>,
    card_alpha: u8,
    /// 气泡配色跟随应用主题（bubble.theme_follow = "1"），关闭时固定深色玻璃
    theme_follow: bool,
    /// 当前主题 id（跟随模式取 theme_palette 调色板）
    theme_id: String,
    /// 背景图主色（图二：百分比徽章底色 = 窗口内取色最多的颜色，文字用其互补色）
    dominant: Option<COLORREF>,
}

impl Drop for BadgeState {
    fn drop(&mut self) {
        unsafe {
            for f in [&self.font_big, &self.font_title, &self.font_body, &self.font_small] {
                let _ = DeleteObject((*f).into());
            }
        }
    }
}

impl BadgeState {
    unsafe fn rebuild_fonts(&mut self) {
        self.font_big = make_font(self.dpi, 24, true);
        self.font_title = make_font(self.dpi, 14, true);
        self.font_body = make_font(self.dpi, 12, false);
        self.font_small = make_font(self.dpi, 11, false);
    }
}

/// 从 DB 单查询快照加载账号 + 余额；同时做活跃账号对比检测。
/// 只在气泡/面板重载时运行，避免逐账号查询阻塞窗口消息循环。
/// 返回数据指纹是否变化——未变化时调用方跳过重绘（常驻窗口资源占用极低）。
fn reload(st: &mut BadgeState) -> bool {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let accounts = st.svc.db.badge_accounts(&today).unwrap_or_default();
    let mut rows = Vec::with_capacity(accounts.len());
    let mut deltas: Vec<(String, f64)> = Vec::new();
    for a in accounts {
        if let (Some(n), Some(p)) = (a.latest, a.previous) {
            deltas.push((a.id.clone(), (n - p).abs()));
        }
        rows.push(BadgeRow {
            id: a.id,
            name: a.name,
            platform_id: a.platform_id,
            available: a.available,
            total: a.total,
            unit: a.unit,
            checked: a.checked,
        });
    }
    // 面板排序（panel.sort）：asc/desc 按余额数值，custom 保持账户管理顺序
    let sort_mode = st
        .svc
        .db
        .get_setting(crate::services::SET_PANEL_SORT)
        .unwrap_or_default();
    crate::services::sort_by_value(&mut rows, &sort_mode, |r| r.available.unwrap_or(0.0));
    // 变化最大者 → 活跃账号（>0.01 才算有变化）
    deltas.sort_by(|x, y| y.1.total_cmp(&x.1));
    if let Some((id, d)) = deltas.first() {
        if *d > 0.01 {
            let _ = st.svc.db.set_setting(ACTIVE_KEY, id);
        }
    }
    let active = st
        .svc
        .db
        .get_setting(ACTIVE_KEY)
        .filter(|id| rows.iter().any(|r| r.id == *id))
        .or_else(|| rows.first().map(|r| r.id.clone()))
        .unwrap_or_default();
    let updated = st
        .svc
        .db
        .get_setting(REFRESHED_KEY)
        .unwrap_or_else(|| "--:--".to_string());
    // 数据指纹（行数据 + 活跃账号 + 刷新时间），未变则跳过 GDI 重绘
    let mut sig = String::with_capacity(256);
    sig.push_str(&active);
    sig.push('|');
    sig.push_str(&updated);
    for r in &rows {
        sig.push('|');
        sig.push_str(&r.id);
        sig.push(',');
        sig.push_str(&r.name);
        sig.push(',');
        sig.push_str(&r.platform_id);
        sig.push(',');
        sig.push_str(&r.available.map(|v| v.to_bits().to_string()).unwrap_or_default());
        sig.push(',');
        sig.push_str(&r.total.map(|v| v.to_bits().to_string()).unwrap_or_default());
        sig.push(',');
        sig.push_str(&r.unit);
        sig.push(',');
        sig.push_str(match r.checked {
            Some(true) => "1",
            Some(false) => "0",
            None => "-",
        });
    }
    let fp = fingerprint(&sig);
    let changed = fp != st.data_fp;
    st.data_fp = fp;
    st.active_id = active;
    st.rows = rows;
    st.updated = updated;
    changed
}

pub(crate) fn fingerprint(s: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 外观与位置只在启动或用户修改设置时加载，背景图按指纹缓存，避免每次重绘重复解码。
unsafe fn reload_appearance(st: &mut BadgeState, badge: HWND, panel: HWND) {
    let bg_setting = st.svc.db.get_setting(BG_IMAGE_KEY).unwrap_or_default();
    let fp = fingerprint(&bg_setting);
    if fp != st.bg_fingerprint {
        st.bg_fingerprint = fp;
        st.bg = if bg_setting.trim().is_empty() {
            None
        } else {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(bg_setting.trim())
                .ok()
                .and_then(|bytes| decode_bg_png(&bytes))
        };
        // 背景图主色（百分比徽章底色）随背景图变化重算一次
        st.dominant = st.bg.as_ref().and_then(|bmp| {
            let sdc = GetDC(None);
            let d = dominant_bg_color(sdc, bmp);
            ReleaseDC(None, sdc);
            d
        });
    }
    st.alpha = st
        .svc
        .db
        .get_setting(OPACITY_KEY)
        .and_then(|s| s.parse::<u8>().ok())
        .map(|n| n.clamp(60, 255))
        .unwrap_or(255);
    // 字体色与卡片样式（背景图编辑器设置）
    st.text_override = st
        .svc
        .db
        .get_setting("bubble.text_color")
        .and_then(|s| crate::widget_native::parse_color_ref(&s));
    st.card_color = st
        .svc
        .db
        .get_setting("bubble.card_color")
        .and_then(|s| crate::widget_native::parse_color_ref(&s));
    st.card_alpha = st
        .svc
        .db
        .get_setting("bubble.card_alpha")
        .and_then(|s| s.parse().ok())
        .map(|n: u8| n.clamp(0, 255))
        .unwrap_or(255);
    // 气泡配色跟随应用主题（关闭 = 固定深色玻璃）
    st.theme_follow = st
        .svc
        .db
        .get_setting("bubble.theme_follow")
        .map(|v| v == "1")
        .unwrap_or(false);
    st.theme_id = st
        .svc
        .db
        .get_setting("widget.theme")
        .unwrap_or_else(|| "deep".to_string());
    let _ = SetLayeredWindowAttributes(badge, COLORREF(0), st.alpha, LWA_ALPHA);
    let _ = SetLayeredWindowAttributes(panel, COLORREF(0), st.alpha, LWA_ALPHA);

    // 尺寸：bubble.width / bubble.height（默认高 42 = 旧版 34 的 1.25 倍）
    let bw: i32 = st
        .svc
        .db
        .get_setting("bubble.width")
        .and_then(|s| s.parse().ok())
        .map(|n: i32| n.clamp(100, 400))
        .unwrap_or(BADGE_W);
    let bh: i32 = st
        .svc
        .db
        .get_setting("bubble.height")
        .and_then(|s| s.parse().ok())
        .map(|n: i32| n.clamp(28, 120))
        .unwrap_or(BADGE_H);
    let _ = SetWindowPos(
        badge,
        None,
        0,
        0,
        scale(bw, st.dpi),
        scale(bh, st.dpi),
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    // 置顶偏好：bubble.topmost（默认置顶）
    let topmost = st
        .svc
        .db
        .get_setting("bubble.topmost")
        .map(|s| s != "0")
        .unwrap_or(true);
    let flag = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    let _ = SetWindowPos(
        badge,
        Some(flag),
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
    );

    // 自定义位置；留空 = 默认任务栏右上角（工作区底部上方，避开时钟）
    let mut br = RECT::default();
    let _ = GetWindowRect(badge, &mut br);
    let w = br.right - br.left;
    let h = br.bottom - br.top;
    let pos = st.svc.db.get_setting(POSITION_KEY).unwrap_or_default();
    let (x, y) = if let Some((x, y)) = pos.split_once(',').and_then(|(a, b)| {
        Some((a.trim().parse::<i32>().ok()?, b.trim().parse::<i32>().ok()?))
    }) {
        clamp_to_work_area(x, y, w, h)
    } else {
        default_badge_pos(w, h)
    };
    let _ = SetWindowPos(
        badge,
        Some(HWND_TOPMOST),
        x,
        y,
        0,
        0,
        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
    );
}

unsafe fn default_badge_pos(w: i32, h: i32) -> (i32, i32) {
    let mut wa = RECT::default();
    let _ = SystemParametersInfoW(
        SPI_GETWORKAREA,
        0,
        Some(&mut wa as *mut RECT as *mut _),
        Default::default(),
    );
    clamp_to_work_area(wa.right - w - 8, wa.bottom - h - 8, w, h)
}

unsafe fn position_panel(badge: HWND, panel: HWND) {
    let mut br = RECT::default();
    let mut pr = RECT::default();
    if GetWindowRect(badge, &mut br).is_err() || GetWindowRect(panel, &mut pr).is_err() {
        return;
    }
    let pw = pr.right - pr.left;
    let ph = pr.bottom - pr.top;
    let bw = br.right - br.left;
    let x = br.left + bw - pw;
    let y = br.top - ph - 8;
    let (x, y) = clamp_to_work_area(x, y, pw, ph);
    let _ = SetWindowPos(
        panel,
        Some(HWND_TOPMOST),
        x,
        y,
        0,
        0,
        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
    );
}

unsafe fn paint_background(hdc: HDC, st: &BadgeState, w: i32, h: i32) {
    let full = RECT { left: 0, top: 0, right: w, bottom: h };
    let th = dark_theme();
    crate::widget_native::fill(hdc, &full, th.bg);
    if let Some(bg) = &st.bg {
        // 等比覆盖居中（object-fit: cover），与背景编辑器预览取景一致，不拉伸变形。
        // 遮罩已由编辑器烘焙进图片（所见即所得），此处不再叠运行时遮罩
        let bg_dc = CreateCompatibleDC(Some(hdc));
        let old_bg = SelectObject(bg_dc, bg.hbmp.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let (bw, bh) = (bg.w.max(1) as f64, bg.h.max(1) as f64);
        let s = (w as f64 / bw).max(h as f64 / bh);
        let dw = (bw * s).round() as i32;
        let dh = (bh * s).round() as i32;
        let _ = AlphaBlend(
            hdc,
            (w - dw) / 2,
            (h - dh) / 2,
            dw,
            dh,
            bg_dc,
            0,
            0,
            bg.w,
            bg.h,
            blend,
        );
        SelectObject(bg_dc, old_bg);
        let _ = DeleteDC(bg_dc);
    }
}

fn active_row<'a>(st: &'a BadgeState) -> Option<&'a BadgeRow> {
    st.rows.iter().find(|r| r.id == st.active_id)
}

fn percent_of(r: &BadgeRow) -> i64 {
    match (r.available, r.total) {
        (Some(a), Some(t)) if t > 0.0 => ((a / t).clamp(0.0, 1.0) * 100.0).round() as i64,
        _ => 0,
    }
}

fn balance_text(r: &BadgeRow) -> String {
    let v = r.available.unwrap_or(0.0);
    let s = if v.abs() >= 10000.0 {
        format!("{:.1}k", v / 1000.0)
    } else if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{:.2}", v)
    };
    match r.unit.as_str() {
        "CNY" => format!("¥{s}"),
        "USD" => format!("${s}"),
        _ => s,
    }
}

// ============ 开关与通知 ============

pub fn badge_enabled() -> bool {
    // 由调用方持有 svc 时直接读 DB；这里提供 static 快速判断
    BADGE_HWND.load(Ordering::Relaxed) != 0
}

/// 设置页开关：切换余额气泡
pub fn toggle_badge_impl(app: &AppHandle) -> AgResult<String> {
    let hwnd = BADGE_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(800);
        while BADGE_HWND.load(Ordering::Relaxed) != 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        return Ok("余额气泡已关闭".to_string());
    }
    let svc = {
        let st = app.state::<AppState>();
        st.services.clone()
    };
    let handle = app.clone();
    std::thread::Builder::new()
        .name("agkehub-badge".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                badge_thread(handle, svc)
            }));
            if let Err(e) = result {
                badge_log(&format!("徽章线程 panic：{}", panic_msg(&e)));
            }
        })
        .map_err(|e| AgError::internal(format!("启动余额气泡失败：{e}")))?;
    Ok("余额气泡已开启".to_string())
}

/// 设置变化（活跃账号切换等）后通知徽章重读
pub fn notify_badge_reload() {
    let hwnd = BADGE_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_BADGE_RELOAD,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// 外观/位置设置变化：通知气泡重载（后台解码缓存由窗口线程处理）
pub fn notify_badge_appearance() {
    let hwnd = BADGE_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_BADGE_APPEARANCE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

// ============ 诊断日志（TEMP/agkehub-badge.log） ============

pub(crate) fn badge_log(msg: &str) {
    // 正常release不写诊断文件，避免高频重载时磁盘IO卡住窗口线程
    if !cfg!(debug_assertions) && std::env::var_os("AGKEHUB_BADGE_LOG").is_none() {
        return;
    }
    let line = format!(
        "[{}] {}\n",
        chrono::Local::now().format("%m-%d %H:%M:%S"),
        msg
    );
    let path = std::env::temp_dir().join("agkehub-badge.log");
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
    eprintln!("[badge] {msg}");
}

fn panic_msg(e: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = e.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = e.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// 窗口过程安全包裹：panic 不得跨 FFI 边界（否则整个进程 abort = 闪退）
pub(crate) fn guard<F>(_hwnd: HWND, msg: u32, f: F) -> LRESULT
where
    F: FnOnce() -> LRESULT,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(e) => {
            badge_log(&format!("窗口过程 panic（msg={msg}）：{}", panic_msg(&e)));
            LRESULT(0)
        }
    }
}

// ============ 窗口线程 ============

unsafe fn badge_thread(app: AppHandle, svc: Arc<crate::services::Services>) {
    let Ok(hinstance) = GetModuleHandleW(None) else { return };
    let hinstance = hinstance.into();

    let badge_class = HSTRING::from("AgkeHubBadgeClass");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(badge_wndproc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(badge_class.as_ptr()),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    };
    // 类已存在（关闭后快速重开）时返回 0，复用已注册类
    let _ = RegisterClassW(&wc);
    let panel_class = HSTRING::from("AgkeHubBadgePanelClass");
    let wc2 = WNDCLASSW {
        lpfnWndProc: Some(panel_wndproc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(panel_class.as_ptr()),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    };
    let _ = RegisterClassW(&wc2);

    let state = Box::new(BadgeState {
        app: app.clone(),
        svc,
        dpi: 96,
        font_big: make_font(96, 24, true),
        font_title: make_font(96, 14, true),
        font_body: make_font(96, 12, false),
        font_small: make_font(96, 11, false),
        logo: decode_logo(),
        bg: None,
        bg_fingerprint: 0,
        data_fp: 0,
        alpha: 255,
        rows: Vec::new(),
        active_id: String::new(),
        updated: "--:--".into(),
        hover: false,
        row_rects: Vec::new(),
        btn_refresh: Default::default(),
        btn_detail: Default::default(),
        btn_sort: Default::default(),
        busy: false,
        list_scroll: 0,
        text_override: None,
        card_color: None,
        card_alpha: 255,
        theme_follow: false,
        theme_id: "deep".to_string(),
        dominant: None,
    });

    // 默认位置：主屏工作区底部上方，避开任务栏与时钟
    let w0 = scale(BADGE_W, 96);
    let h0 = scale(BADGE_H, 96);
    let (x, y) = default_badge_pos(w0, h0);

    let title = HSTRING::from("AgkeHub 余额气泡");
    let hwnd = match CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        PCWSTR(badge_class.as_ptr()),
        PCWSTR(title.as_ptr()),
        WS_POPUP,
        x,
        y,
        w0,
        h0,
        None,
        None,
        Some(hinstance),
        None,
    ) {
        Ok(h) => h,
        Err(_) => return,
    };
    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &DWMWCP_ROUND as *const _ as *const _,
        std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
    );
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);

    // 悬停详情面板（先隐藏）
    let pw = scale(PANEL_W, 96);
    let ph = scale(PANEL_H, 96);
    let px = x + w0 - pw;
    let py = y - ph - 8;
    let panel_title = HSTRING::from("AgkeHub 余额气泡");
    let panel = match CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        PCWSTR(panel_class.as_ptr()),
        PCWSTR(panel_title.as_ptr()),
        WS_POPUP,
        px.max(4),
        py.max(4),
        pw,
        ph,
        None,
        None,
        Some(hinstance),
        None,
    ) {
        Ok(h) => h,
        Err(_) => return,
    };
    let _ = SetLayeredWindowAttributes(panel, COLORREF(0), 246, LWA_ALPHA);
    let _ = DwmSetWindowAttribute(
        panel,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &DWMWCP_ROUND as *const _ as *const _,
        std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
    );
    // 面板共享同一份 state
    let st_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    SetWindowLongPtrW(panel, GWLP_USERDATA, st_ptr);
    PANEL_HWND.store(panel.0 as isize, Ordering::Relaxed);
    // 面板默认隐藏，只有悬停气泡时才显示
    let _ = ShowWindow(panel, SW_HIDE);

    // 先加载外观与快照再显示，避免首帧空数据
    if st_ptr != 0 {
        let st = &mut *(st_ptr as *mut BadgeState);
        reload_appearance(st, hwnd, panel);
        reload(st);
    }
    position_panel(hwnd, panel);

    let _ = SetTimer(Some(hwnd), TIMER_RELOAD, 30_000, None);
    let _ = SetTimer(Some(hwnd), TIMER_REFRESH, 60_000, None);
    let _ = ShowWindow(hwnd, SW_SHOW);
    BADGE_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
    badge_log("徽章窗口创建完成");
    // 首次立即刷新一轮积分（徽章刚开启，保证数据新鲜 + 确定活跃账号）
    spawn_refresh(app.clone(), hwnd.0 as isize);

    badge_log("进入消息循环");
    let mut msg = Default::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    BADGE_HWND.store(0, Ordering::Relaxed);
    PANEL_HWND.store(0, Ordering::Relaxed);
}

/// 强制刷新一轮积分（复用批量链路），完成后通知重载；同时记录刷新时间。
/// 返回是否实际启动（已有刷新在途时返回 false，调用方勿置 busy）
unsafe fn spawn_refresh(app: AppHandle, badge_hwnd: isize) -> bool {
    if REFRESH_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return false;
    }
    tauri::async_runtime::spawn(async move {
        badge_log("积分刷新开始");
        let st = app.state::<AppState>();
        let svc = st.services.clone();
        let mut filter = AccountFilter::default();
        filter.enabled = Some(true);
        let accounts = svc.db.list_accounts(&filter).unwrap_or_default();
        let _ = crate::commands::credit::run_batch_refresh(&svc, &st.registry, accounts, None).await;
        badge_log("积分刷新完成");
        let now = chrono::Local::now();
        let _ = svc.db.set_setting(REFRESHED_KEY, &now.format("%H:%M:%S").to_string());
        let _ = svc.db.set_setting(REFRESHED_AT_KEY, &now.timestamp().to_string());
        drop(st);
        let _ = PostMessageW(
            Some(HWND(badge_hwnd as *mut _)),
            WM_BADGE_RELOAD,
            WPARAM(0),
            LPARAM(0),
        );
        REFRESH_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
    true
}

// ============ 徽章窗口过程 ============

unsafe extern "system" fn badge_wndproc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    // panic 不得跨 FFI 边界（会 abort 整个进程 = 闪退），统一 guard 包裹
    guard(hwnd, msg, || unsafe { badge_wndproc_inner(hwnd, msg, wp, lp) })
}

unsafe fn badge_wndproc_inner(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BadgeState;
    match msg {
        WM_PAINT => {
            if !ptr.is_null() {
                paint_badge(hwnd, &mut *ptr);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(0),
        WM_MOUSEMOVE => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                if !st.hover {
                    st.hover = true;
                    let panel = PANEL_HWND.load(Ordering::Relaxed);
                    if panel != 0 {
                        let panel = HWND(panel as *mut _);
                        reload(st);
                        position_panel(hwnd, panel);
                        let _ = InvalidateRect(Some(panel), None, false);
                        let _ = ShowWindow(panel, SW_SHOW);
                        let _ = SetWindowPos(
                            panel,
                            Some(HWND_TOPMOST),
                            0, 0, 0, 0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                }
                track_leave(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if !ptr.is_null() {
                (*ptr).hover = false;
                let _ = SetTimer(Some(hwnd), TIMER_HIDE_PANEL, 180, None);
            }
            LRESULT(0)
        }
        WM_TIMER => match wp.0 {
            t if t == TIMER_RELOAD as usize => {
                if !ptr.is_null() {
                    // 数据指纹未变则跳过重绘：30s tick 只做微秒级 DB 读，GDI 重绘归零
                    if reload(&mut *ptr) {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                LRESULT(0)
            }
            t if t == TIMER_REFRESH as usize => {
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    // 距上次强制刷新超过配置间隔（默认 300s，范围 60-3600）才刷新一轮
                    let interval = st
                        .svc
                        .db
                        .get_setting("badge.refresh_secs")
                        .and_then(|s| s.parse::<u64>().ok())
                        .map(|n| n.clamp(60, 3600))
                        .unwrap_or(300);
                    let last: Option<i64> = st
                        .svc
                        .db
                        .get_setting(REFRESHED_AT_KEY)
                        .and_then(|s| s.parse().ok());
                    let now_ts = chrono::Utc::now().timestamp();
                    let due = match last {
                        Some(t) => now_ts - t >= interval as i64,
                        None => true,
                    };
                    if due {
                        spawn_refresh(st.app.clone(), hwnd.0 as isize);
                    }
                }
                LRESULT(0)
            }
            t if t == TIMER_HIDE_PANEL as usize => {
                let _ = KillTimer(Some(hwnd), TIMER_HIDE_PANEL);
                let panel = PANEL_HWND.load(Ordering::Relaxed);
                if panel != 0 {
                    let panel = HWND(panel as *mut _);
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let inside = |target: HWND| {
                        let mut r = RECT::default();
                        windows::Win32::UI::WindowsAndMessaging::GetWindowRect(target, &mut r).is_ok()
                            && pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
                    };
                    if !inside(hwnd) && !inside(panel) {
                        let _ = ShowWindow(panel, SW_HIDE);
                        if !ptr.is_null() {
                            (*ptr).hover = false;
                        }
                    }
                }
                LRESULT(0)
            }
            _ => LRESULT(0),
        },
        WM_BADGE_RELOAD => {
            if !ptr.is_null() {
                // 刷新完成：复位按钮忙态
                (*ptr).busy = false;
                reload(&mut *ptr);
                let _ = InvalidateRect(Some(hwnd), None, false);
                let panel = PANEL_HWND.load(Ordering::Relaxed);
                if panel != 0 {
                    let _ = InvalidateRect(Some(HWND(panel as *mut _)), None, false);
                }
            }
            LRESULT(0)
        }
        WM_BADGE_APPEARANCE => {
            if !ptr.is_null() {
                let panel = PANEL_HWND.load(Ordering::Relaxed);
                let panel = if panel == 0 { hwnd } else { HWND(panel as *mut _) };
                reload_appearance(&mut *ptr, hwnd, panel);
                reload(&mut *ptr);
                let _ = InvalidateRect(Some(hwnd), None, false);
                if panel != hwnd {
                    let _ = InvalidateRect(Some(panel), None, false);
                    position_panel(hwnd, panel);
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            SetCursor(Some(LoadCursorW(None, IDC_HAND).unwrap_or_default()));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            // 拖动气泡自定义位置；面板在拖动时隐藏，避免遮挡
            let panel = PANEL_HWND.load(Ordering::Relaxed);
            if panel != 0 {
                let _ = ShowWindow(HWND(panel as *mut _), SW_HIDE);
            }
            if !ptr.is_null() {
                (*ptr).hover = false;
            }
            let _ = ReleaseCapture();
            let _ = SendMessageW(
                hwnd,
                WM_NCLBUTTONDOWN,
                Some(WPARAM(HTCAPTION as usize)),
                Some(LPARAM(0)),
            );
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_ok() {
                let w = r.right - r.left;
                let h = r.bottom - r.top;
                let (x, y) = clamp_to_work_area(r.left, r.top, w, h);
                if x != r.left || y != r.top {
                    let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    let _ = st.svc.db.set_setting(POSITION_KEY, &format!("{x},{y}"));
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let panel = PANEL_HWND.load(Ordering::Relaxed);
            if panel != 0 {
                let _ = DestroyWindow(HWND(panel as *mut _));
            }
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn track_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = TrackMouseEvent(&mut tme);
}

// ============ 面板窗口过程 ============

unsafe extern "system" fn panel_wndproc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    guard(hwnd, msg, || unsafe { panel_wndproc_inner(hwnd, msg, wp, lp) })
}

unsafe fn panel_wndproc_inner(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BadgeState;
    match msg {
        WM_PAINT => {
            if !ptr.is_null() {
                paint_panel(hwnd, &mut *ptr);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(0),
        WM_MOUSEMOVE => {
            if !ptr.is_null() {
                // 鼠标进入面板：取消徽章上的隐藏计时
                let badge = BADGE_HWND.load(Ordering::Relaxed);
                if badge != 0 {
                    let _ = KillTimer(Some(HWND(badge as *mut _)), TIMER_HIDE_PANEL);
                }
                track_leave(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let badge = BADGE_HWND.load(Ordering::Relaxed);
            if badge != 0 {
                let _ = SetTimer(Some(HWND(badge as *mut _)), TIMER_HIDE_PANEL, 180, None);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            SetCursor(Some(LoadCursorW(None, IDC_HAND).unwrap_or_default()));
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // 账号多于可见行时滚轮滚动列表
            if !ptr.is_null() {
                let st = &mut *ptr;
                let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
                if delta != 0 {
                    let max_off = st.rows.len().saturating_sub(PANEL_LIST_MAX_ROWS);
                    if max_off > 0 {
                        let rows = (delta.unsigned_abs() as isize / 120).max(1);
                        let step = if delta > 0 { -rows } else { rows };
                        let new_scroll = (st.list_scroll as isize + step)
                            .clamp(0, max_off as isize) as usize;
                        if new_scroll != st.list_scroll {
                            st.list_scroll = new_scroll;
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let mut cp = pt;
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut cp);
                // 排序切换（列表头右侧小图标）：默认 → 升序 → 降序，悬浮窗同步刷新
                if cp.x >= st.btn_sort.left
                    && cp.x <= st.btn_sort.right
                    && cp.y >= st.btn_sort.top
                    && cp.y <= st.btn_sort.bottom
                {
                    let cur = st
                        .svc
                        .db
                        .get_setting(crate::services::SET_PANEL_SORT)
                        .unwrap_or_default();
                    let next = crate::widget_native::cycle_panel_sort(&cur);
                    let _ = st
                        .svc
                        .db
                        .set_setting(crate::services::SET_PANEL_SORT, next);
                    reload(st);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    crate::widget_native::notify_widget_reload();
                    return LRESULT(0);
                }
                // 命中账号行 → 切换活跃账号
                for (id, r) in st.row_rects.iter() {
                    if cp.x >= r.left && cp.x <= r.right && cp.y >= r.top && cp.y <= r.bottom {
                        if *id != st.active_id {
                            let _ = st.svc.db.set_setting(ACTIVE_KEY, id);
                            st.active_id = id.clone();
                            let _ = InvalidateRect(Some(hwnd), None, false);
                            let badge = BADGE_HWND.load(Ordering::Relaxed);
                            if badge != 0 {
                                let _ = InvalidateRect(Some(HWND(badge as *mut _)), None, false);
                            }
                        }
                        return LRESULT(0);
                    }
                }
                // 刷新按钮（实际启动才显示忙态，避免已有刷新在途时按钮卡死）
                if cp.x >= st.btn_refresh.left && cp.x <= st.btn_refresh.right
                    && cp.y >= st.btn_refresh.top && cp.y <= st.btn_refresh.bottom
                {
                    let app = st.app.clone();
                    let badge = BADGE_HWND.load(Ordering::Relaxed);
                    if spawn_refresh(app, badge) {
                        st.busy = true;
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    return LRESULT(0);
                }
                // 查看详情
                if cp.x >= st.btn_detail.left && cp.x <= st.btn_detail.right
                    && cp.y >= st.btn_detail.top && cp.y <= st.btn_detail.bottom
                {
                    crate::commands::widget::show_main(&st.app);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    let badge = BADGE_HWND.load(Ordering::Relaxed);
                    if badge != 0 {
                        let bp = GetWindowLongPtrW(HWND(badge as *mut _), GWLP_USERDATA);
                        if bp != 0 {
                            (*(bp as *mut BadgeState)).hover = false;
                        }
                    }
                    return LRESULT(0);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // 面板只隐藏不销毁，state Box 由徽章侧持有，避免悬空指针
            let _ = ShowWindow(hwnd, SW_HIDE);
            if !ptr.is_null() {
                (*ptr).hover = false;
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ============ 徽章绘制 ============

unsafe fn paint_badge(hwnd: HWND, st: &mut BadgeState) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT::default();
    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
    let th = themed(st);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    // 胶囊底（支持自定义背景图）
    paint_background(hdc, st, w, h);
    crate::widget_native::frame(hdc, &rc, th.border);

    // 圆环（左端）
    let r_ring = scale(12, st.dpi);
    let cx = rc.left + scale(20, st.dpi);
    let cy = rc.top + h / 2;
    let active = active_row(st);
    let pct = active.map(percent_of).unwrap_or(0);
    // 底环
    let pen_bg = CreatePen(PS_SOLID, scale(3, st.dpi), COLORREF(0x4A4058));
    let old_pen = SelectObject(hdc, pen_bg.into());
    let _ = Ellipse(hdc, cx - r_ring, cy - r_ring, cx + r_ring, cy + r_ring);
    // 进度弧（12 点起，顺时针 pct%）
    if pct > 0 {
        let pen = CreatePen(PS_SOLID, scale(3, st.dpi), th.accent);
        SelectObject(hdc, pen.into());
        let use_f64 = |deg: f64| {
            let rad = deg * std::f64::consts::PI / 180.0;
            (
                cx as f64 + r_ring as f64 * rad.cos(),
                cy as f64 - r_ring as f64 * rad.sin(),
            )
        };
        let end_deg = -90.0 + 360.0 * (pct.min(100) as f64) / 100.0;
        let (sx, sy) = use_f64(-90.0);
        let (ex, ey) = use_f64(end_deg);
        let _ = windows::Win32::Graphics::Gdi::Arc(
            hdc,
            cx - r_ring, cy - r_ring, cx + r_ring, cy + r_ring,
            sx as i32, sy as i32, ex as i32, ey as i32,
        );
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(pen.into());
    }
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(pen_bg.into());
    // 圆心 logo
    if let Some(r) = active {
        if let Some(key) = logo_key(&r.platform_id) {
            if let Some(bmp) = platform_logos().get(key) {
                let ls = scale(15, st.dpi);
                let logo_dc = CreateCompatibleDC(Some(hdc));
                let old = SelectObject(logo_dc, bmp.hbmp.into());
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = AlphaBlend(
                    hdc, cx - ls / 2, cy - ls / 2, ls, ls, logo_dc, 0, 0, bmp.w, bmp.h, blend,
                );
                SelectObject(logo_dc, old);
                let _ = DeleteDC(logo_dc);
            }
        }
    }

    // 右侧文字：余额 · 百分比
    SetBkMode(hdc, TRANSPARENT);
    let tr = RECT {
        left: cx + r_ring + scale(8, st.dpi),
        top: rc.top,
        right: rc.right - scale(8, st.dpi),
        bottom: rc.bottom,
    };
    // 显示内容：bubble.content（balance_pct 默认 / balance / balance_name / name_balance_pct）
    let content = st
        .svc
        .db
        .get_setting("bubble.content")
        .unwrap_or_else(|| "balance_pct".to_string());
    let label = match active {
        Some(r) => {
            let bal = balance_text(r);
            match content.as_str() {
                "balance" => bal,
                "balance_name" => format!("{} · {}", bal, r.name),
                "name_balance_pct" => format!("{} · {} · {}%", r.name, bal, pct),
                _ => format!("{} · {}%", bal, pct),
            }
        }
        None => "暂无数据".to_string(),
    };
    // 胶囊数字：背景图存在时用主色互补色（对比不足自动加深/提亮），否则跟随字体颜色
    let label_c = match st.dominant {
        Some(c) => contrast_text(c),
        None => th.text,
    };
    text(hdc, &label, &mut (tr.clone()), st.font_body, label_c, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

    EndPaint(hwnd, &ps);
}

// ============ 面板绘制（图三排版） ============

/// 数字用色：取背景主色的互补色；互补色与主色亮度差不足（<90）时改用近黑/近白里
/// 对比更强的那个；其余情况把互补色再加深/提亮一档，进一步拉开明度差（用户要求）
fn contrast_text(bg: COLORREF) -> COLORREF {
    let (r, g, b) = (bg.0 & 0xFF, (bg.0 >> 8) & 0xFF, (bg.0 >> 16) & 0xFF);
    let lum = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000;
    let (cr, cg, cb) = (255 - r, 255 - g, 255 - b);
    let comp_lum = (cr as u32 * 299 + cg as u32 * 587 + cb as u32 * 114) / 1000;
    if comp_lum.abs_diff(lum) < 90 {
        if lum >= 128 {
            COLORREF(0x1A1A1A)
        } else {
            COLORREF(0xFAFAFA)
        }
    } else {
        // 背景偏亮 → 互补色偏暗，再压深 25%；背景偏暗 → 互补色偏亮，再提亮 50%
        let adj = |c: u32| -> u32 {
            if comp_lum >= 128 { c * 3 / 4 } else { c + (255 - c) / 2 }
        };
        COLORREF(adj(cr) | adj(cg) << 8 | adj(cb) << 16)
    }
}

/// 统计背景图出现最多的颜色（4bit/通道量化直方图，取最大桶均值）——百分比徽章底色用
unsafe fn dominant_bg_color(hdc: HDC, bmp: &crate::widget_native::LogoBitmap) -> Option<COLORREF> {
    let w = bmp.w.max(1);
    let h = bmp.h.max(1);
    let mem = CreateCompatibleDC(Some(hdc));
    let old = SelectObject(mem, bmp.hbmp.into());
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB.0;
    let mut px = vec![0u8; (w * h * 4) as usize];
    let ok = GetDIBits(
        mem, bmp.hbmp, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut bmi, DIB_RGB_COLORS,
    );
    SelectObject(mem, old);
    let _ = DeleteDC(mem);
    if ok == 0 {
        return None;
    }
    // 步长采样加速（大图全扫也没多大，但保险）
    let step = ((w * h) / 250_000).max(1) as usize;
    let mut counts = vec![0u32; 4096];
    let mut sr = vec![0u32; 4096];
    let mut sg = vec![0u32; 4096];
    let mut sb = vec![0u32; 4096];
    let mut sampled = 0usize;
    for i in (0..(w * h) as usize).step_by(step) {
        let p = i * 4;
        let (b, g, r) = (px[p] as u32, px[p + 1] as u32, px[p + 2] as u32);
        let a = px[p + 3] as u32;
        if a < 128 {
            continue;
        }
        let idx = ((((r >> 4) & 0xF) << 8) | (((g >> 4) & 0xF) << 4) | ((b >> 4) & 0xF)) as usize;
        counts[idx] += 1;
        sr[idx] += r;
        sg[idx] += g;
        sb[idx] += b;
        sampled += 1;
    }
    if sampled == 0 {
        return None;
    }
    let mut best = 0usize;
    for i in 1..4096 {
        if counts[i] > counts[best] {
            best = i;
        }
    }
    if counts[best] == 0 {
        return None;
    }
    let r = (sr[best] / counts[best]) as u32;
    let g = (sg[best] / counts[best]) as u32;
    let b = (sb[best] / counts[best]) as u32;
    Some(COLORREF(b << 16 | g << 8 | r))
}

unsafe fn paint_panel(hwnd: HWND, st: &mut BadgeState) {
    // paint 是高频路径（hover/定时器触发），不打日志避免诊断文件膨胀
    let mut ps = PAINTSTRUCT::default();
    let pdc = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT::default();
    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
    let th = themed(st);
    let dpi = st.dpi;
    // 数字（余额/百分比）用色：背景图存在时取主色互补色，保证在任意背景上都清晰
    let num_c = match st.dominant {
        Some(c) => contrast_text(c),
        None => th.text,
    };
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    // 双缓冲：列表滚动/悬停高频重绘时先画进内存位图再一次性回写，否则背景图整页闪烁
    let mem = CreateCompatibleDC(Some(pdc));
    let mem_bmp = CreateCompatibleBitmap(pdc, w, h);
    let old_bmp = SelectObject(mem, mem_bmp.into());
    let hdc = mem;
    let pad = scale(16, dpi);

    // 整体底色（支持自定义背景图）
    paint_background(hdc, st, w, h);
    SetBkMode(hdc, TRANSPARENT);

    // ============ 标题栏 ============
    let title_h = scale(52, dpi);
    if let Some(l) = &st.logo {
        let logo_dc = CreateCompatibleDC(Some(hdc));
        let old = SelectObject(logo_dc, l.hbmp.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = AlphaBlend(
            hdc, pad, (title_h - scale(30, dpi)) / 2, scale(30, dpi), scale(30, dpi),
            logo_dc, 0, 0, l.w, l.h, blend,
        );
        SelectObject(logo_dc, old);
        let _ = DeleteDC(logo_dc);
    }
    let mut nr = RECT {
        left: pad + scale(40, dpi),
        top: scale(6, dpi),
        right: w / 2,
        bottom: title_h / 2 + scale(4, dpi),
    };
    text(hdc, "Agkehub", &mut nr, st.font_title, th.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    let mut sr = RECT {
        left: pad + scale(40, dpi),
        top: title_h / 2,
        right: w / 2 + scale(40, dpi),
        bottom: title_h - scale(6, dpi),
    };
    text(hdc, "多平台 AI 账号管理", &mut sr, st.font_small, th.sub, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    // 刷新按钮（右上，卡片同款：卡片基色+透明度+字体色）
    let btn_s = scale(30, dpi);
    st.btn_refresh = RECT {
        left: w - pad - btn_s * 2 - scale(10, dpi),
        top: (title_h - btn_s) / 2,
        right: w - pad - btn_s - scale(10, dpi),
        bottom: (title_h + btn_s) / 2,
    };
    crate::widget_native::card_button(
        hdc,
        if st.busy { "…" } else { "⟳" },
        &mut st.btn_refresh.clone(),
        st.font_title,
        scale(8, dpi),
        badge_card_base(&th, st),
        st.card_alpha,
        th.border,
        if st.busy { th.sub } else { th.text },
    );
    // 设置按钮（打开主窗，卡片同款）
    let mut br2 = st.btn_refresh;
    br2.left += btn_s + scale(10, dpi);
    br2.right += btn_s + scale(10, dpi);
    crate::widget_native::card_button(
        hdc, "⚙", &mut br2, st.font_title, scale(8, dpi),
        badge_card_base(&th, st), st.card_alpha, th.border, th.text,
    );

    let active = active_row(st);
    let pct = active.map(percent_of).unwrap_or(0);
    // 跟随主题时细节色从调色板派生，深色玻璃模式用固定值
    let (ring_track_c, pct_c, bar_track_c, active_row_c, dot_off_c) = panel_detail_colors(st, &th);

    // ============ 左：大圆环 ============
    let ring_cx = pad + scale(95, dpi);
    let ring_cy = title_h + scale(110, dpi);
    let ring_r = scale(78, dpi);
    let pen_bg = CreatePen(PS_SOLID, scale(9, dpi), ring_track_c);
    let old_pen = SelectObject(hdc, pen_bg.into());
    let _ = Ellipse(hdc, ring_cx - ring_r, ring_cy - ring_r, ring_cx + ring_r, ring_cy + ring_r);
    if pct > 0 {
        let pen = CreatePen(PS_SOLID, scale(9, dpi), th.accent);
        SelectObject(hdc, pen.into());
        let pt_at = |deg: f64| {
            let rad = deg * std::f64::consts::PI / 180.0;
            (
                ring_cx as f64 + ring_r as f64 * rad.cos(),
                ring_cy as f64 - ring_r as f64 * rad.sin(),
            )
        };
        let end_deg = -90.0 + 360.0 * (pct.min(100) as f64) / 100.0;
        let (sx, sy) = pt_at(-90.0);
        let (ex, ey) = pt_at(end_deg);
        let _ = windows::Win32::Graphics::Gdi::Arc(
            hdc,
            ring_cx - ring_r, ring_cy - ring_r, ring_cx + ring_r, ring_cy + ring_r,
            sx as i32, sy as i32, ex as i32, ey as i32,
        );
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(pen.into());
    }
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(pen_bg.into());
    // 圆环中心：主题插画 + 账号 logo（百分比挪到右上角小徽章，不再留白）
    let inner_r = ring_r - scale(12, dpi);
    // 1) 主题插画（按当前主题映射，AlphaBlend 圆环内）
    {
        let theme_id = st
            .svc
            .db
            .get_setting("widget.theme")
            .unwrap_or_else(|| "deep".to_string());
        let key = crate::widget_native::theme_sticker_key(&theme_id);
        if let Some(bmp) = crate::widget_native::theme_stickers().get(key) {
            let size = inner_r * 2;
            let sx = ring_cx - inner_r;
            let sy = ring_cy - inner_r;
            let logo_dc = CreateCompatibleDC(Some(hdc));
            let old_logo = SelectObject(logo_dc, bmp.hbmp.into());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 235,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = AlphaBlend(
                hdc, sx, sy, size, size,
                logo_dc, 0, 0, bmp.w, bmp.h, blend,
            );
            SelectObject(logo_dc, old_logo);
            let _ = DeleteDC(logo_dc);
        }
    }
    // 2) 账号平台 logo（叠在插画下方偏右，圆形小徽章）
    if let Some(pid) = active.map(|r| r.platform_id.as_str()) {
        if let Some(key) = crate::widget_native::logo_key(pid) {
            if let Some(bmp) = crate::widget_native::platform_logos().get(key) {
                let ls = scale(28, dpi);
                let lx = ring_cx + inner_r - ls;
                let ly = ring_cy + inner_r - ls;
                // 白色圆底托住 logo
                let brush = CreateSolidBrush(COLORREF(0xFFFFFF));
                let old_brush = SelectObject(hdc, brush.into());
                let _ = Ellipse(hdc, lx - scale(3, dpi), ly - scale(3, dpi), lx + ls + scale(3, dpi), ly + ls + scale(3, dpi));
                SelectObject(hdc, old_brush);
                let _ = DeleteObject(brush.into());
                let logo_dc = CreateCompatibleDC(Some(hdc));
                let old_logo = SelectObject(logo_dc, bmp.hbmp.into());
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = AlphaBlend(
                    hdc, lx, ly, ls, ls,
                    logo_dc, 0, 0, bmp.w, bmp.h, blend,
                );
                SelectObject(logo_dc, old_logo);
                let _ = DeleteDC(logo_dc);
            }
        }
    }
    // 3) 百分比小徽章（骑在圆环顶部正中；底色 = 背景图主色，文字 = 互补色，保证高对比可读）
    let pct_str = if active.is_some() { format!("{}%", pct) } else { "—".into() };
    let badge_w = scale(52, dpi);
    let badge_h = scale(22, dpi);
    // 背景图主色已在 reload_appearance 算好；无背景图则用面板色
    let (pill_bg, pill_text) = match st.dominant {
        Some(c) => (c, contrast_text(c)),
        None => (th.panel, th.text),
    };
    let br = RECT {
        left: ring_cx - badge_w / 2,
        top: ring_cy - ring_r - badge_h / 2,
        right: ring_cx + badge_w / 2,
        bottom: ring_cy - ring_r - badge_h / 2 + badge_h,
    };
    round_fill(hdc, &br, scale(8, dpi), pill_bg, pill_text);
    let mut vr = br;
    text(hdc, &pct_str, &mut vr, st.font_small, pill_text, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    // 4) 账号名（圆环下方）
    let name_str = active
        .map(|r| r.name.clone())
        .unwrap_or_else(|| "暂无账号".to_string());
    let mut ar = RECT {
        left: ring_cx - ring_r - scale(6, dpi),
        top: ring_cy + ring_r + scale(6, dpi),
        right: ring_cx + ring_r + scale(6, dpi),
        bottom: ring_cy + ring_r + scale(32, dpi),
    };
    text(hdc, &name_str, &mut ar, st.font_small, th.accent, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

    // ============ 右：三行进度卡 ============
    let card_left = pad + scale(210, dpi);
    let card_right = w - pad;
    let card_h = scale(64, dpi);
    let gap = scale(10, dpi);
    let mut cy = title_h + scale(14, dpi);

    let used = active
        .and_then(|r| r.total.zip(r.available))
        .map(|(t, a)| (t - a).max(0.0));
    let cards: [(String, String, i64); 3] = [
        (
            "可用额度".into(),
            active
                .map(|r| r.available.map(|v| format_num(v, &r.unit)).unwrap_or_else(|| "-".into()))
                .unwrap_or_else(|| "-".into()),
            pct,
        ),
        (
            "已用额度".into(),
            used.map(|v| format_num(v, &active.map(|r| r.unit.as_str()).unwrap_or("credits")))
                .unwrap_or_else(|| "-".into()),
            used.and_then(|_| active.and_then(|r| r.total).filter(|t| *t > 0.0))
                .map(|t| (((used.unwrap_or(0.0)) / t).clamp(0.0, 1.0) * 100.0) as i64)
                .unwrap_or(0),
        ),
        (
            "今日签到".into(),
            match active.map(|r| r.checked) {
                Some(Some(true)) => "✓ 已签".into(),
                Some(Some(false)) => "未签".into(),
                Some(None) => "不支持".into(),
                None => "-".into(),
            },
            match active.map(|r| r.checked) {
                Some(Some(true)) => 100,
                _ => 0,
            },
        ),
    ];
    for (title_s, val_s, bar_pct) in cards {
        let rr = RECT { left: card_left, top: cy, right: card_right, bottom: cy + card_h };
        // 半透明卡片真正透出背景（alpha >= 255 走快速 round_fill）
        crate::widget_native::round_fill_alpha(hdc, &rr, scale(10, dpi), badge_card_base(&th, st), th.border, st.card_alpha);
        // 左侧小圆图标（accent 色块）——画刷必须选入 DC，否则用残留默认白刷画出白点
        let ic = scale(12, dpi);
        let brush = CreateSolidBrush(th.accent);
        let dot_brush = SelectObject(hdc, brush.into());
        let _ = Ellipse(hdc, rr.left + scale(12, dpi), cy + scale(12, dpi), rr.left + scale(12, dpi) + ic, cy + scale(12, dpi) + ic);
        SelectObject(hdc, dot_brush);
        let _ = DeleteObject(brush.into());
        // 标题 + 数值
        let mut t1 = RECT {
            left: rr.left + scale(32, dpi),
            top: cy + scale(6, dpi),
            right: rr.right - scale(50, dpi),
            bottom: cy + scale(24, dpi),
        };
        text(hdc, &title_s, &mut t1, st.font_small, th.sub, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let mut t2 = RECT {
            left: rr.left + scale(32, dpi),
            top: cy + scale(20, dpi),
            right: rr.right - scale(50, dpi),
            bottom: cy + scale(44, dpi),
        };
        text(hdc, &val_s, &mut t2, st.font_title, num_c, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        // 右上百分比
        let mut t3 = rr;
        t3.left = t3.right - scale(52, dpi);
        t3.top = cy + scale(8, dpi);
        t3.bottom = cy + scale(26, dpi);
        // 数字（百分比/余额）跟随字体颜色设置变化，仅条形填充保留主题强调色
        text(hdc, &format!("{}%", bar_pct), &mut t3, st.font_small, num_c, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        // 底部进度条
        let bar_r = RECT {
            left: rr.left + scale(32, dpi),
            top: cy + card_h - scale(12, dpi),
            right: rr.right - scale(14, dpi),
            bottom: cy + card_h - scale(8, dpi),
        };
        fill(hdc, &bar_r, bar_track_c);
        let bw = (bar_r.right - bar_r.left) * bar_pct.min(100) as i32 / 100;
        if bw > 0 {
            let fb = RECT { right: bar_r.left + bw, ..bar_r };
            fill(hdc, &fb, pct_c);
        }
        cy += card_h + gap;
    }

    // ============ 账号列表（滚轮滚动） ============
    let list_top = cy + scale(2, dpi);
    let list_head = scale(30, dpi);
    let row_h = scale(34, dpi);
    let max_rows = PANEL_LIST_MAX_ROWS;
    let shown = st.rows.len().min(max_rows);
    // 滚动偏移钳制（账号变少后防止越界）
    let max_off = st.rows.len().saturating_sub(max_rows);
    let start = st.list_scroll.min(max_off);
    let list_h = list_head + shown as i32 * (row_h + scale(2, dpi)) + scale(10, dpi);
    let lr = RECT { left: pad, top: list_top, right: w - pad, bottom: list_top + list_h };
    // 半透明列表容器真正透出背景
    crate::widget_native::round_fill_alpha(hdc, &lr, scale(10, dpi), badge_card_base(&th, st), th.border, st.card_alpha);
    let mut hr = RECT {
        left: lr.left + scale(12, dpi),
        top: lr.top + scale(6, dpi),
        right: lr.right - scale(12, dpi),
        bottom: lr.top + list_head,
    };
    text(hdc, &format!("账号列表（共 {} 个）", st.rows.len()), &mut hr, st.font_small, th.sub, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    // 排序切换小图标（列表头右侧）：▲ 升序 / ▼ 降序 / — 默认（panel.sort 三态循环）
    {
        let mode = st
            .svc
            .db
            .get_setting(crate::services::SET_PANEL_SORT)
            .unwrap_or_default();
        let mut sort_r = RECT {
            left: hr.right - scale(28, dpi),
            top: hr.top,
            right: hr.right,
            bottom: hr.bottom,
        };
        st.btn_sort = sort_r;
        text(
            hdc,
            crate::widget_native::sort_glyph(&mode),
            &mut sort_r,
            st.font_body,
            th.accent,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    st.row_rects.clear();
    let mut ry = lr.top + list_head;
    for r in st.rows.iter().skip(start).take(shown) {
        let rr = RECT {
            left: lr.left + scale(8, dpi),
            top: ry,
            right: lr.right - scale(8, dpi),
            bottom: ry + row_h,
        };
        // 活跃账号行高亮：半透明活跃底色透出背景 + accent 描边
        if r.id == st.active_id {
            crate::widget_native::round_fill_alpha(hdc, &rr, scale(8, dpi), active_row_c, th.accent, st.card_alpha);
        }
        // 状态点：活跃 = accent 实心，否则灰（画刷必须选入 DC，否则白刷）
        let dot = scale(6, dpi);
        let brush = CreateSolidBrush(if r.id == st.active_id { th.accent } else { dot_off_c });
        let dot_brush = SelectObject(hdc, brush.into());
        let _ = Ellipse(hdc, rr.left + scale(8, dpi), ry + (row_h - dot) / 2, rr.left + scale(8, dpi) + dot, ry + (row_h - dot) / 2 + dot);
        SelectObject(hdc, dot_brush);
        let _ = DeleteObject(brush.into());
        // logo + 名字
        if let Some(key) = logo_key(&r.platform_id) {
            if let Some(bmp) = platform_logos().get(key) {
                let ls = scale(18, dpi);
                let logo_dc = CreateCompatibleDC(Some(hdc));
                let old = SelectObject(logo_dc, bmp.hbmp.into());
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = AlphaBlend(
                    hdc, rr.left + scale(20, dpi), ry + (row_h - ls) / 2, ls, ls, logo_dc, 0, 0, bmp.w, bmp.h, blend,
                );
                SelectObject(logo_dc, old);
                let _ = DeleteDC(logo_dc);
            }
        }
        let mut nr = RECT {
            left: rr.left + scale(44, dpi),
            top: rr.top,
            right: rr.right - scale(90, dpi),
            bottom: rr.bottom,
        };
        text(hdc, &r.name, &mut nr, st.font_body, th.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let mut vr = rr;
        vr.left = vr.right - scale(84, dpi);
        text(hdc, &balance_text(r), &mut vr, st.font_body, num_c, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        st.row_rects.push((r.id.clone(), rr));
        ry += row_h + scale(2, dpi);
    }
    if max_off > 0 {
        // 底部滚动提示
        let below = st.rows.len().saturating_sub(start + shown);
        let hint = if below > 0 {
            format!("▼ 还有 {} 个，滚轮滚动查看", below)
        } else {
            "▲ 已到底部，滚轮上翻".to_string()
        };
        let mut mr = RECT {
            left: lr.left + scale(12, dpi),
            top: ry,
            right: lr.right - scale(12, dpi),
            bottom: lr.bottom - scale(4, dpi),
        };
        text(hdc, &hint, &mut mr, st.font_small, th.sub, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        // 右侧细滚动条（滑块按可见比例定位）
        let sb_w = scale(3, dpi);
        let sb_x = lr.right - scale(9, dpi);
        let track_top = lr.top + list_head;
        let track_bottom = ry;
        fill(
            hdc,
            &RECT { left: sb_x, top: track_top, right: sb_x + sb_w, bottom: track_bottom },
            bar_track_c,
        );
        let total = st.rows.len().max(1);
        let track_h = track_bottom - track_top;
        let thumb_h = (track_h * shown as i32 / total as i32).max(scale(12, dpi));
        let thumb_range = (track_h - thumb_h).max(0);
        let thumb_y = track_top + if max_off > 0 { thumb_range * start as i32 / max_off as i32 } else { 0 };
        fill(
            hdc,
            &RECT { left: sb_x, top: thumb_y, right: sb_x + sb_w, bottom: thumb_y + thumb_h },
            th.accent,
        );
    }

    // ============ 底部：上次刷新 + 查看详情 ============
    let foot_top = lr.bottom + scale(10, dpi);
    let foot_h = scale(36, dpi);
    let fr = RECT {
        left: pad,
        top: foot_top,
        right: w - pad,
        bottom: foot_top + foot_h,
    };
    let mut sr = fr.clone();
    sr.right = sr.left + scale(180, dpi);
    text(hdc, &format!("⚡ 上次刷新 {}", st.updated), &mut sr, st.font_small, th.sub, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    st.btn_detail = RECT {
        left: fr.right - scale(110, dpi),
        top: fr.top,
        right: fr.right,
        bottom: fr.bottom,
    };
    crate::widget_native::card_button(
        hdc, "查看详情 →", &mut st.btn_detail.clone(), st.font_body, scale(8, dpi),
        badge_card_base(&th, st), st.card_alpha, th.border, th.text,
    );

    // 兜底：窗口比内容矮时裁剪提示（调试期用）
    let _ = (h, foot_h);
    let _ = BitBlt(pdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
    SelectObject(mem, old_bmp);
    let _ = DeleteObject(mem_bmp.into());
    let _ = DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

use crate::widget_native::fill;
use crate::widget_native::format_num;
