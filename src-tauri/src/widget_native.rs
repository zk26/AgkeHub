//! 原生桌面余额小组件
//!
//! 用 Win32 API 直接绘制（无 WebView2 / 无浏览器内核）：
//! - 内存占用 < 2MB，CPU 空闲时为 0（仅 30 秒一次的 DB 轻读）
//! - 消息循环在独立线程，不依赖也不阻塞主窗口的 WebView
//! - 标题栏拖动交给系统处理（WM_NCHITTEST → HTCAPTION），拖完即保存位置
//! - 配色跟随前端主题（DB 设置项 widget.theme）
//! - 数据来自本地 DB 快照；「刷新」按钮复用批量积分刷新链路，完成后自动重绘

use crate::error::{AgError, AgResult};
use crate::models::AccountFilter;
use crate::state::AppState;
use crate::{commands, services::Services};
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};
use tauri::{AppHandle, Manager};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWM_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FillRect, FrameRect, GetDC, GetMonitorInfoW, GetStockObject, InvalidateRect, MonitorFromRect,
    ReleaseDC, RoundRect, ScreenToClient, SelectObject, SetBkMode, SetTextColor, AlphaBlend, AC_SRC_OVER,
    AC_SRC_ALPHA, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BI_RGB, DIB_RGB_COLORS, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DRAW_TEXT_FORMAT, Ellipse,
    FW_BOLD, FW_NORMAL, HDC, HFONT, HPEN, MONITORINFO, MONITOR_DEFAULTTONEAREST, NULL_BRUSH,
    PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, GetWindowRect, KillTimer, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetCursor, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    GWL_EXSTYLE, GWLP_USERDATA, HTCAPTION, HTCLIENT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW,
    IDC_HAND,
    LWA_ALPHA, MINMAXINFO, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOW, WM_APP, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT,
    WM_SIZING,
    WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

// 必须是 static：const 原子量每次使用都是新的临时值，存进去会立即丢失
static WIDGET_HWND: AtomicIsize = AtomicIsize::new(0);
/// 应用图标（构建期内嵌，用于悬浮窗标题栏 logo）
const APP_ICON_PNG: &[u8] = include_bytes!("../icons/32x32.png");
const POS_KEY: &str = "widget.pos";
/// 用户自定义尺寸（"宽,高" 逻辑像素）；无 = 默认尺寸
const SIZE_KEY: &str = "widget.size";
const TIMER_RELOAD: usize = 1;
/// 积分自动刷新 tick（60s）：距上次刷新超过 widget.refresh_secs 才触发（0 = 关闭）
const TIMER_AUTOREFRESH: usize = 2;
const WM_RELOAD_DONE: u32 = WM_APP + 1;
/// 还原默认尺寸（设置页按钮触发）
const WM_RESET_SIZE: u32 = WM_APP + 2;
/// WM_MOUSELEAVE（windows-rs 归在 Win32_UI_Controls，为避免引入额外 feature 直接写值）
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
/// 边框拖拽命中宽度（逻辑像素）
const RESIZE_GRIP: i32 = 6;

// 悬停目标
const HOVER_NONE: u8 = 0;
const HOVER_REFRESH: u8 = 1;
const HOVER_MAIN: u8 = 2;
const HOVER_CLOSE: u8 = 3;
const HOVER_PIN: u8 = 4;
const HOVER_SORT: u8 = 5;

/// 置顶偏好设置键（"0" = 不置顶，缺省置顶）
const TOPMOST_KEY: &str = "widget.topmost";
/// 数据更新时间（"%H:%M:%S"）：预览与实际显示同一份
const UPDATED_KEY: &str = "widget.last_refresh";

/// 设置保存后通知悬浮窗立即刷新（无需等 30s 定时器）
pub fn notify_widget_reload() {
    let hwnd = WIDGET_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_RELOAD_DONE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// 还原小组件默认大小（清空自定义尺寸并立即生效）
pub fn reset_size_impl() {
    let hwnd = WIDGET_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_RESET_SIZE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

// —— 主题配色（与前端 main.css 的 8 套主题一一对应） ——
pub(crate) struct WidgetTheme {
    pub(crate) bg: COLORREF,
    pub(crate) panel: COLORREF,
    pub(crate) accent: COLORREF,
    pub(crate) text: COLORREF,
    pub(crate) sub: COLORREF,
    pub(crate) border: COLORREF,
    pub(crate) btn: COLORREF,
    /// 浅色主题：悬停时向黑色混合，深色主题向白色混合
    pub(crate) light: bool,
}

/// "#rrggbb" → COLORREF(0x00BBGGRR)
pub(crate) fn parse_color(hex: &str) -> COLORREF {
    let h = hex.trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).unwrap_or(0x333333);
    // #RRGGBB → COLORREF(0x00BBGGRR)：红蓝通道对调（与 parse_color_ref 一致）
    let r = (v >> 16) & 0xff;
    let g = (v >> 8) & 0xff;
    let b = v & 0xff;
    COLORREF(r | (g << 8) | (b << 16))
}

/// 颜色按百分比混合：pct 为 b 的占比（0~100）
pub(crate) fn blend(a: COLORREF, b: COLORREF, pct: u32) -> COLORREF {
    let mix = |x: u32, y: u32| ((x * (100 - pct) + y * pct) / 100) & 0xff;
    let ar = a.0 & 0xff;
    let ag = (a.0 >> 8) & 0xff;
    let ab = (a.0 >> 16) & 0xff;
    let br = b.0 & 0xff;
    let bg = (b.0 >> 8) & 0xff;
    let bb = (b.0 >> 16) & 0xff;
    COLORREF(mix(ar, br) | (mix(ag, bg) << 8) | (mix(ab, bb) << 16))
}

pub(crate) const WHITE: COLORREF = COLORREF(0x00FFFFFF);
pub(crate) const BLACK: COLORREF = COLORREF(0x00000000);

fn hover_color(c: COLORREF, light: bool) -> COLORREF {
    if light {
        blend(c, BLACK, 12)
    } else {
        blend(c, WHITE, 14)
    }
}

pub(crate) fn theme_palette(id: &str) -> WidgetTheme {
    // (bg, panel, accent, text, sub, border, btn, light)
    let (bg, panel, accent, text, sub, border, btn, light) = match id {
        // 暖橙火（浅色）
        "fire" => (
            "#fff8f3", "#ffe9dc", "#ea580c", "#3d2820", "#a1806f", "#f0d9c8", "#ffddc9", true,
        ),
        // 暖棕夜（深色）
        "ember" => (
            "#15120f", "#241d16", "#f97316", "#fff3ea", "#b39a86", "#38302a", "#2e251c", false,
        ),
        // 草莓奶油（浅色）
        "cute" => (
            "#fdf2f6", "#fce0ea", "#ec4899", "#4a2436", "#b38098", "#f3cfdf", "#fad4e4", true,
        ),
        // 深夜电蓝（深色）
        "tech" => (
            "#0b0f1d", "#131b31", "#38bdf8", "#eaf6ff", "#8fa3c0", "#1f2c4d", "#1a2647", false,
        ),
        // 雾灰简约（浅色）
        "minimal" => (
            "#fafafa", "#f0f0f0", "#475569", "#1f2937", "#9ca3af", "#e2e2e2", "#e8eaee", true,
        ),
        // 静谧森绿（深色）
        "forest" => (
            "#0d1a13", "#16281e", "#22c55e", "#eafff3", "#93b8a4", "#24402f", "#1d3527", false,
        ),
        // 黑金轻奢（深色）
        "gold" => (
            "#12110e", "#201d15", "#d4a017", "#fff8e6", "#b3a684", "#3a3423", "#2e2918", false,
        ),
        // 深空蓝紫（默认，深色）
        _ => (
            "#0a0e27", "#141a3a", "#4f7cff", "#eef1ff", "#9aa3c7", "#262e55", "#1c2347", false,
        ),
    };
    WidgetTheme {
        bg: parse_color(bg),
        panel: parse_color(panel),
        accent: parse_color(accent),
        text: parse_color(text),
        sub: parse_color(sub),
        border: parse_color(border),
        btn: parse_color(btn),
        light,
    }
}

// 96dpi 基准尺寸
const W_BASE: i32 = 296;
const TITLE_H: i32 = 36;
const ROW_H: i32 = 26;
const SECTION_H: i32 = 22;
const FOOT_H: i32 = 42;
const PAD: i32 = 10;
const ROW_GAP: i32 = 3;
/// 默认可见行数（默认窗口容量；拖大后按高度动态增加）
const DEFAULT_MAX_PLATFORM_ROWS: usize = 8;
const DEFAULT_MAX_EXTERNAL_ROWS: usize = 5;
/// 名字左列 + 积分右对齐列（与原版/悬浮面板一致，名字与积分不贴在一起）
const NAME_COL_W: i32 = 170;
const VALUE_COL_W: i32 = 100;

struct WidgetState {
    app: AppHandle,
    svc: Arc<Services>,
    dpi: u32,
    font_title: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    /// 标题栏 logo（解码后的 32bpp 预乘位图，尺寸 = LOGO_SIZE）
    logo: Option<LogoBitmap>,
    /// 自定义背景图（解码后的 32bpp 预乘位图，AlphaBlend 拉伸铺满）
    bg: Option<LogoBitmap>,
    /// 背景图设置指纹：设置未变不重复解码 PNG（常驻窗口资源占用极低）
    bg_fingerprint: u64,
    /// 窗口整体透明度（255 = 不透明）
    alpha: u8,
    /// 自定义字体颜色（覆盖主题 text，派生覆盖 sub）
    text_override: Option<COLORREF>,
    /// 自定义卡片颜色（空 = 主题面板色）与卡片不透明度（0-255）
    card_color: Option<COLORREF>,
    card_alpha: u8,
    platform: Vec<(String, String, String)>,
    external: Vec<(String, String, String)>,
    /// 平台账号分组滚动偏移（行数，账号多时滚轮浏览）
    scroll_p: usize,
    /// AI 工具余额分组滚动偏移
    scroll_e: usize,
    updated: String,
    /// 数据指纹：reload 后未变化则跳过重绘（常驻窗口资源占用极低）
    data_fp: u64,
    busy: bool,
    topmost: bool,
    theme: WidgetTheme,
    /// 当前悬停的控件（HOVER_*）
    hover: u8,
    btn_refresh: RECT,
    btn_pin: RECT,
    btn_main: RECT,
    btn_close: RECT,
    btn_sort: RECT,
    /// 用户自定义尺寸（逻辑像素）；0 = 跟随默认/内容
    custom_w: i32,
    custom_h: i32,
    /// 交互式拖拽调大小中：摘掉分层样式快速重绘（分层窗口逐帧整面重合成极慢）
    sizing: bool,
    /// 双缓冲缓存（拖拽时高频重绘，避免每帧分配/释放位图）
    paint_buf: Option<PaintBuf>,
}

/// 双缓冲缓存：DC + 位图，仅尺寸变化时重建
struct PaintBuf {
    dc: windows::Win32::Graphics::Gdi::HDC,
    bmp: windows::Win32::Graphics::Gdi::HBITMAP,
    w: i32,
    h: i32,
}

impl Drop for PaintBuf {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// 解码后的 logo 位图
pub(crate) struct LogoBitmap {
    pub(crate) hbmp: windows::Win32::Graphics::Gdi::HBITMAP,
    pub(crate) size: i32,
    pub(crate) w: i32,
    pub(crate) h: i32,
}

// GDI 位图句柄可跨线程安全使用（仅作为只读绘制源）
unsafe impl Send for LogoBitmap {}
unsafe impl Sync for LogoBitmap {}

impl Drop for LogoBitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.hbmp.into());
        }
    }
}

/// PNG → 32bpp 预乘 BGRA DIB（AlphaBlend 需要），失败返回 None（画不了就不画 logo）
pub(crate) fn decode_logo() -> Option<LogoBitmap> {
    let decoder = png::Decoder::new(std::io::Cursor::new(APP_ICON_PNG));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let w = info.width as i32;
    let h = info.height as i32;
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    match info.color_type {
        png::ColorType::Rgba => {
            for px in buf.chunks_exact(4) {
                let a = px[3] as u32;
                bgra.push((px[2] as u32 * a / 255) as u8);
                bgra.push((px[1] as u32 * a / 255) as u8);
                bgra.push((px[0] as u32 * a / 255) as u8);
                bgra.push(px[3]);
            }
        }
        png::ColorType::Rgb => {
            for px in buf.chunks_exact(3) {
                bgra.push(px[2]);
                bgra.push(px[1]);
                bgra.push(px[0]);
                bgra.push(255);
            }
        }
        _ => return None,
    }

    unsafe {
        let hdc_screen = GetDC(None);
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        // 负高度 = 自上而下行序，无需翻转
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(Some(hdc_screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, hdc_screen);
        let hbmp = hbmp.ok()?;
        if bits.is_null() {
            let _ = DeleteObject(hbmp.into());
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        Some(LogoBitmap { hbmp, size: w.min(h), w, h })
    }
}

impl Drop for WidgetState {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font_title.into());
            let _ = DeleteObject(self.font_body.into());
            let _ = DeleteObject(self.font_small.into());
        }
    }
}

impl WidgetState {
    /// 重建字体（DPI 变化时调用）
    fn rebuild_fonts(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font_title.into());
            let _ = DeleteObject(self.font_body.into());
            let _ = DeleteObject(self.font_small.into());
        }
        self.font_title = make_font(self.dpi, 14, true);
        self.font_body = make_font(self.dpi, 12, false);
        self.font_small = make_font(self.dpi, 11, false);
    }

    fn hover_at(&self, x: i32, y: i32) -> u8 {
        let hit = |r: &RECT| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
        if hit(&self.btn_close) {
            HOVER_CLOSE
        } else if hit(&self.btn_refresh) {
            HOVER_REFRESH
        } else if hit(&self.btn_pin) {
            HOVER_PIN
        } else if hit(&self.btn_main) {
            HOVER_MAIN
        } else if hit(&self.btn_sort) {
            HOVER_SORT
        } else {
            HOVER_NONE
        }
    }
}

/// 面板排序模式三态循环：custom(—) → asc(▲) → desc(▼) → custom
pub(crate) fn cycle_panel_sort(current: &str) -> &'static str {
    match current {
        "asc" => "desc",
        "desc" => "custom",
        _ => "asc",
    }
}

/// 排序模式图标：升序 ▲ / 降序 ▼ / 默认 —
pub(crate) fn sort_glyph(mode: &str) -> &'static str {
    match mode {
        "asc" => "▲",
        "desc" => "▼",
        _ => "—",
    }
}

/// 当前是否已显示原生小组件
pub fn widget_visible() -> bool {
    WIDGET_HWND.load(Ordering::Relaxed) != 0
}

/// 切换小组件：已显示则关闭，否则创建原生窗口
pub fn toggle_widget_impl(app: &AppHandle) -> AgResult<String> {
    let hwnd = WIDGET_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        // 等待窗口线程退出（最多 800ms），避免关闭后立刻开启时状态错乱
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(800);
        while WIDGET_HWND.load(Ordering::Relaxed) != 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        return Ok("小组件已关闭".to_string());
    }
    let svc = {
        let st = app.state::<AppState>();
        st.services.clone()
    };
    let handle = app.clone();
    std::thread::Builder::new()
        .name("agkehub-widget".into())
        .spawn(move || unsafe { widget_thread(handle, svc) })
        .map_err(|e| AgError::internal(format!("启动小组件线程失败：{e}")))?;
    Ok("已固定到桌面".to_string())
}

pub(crate) fn scale(v: i32, dpi: u32) -> i32 {
    (v * dpi as i32 + 48) / 96
}

pub(crate) fn make_font(dpi: u32, height: i32, bold: bool) -> HFONT {
    let face = HSTRING::from("Microsoft YaHei UI");
    unsafe {
        CreateFontW(
            -scale(height, dpi),
            0,
            0,
            0,
            if bold { FW_BOLD.0 as i32 } else { FW_NORMAL.0 as i32 },
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            PCWSTR(face.as_ptr()),
        )
    }
}

/// 分组纵向占用：分组标题 + 行卡片（含行间距）+ 可能的“更多”提示行
fn section_height(count: usize, max: usize, row_h: i32, gap: i32, sec_h: i32, half: i32) -> i32 {
    if count == 0 {
        sec_h + row_h + half
    } else {
        let shown = count.min(max) as i32;
        let extra = i32::from(count > max);
        sec_h + shown * (row_h + gap) + extra * row_h + half
    }
}

/// 默认/最小尺寸下两组的可见行数
fn default_max_rows() -> (usize, usize) {
    (DEFAULT_MAX_PLATFORM_ROWS, DEFAULT_MAX_EXTERNAL_ROWS)
}

/// 由窗口高度推导两组可见行数（拖大后显示更多）。
/// 高度需求与 default_height/section_height 严格同构（含空态行与“更多”提示行），
/// 默认高度恰好容纳默认行数；窗口更矮时从 1 行起生长，绝不塞爆（塞爆既裁切又禁滚轮）。
fn visible_maxes(st: &WidgetState, win_h: i32) -> (usize, usize) {
    let dpi = st.dpi;
    let row_h = scale(ROW_H, dpi);
    let gap = scale(ROW_GAP, dpi);
    let sec_h = scale(SECTION_H, dpi);
    let pad = scale(PAD, dpi);
    let half = pad / 2;
    let title_h = scale(TITLE_H, dpi);
    // 骨架：标题 + 更新行 + 底栏 + 上下留白 + 两个分组头/尾（不含行与提示行）
    let skeleton = half + title_h + sec_h + scale(FOOT_H, dpi) + half + (sec_h + half) * 2;
    let n_p = st.platform.len();
    let n_e = st.external.len();
    // 与 section_height 一致：行槽 + 溢出提示行 + 空态行
    let need = |mp: usize, me: usize| -> i32 {
        let hp = i32::from(n_p > mp) * row_h;
        let he = i32::from(n_e > me) * row_h;
        let ep = if n_p == 0 { row_h } else { 0 };
        let ee = if n_e == 0 { row_h } else { 0 };
        skeleton + (mp + me) as i32 * (row_h + gap) + hp + he + ep + ee
    };
    let (dp, de) = default_max_rows();
    // 1) 默认配比优先：默认高度正好放下默认行数
    let mut max_p = n_p.min(dp);
    let mut max_e = n_e.min(de);
    if need(max_p, max_e) <= win_h {
        while max_p < n_p && need(max_p + 1, max_e) <= win_h {
            max_p += 1;
        }
        while max_e < n_e && need(max_p, max_e + 1) <= win_h {
            max_e += 1;
        }
        return (max_p, max_e);
    }
    // 2) 窗口比默认还矮（旧自定义尺寸）：从每组 1 行起按剩余高度生长
    max_p = n_p.min(1);
    max_e = n_e.min(1);
    loop {
        let mut grew = false;
        if max_p < n_p && need(max_p + 1, max_e) <= win_h {
            max_p += 1;
            grew = true;
        }
        if max_e < n_e && need(max_p, max_e + 1) <= win_h {
            max_e += 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    (max_p, max_e)
}

/// 默认高度：按数据量收缩，但不超过默认行数上限（与 paint() 纵向排布严格一致）
fn default_height(st: &WidgetState) -> i32 {
    let dpi = st.dpi;
    let row_h = scale(ROW_H, dpi);
    let gap = scale(ROW_GAP, dpi);
    let sec_h = scale(SECTION_H, dpi);
    let pad = scale(PAD, dpi);
    let half = pad / 2;
    let title_h = scale(TITLE_H, dpi);
    let (max_p, max_e) = default_max_rows();
    half + title_h
        + section_height(st.platform.len(), max_p, row_h, gap, sec_h, half)
        + section_height(st.external.len(), max_e, row_h, gap, sec_h, half)
        + sec_h
        + scale(FOOT_H, dpi)
        + half
}

/// 当前窗口高度（物理像素）：用户自定义（逻辑像素）优先，否则按内容收缩。
/// 注意单位：custom_h 存逻辑像素（设置/DB 往来），返回前必须 scale 成物理像素，
/// 否则 125%/150% 缩放下窗口被设短 → 行被裁切且滚轮失效（历史卡死根因之一）。
fn content_height(st: &WidgetState) -> i32 {
    if st.custom_h > 0 {
        scale(st.custom_h, st.dpi)
    } else {
        default_height(st)
    }
}

/// 当前窗口宽度（物理像素）
fn content_width(st: &WidgetState) -> i32 {
    scale(if st.custom_w > 0 { st.custom_w } else { W_BASE }, st.dpi)
}

/// 默认高度（96dpi 逻辑像素）：与 default_height 同构，供预览/设置读取窗口逻辑尺寸
pub fn default_height_logical(n_p: usize, n_e: usize) -> i32 {
    let half = PAD / 2;
    let (max_p, max_e) = default_max_rows();
    half + TITLE_H
        + section_height(n_p, max_p, ROW_H, ROW_GAP, SECTION_H, half)
        + section_height(n_e, max_e, ROW_H, ROW_GAP, SECTION_H, half)
        + SECTION_H
        + FOOT_H
        + half
}

/// 小插件窗口逻辑尺寸 (宽,高)：widget.size "宽,高" 优先，缺省 296 宽 × 按行数收缩高度。
/// 与 content_width/content_height 的取值规则一致（96dpi 逻辑像素）。
pub fn logical_size_from(n_p: usize, n_e: usize, size_setting: &str) -> (i32, i32) {
    let mut w = 0;
    let mut h = 0;
    for (i, part) in size_setting.split(',').enumerate() {
        if let Ok(v) = part.trim().parse::<i32>() {
            if v > 0 {
                if i == 0 {
                    w = v;
                } else if i == 1 {
                    h = v;
                }
            }
        }
    }
    if w <= 0 {
        w = W_BASE;
    }
    if h <= 0 {
        h = default_height_logical(n_p, n_e);
    }
    (w, h)
}

/// 两个分组在客户区的 y 区间 (平台 top/bottom, 工具 top/bottom)，滚轮命中测试用。
/// 纵向排布与 paint() 严格一致；win_h 传实时窗口高度（物理像素）。
fn section_ranges(st: &WidgetState, win_h: i32) -> (i32, i32, i32, i32) {
    let dpi = st.dpi;
    let row_h = scale(ROW_H, dpi);
    let gap = scale(ROW_GAP, dpi);
    let sec_h = scale(SECTION_H, dpi);
    let half = scale(PAD, dpi) / 2;
    let title_h = scale(TITLE_H, dpi);
    let (max_p, max_e) = visible_maxes(st, win_h);
    let p_top = half + title_h;
    let p_h = section_height(st.platform.len(), max_p, row_h, gap, sec_h, half);
    let e_top = p_top + p_h;
    let e_h = section_height(st.external.len(), max_e, row_h, gap, sec_h, half);
    (p_top, p_top + p_h, e_top, e_top + e_h)
}

/// 最小窗口尺寸（物理像素）：默认尺寸即最小尺寸（按当前数据行数收缩，与默认视图一致）。
/// 旧实现按 8+5 行固定算高（比默认视图还高），拖拽被钳住 = “拉动大小卡死”的根因。
fn min_size(st: &WidgetState) -> (i32, i32) {
    (scale(W_BASE, st.dpi), default_height(st))
}

/// 从 DB 读取最新快照（微秒级，不触网）；同时同步主题配色。
/// 返回数据指纹是否变化——未变化时调用方跳过重绘（常驻窗口资源占用极低）
fn reload(st: &mut WidgetState) -> bool {
    let theme_id = st
        .svc
        .db
        .get_setting("widget.theme")
        .unwrap_or_else(|| "deep".to_string());
    st.theme = theme_palette(&theme_id);
    // 置顶偏好（默认置顶，保持历史行为）
    st.topmost = st
        .svc
        .db
        .get_setting(TOPMOST_KEY)
        .map(|s| s != "0")
        .unwrap_or(true);

    // 透明度（60-255，255 不透明）
    st.alpha = st
        .svc
        .db
        .get_setting("widget.opacity")
        .and_then(|s| s.parse().ok())
        .map(|n: u16| n.clamp(60, 255) as u8)
        .unwrap_or(255);

    // 自定义字体颜色（#RRGGBB），覆盖主题文字色并派生次要色
    st.text_override = st.svc.db.get_setting("widget.text_color").and_then(|s| {
        let hex = s.trim().trim_start_matches('#');
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(hex, 16).ok()?;
        // COLORREF = 0x00BBGGRR
        Some(COLORREF(((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF)))
    });
    if let Some(c) = st.text_override {
        let (r, g, b) = (c.0 & 0xFF, (c.0 >> 8) & 0xFF, (c.0 >> 16) & 0xFF);
        let dark = |x: u32| (x * 55 / 100) as u32;
        st.theme.text = c;
        st.theme.sub = COLORREF((dark(b) << 16) | (dark(g) << 8) | dark(r));
    }

    // 卡片颜色与不透明度（背景图编辑器设置）
    st.card_color = st
        .svc
        .db
        .get_setting("widget.card_color")
        .and_then(|s| parse_color_ref(&s));
    st.card_alpha = st
        .svc
        .db
        .get_setting("widget.card_alpha")
        .and_then(|s| s.parse().ok())
        .map(|n: u8| n.clamp(0, 255))
        .unwrap_or(255);

    // 自定义背景图（base64 PNG）：按设置指纹缓存，设置未变不重复解码（省 CPU）
    let bg_setting = st.svc.db.get_setting("widget.bg_image").unwrap_or_default();
    let bg_fp = crate::tray_badge::fingerprint(&bg_setting);
    if bg_fp != st.bg_fingerprint {
        st.bg_fingerprint = bg_fp;
        st.bg = if bg_setting.trim().is_empty() {
            None
        } else {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(bg_setting.trim())
                .ok()
                .and_then(|bytes| decode_bg_png(&bytes))
        };
    }

    let sort_mode = st
        .svc
        .db
        .get_setting(crate::services::SET_PANEL_SORT)
        .unwrap_or_default();
    let mut platform: Vec<(f64, (String, String, String))> = Vec::new();
    let mut filter = AccountFilter::default();
    filter.enabled = Some(true);
    if let Ok(accounts) = st.svc.db.list_accounts(&filter) {
        for a in accounts {
            if !a.widget_visible {
                continue;
            }
            // 无积分快照也显示（按 0 占位），避免账号“消失”
            let (num, val) = match st.svc.db.credit_by_account(&a.id) {
                Ok(Some(c)) => {
                    let avail = c.available_credits.unwrap_or(0.0);
                    (avail, format_num(avail, &c.unit))
                }
                _ => (0.0, "0".to_string()),
            };
            platform.push((num, (a.account_name, val, a.platform_id.clone())));
        }
    }
    let mut external: Vec<(f64, (String, String, String))> = Vec::new();
    if let Ok(entries) = st.svc.db.external_entries_with_balance() {
        for (e, bal, _at) in entries {
            if e.enabled {
                let b = bal.unwrap_or(0.0);
                external.push((b, (e.name, format_num(b, &e.currency), e.provider_id.clone().unwrap_or_default())));
            }
        }
    }
    // 面板排序（panel.sort）：asc/desc 按余额数值排序，custom 保持账户管理顺序
    crate::services::sort_by_value(&mut platform, &sort_mode, |t| t.0);
    crate::services::sort_by_value(&mut external, &sort_mode, |t| t.0);
    st.platform = platform.into_iter().map(|(_, t)| t).collect();
    st.external = external.into_iter().map(|(_, t)| t).collect();
    // 数据行数可能减少，滚动偏移收紧到有效范围
    let (_mp, _me) = visible_maxes(st, content_height(st));
    st.scroll_p = st.scroll_p.min(st.platform.len().saturating_sub(_mp));
    st.scroll_e = st.scroll_e.min(st.external.len().saturating_sub(_me));
    // 数据指纹：主题/透明度/置顶/背景图/行数据全部纳入，未变则跳过重绘
    let th = &st.theme;
    let mut sig = format!(
        "{:x}|{:x}|{:x}|{:x}|{:x}|{:x}|{:x}|{}|{}|{}|{}",
        th.bg.0,
        th.panel.0,
        th.accent.0,
        th.text.0,
        th.sub.0,
        th.border.0,
        th.btn.0,
        th.light as u8,
        st.alpha,
        st.topmost as u8,
        st.bg_fingerprint
    );
    for (n, v, p) in &st.platform {
        sig.push('|');
        sig.push_str(n);
        sig.push(',');
        sig.push_str(v);
        sig.push(',');
        sig.push_str(p);
    }
    sig.push('#');
    for (n, v, u) in &st.external {
        sig.push('|');
        sig.push_str(n);
        sig.push(',');
        sig.push_str(v);
        sig.push(',');
        sig.push_str(u);
    }
    let fp = crate::tray_badge::fingerprint(&sig);
    let changed = fp != st.data_fp;
    st.data_fp = fp;
    if changed {
        st.updated = chrono::Local::now().format("%H:%M:%S").to_string();
        // 持久化显示用时间：背景图编辑器预览读同一键，预览与实际一模一样
        let _ = st.svc.db.set_setting(UPDATED_KEY, &st.updated);
    }
    changed
}

pub(crate) fn format_num(v: f64, unit: &str) -> String {
    let s = format!("{:.2}", v)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string();
    format!("{s} {unit}")
}

/// PNG 字节流 → 32bpp 预乘 BGRA DIB（背景图/平台 logo 用，支持任意尺寸）
pub(crate) fn decode_bg_png(bytes: &[u8]) -> Option<LogoBitmap> {
    decode_png(bytes, false)
}

/// 平台 logo 解码：统一裁剪为圆形（用户要求所有头像都是圆形，不圆的裁圆），
/// 浅色 logo（如 qoder 白底）自动加深灰细描边，避免浅色背景上完全隐形
fn decode_logo_png(bytes: &[u8]) -> Option<LogoBitmap> {
    decode_png(bytes, true)
}

fn decode_png(bytes: &[u8], circular: bool) -> Option<LogoBitmap> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // normalize_to_color8：调色板(indexed)→RGB、灰度→GRAY8、tRNS→alpha
    // （qoder 官方 logo 是 ColorType 3 调色板 PNG，此前不支持导致解码失败、logo 画不出来）
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let w = info.width as i32;
    let h = info.height as i32;
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    match info.color_type {
        png::ColorType::Rgba => {
            for px in buf.chunks_exact(4) {
                let a = px[3] as u32;
                bgra.push((px[2] as u32 * a / 255) as u8);
                bgra.push((px[1] as u32 * a / 255) as u8);
                bgra.push((px[0] as u32 * a / 255) as u8);
                bgra.push(px[3]);
            }
        }
        png::ColorType::Rgb => {
            for px in buf.chunks_exact(3) {
                bgra.push(px[2]);
                bgra.push(px[1]);
                bgra.push(px[0]);
                bgra.push(255);
            }
        }
        _ => return None,
    }
    if circular {
        // 椭圆外裁透明（w==h 时即正圆）；源图透明角落一并清掉
        let cx = (w as f64 - 1.0) / 2.0;
        let cy = (h as f64 - 1.0) / 2.0;
        let rx = (w as f64) / 2.0;
        let ry = (h as f64) / 2.0;
        for y in 0..h {
            for x in 0..w {
                let dx = (x as f64 - cx) / rx;
                let dy = (y as f64 - cy) / ry;
                if dx * dx + dy * dy > 1.0 {
                    let i = ((y * w + x) * 4 + 3) as usize;
                    bgra[i] = 0;
                }
            }
        }
        // 采样四条边中点平均亮度：浅色 logo 加深灰描边（白底 logo 在浅背景上否则不可见）
        let mid_x = (w / 2) as usize;
        let mid_y = (h / 2) as usize;
        let edge = |x: usize, y: usize| -> Option<u32> {
            let i = (y * w as usize + x) * 4;
            if bgra[i + 3] == 0 {
                return None;
            }
            Some((bgra[i] as u32 + bgra[i + 1] as u32 + bgra[i + 2] as u32) / 3)
        };
        let samples = [
            edge(mid_x, 2),
            edge(mid_x, h as usize - 3),
            edge(2, mid_y),
            edge(w as usize - 3, mid_y),
        ];
        let light: Vec<u32> = samples.into_iter().flatten().collect();
        if !light.is_empty() {
            let avg = light.iter().sum::<u32>() / light.len() as u32;
            if avg > 200 {
                // 内圈半径 0.94 起 3px（源图尺度）描边，深灰不透明（BGRA 已预乘）
                let inner = 0.94_f64;
                for y in 0..h {
                    for x in 0..w {
                        let dx = (x as f64 - cx) / rx;
                        let dy = (y as f64 - cy) / ry;
                        let d2 = dx * dx + dy * dy;
                        if d2 <= 1.0 && d2 >= inner * inner {
                            let i = ((y * w + x) * 4) as usize;
                            bgra[i] = 105;
                            bgra[i + 1] = 105;
                            bgra[i + 2] = 105;
                            bgra[i + 3] = 255;
                        }
                    }
                }
            }
        }
    }
    unsafe {
        let hdc_screen = GetDC(None);
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(Some(hdc_screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, hdc_screen);
        let hbmp = hbmp.ok()?;
        if bits.is_null() {
            let _ = DeleteObject(hbmp.into());
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        Some(LogoBitmap { hbmp, size: w.min(h), w, h })
    }
}

/// 平台 logo 位图缓存（进程级，include_bytes 打包、解码一次）
pub(crate) fn platform_logos() -> &'static HashMap<String, LogoBitmap> {
    static LOGOS: OnceLock<HashMap<String, LogoBitmap>> = OnceLock::new();
    LOGOS.get_or_init(|| {
        let mut m = HashMap::new();
        let entries: &[(&str, &[u8])] = &[
            ("trae", include_bytes!("../assets/logo_trae.png").as_slice()),
            ("codebuddy", include_bytes!("../assets/logo_codebuddy.png").as_slice()),
            ("qoder", include_bytes!("../assets/logo_qoder.png").as_slice()),
            // AI 工具余额官方图标
            ("p_deepseek", include_bytes!("../assets/logo_p_deepseek.png").as_slice()),
            ("p_moonshot", include_bytes!("../assets/logo_p_moonshot.png").as_slice()),
            ("p_siliconflow", include_bytes!("../assets/logo_p_siliconflow.png").as_slice()),
            ("p_zhipu", include_bytes!("../assets/logo_p_zhipu.png").as_slice()),
            ("p_doubao", include_bytes!("../assets/logo_p_doubao.png").as_slice()),
            ("p_openai", include_bytes!("../assets/logo_p_openai.png").as_slice()),
            ("p_mimo", include_bytes!("../assets/logo_p_mimo.png").as_slice()),
        ];
        for (k, bytes) in entries {
            if let Some(bmp) = decode_logo_png(bytes) {
                m.insert((*k).to_string(), bmp);
            }
        }
        m
    })
}

/// platform_id → logo 缓存键
pub(crate) fn logo_key(platform_id: &str) -> Option<&'static str> {
    match platform_id {
        "trae" | "trae_enterprise" => Some("trae"),
        "workbuddy" => Some("codebuddy"),
        "qoder" => Some("qoder"),
        // AI 工具余额条目（provider_id）
        "deepseek" => Some("p_deepseek"),
        "moonshot" => Some("p_moonshot"),
        "siliconflow" => Some("p_siliconflow"),
        "zhipu" => Some("p_zhipu"),
        "doubao" => Some("p_doubao"),
        "openai" => Some("p_openai"),
        "mimo" => Some("p_mimo"),
        _ => None,
    }
}

/// 主题贴纸缓存（悬浮面板圆环中心用，与前端 Illustration 主题映射一致）
pub(crate) fn theme_stickers() -> &'static HashMap<String, LogoBitmap> {
    static STICKERS: OnceLock<HashMap<String, LogoBitmap>> = OnceLock::new();
    STICKERS.get_or_init(|| {
        let mut m = HashMap::new();
        let entries: &[(&str, &[u8])] = &[
            ("neon", include_bytes!("../assets/sticker-neon.png").as_slice()),
            ("fire", include_bytes!("../assets/sticker-fire.png").as_slice()),
            ("kmi", include_bytes!("../assets/sticker-kmi.png").as_slice()),
            ("tech", include_bytes!("../assets/sticker-tech.png").as_slice()),
            ("minimal", include_bytes!("../assets/sticker-minimal.png").as_slice()),
            ("forest", include_bytes!("../assets/sticker-forest.png").as_slice()),
            ("gold", include_bytes!("../assets/sticker-gold.png").as_slice()),
        ];
        for (k, bytes) in entries {
            if let Some(bmp) = decode_bg_png(bytes) {
                m.insert((*k).to_string(), bmp);
            }
        }
        m
    })
}

/// 主题 id → 贴纸缓存键（与前端 THEME_STICKERS 一致）
pub(crate) fn theme_sticker_key(theme_id: &str) -> &'static str {
    match theme_id {
        "fire" | "ember" => "fire",
        "cute" => "kmi",
        "tech" => "tech",
        "minimal" => "minimal",
        "forest" => "forest",
        "gold" => "gold",
        _ => "neon",
    }
}

/// 按内容/自定义尺寸调整窗口大小（仅在变化时调用，避免闪烁）
unsafe fn resize_to_content(hwnd: HWND, st: &WidgetState) {
    let want_w = content_width(st);
    let want_h = content_height(st);
    let mut rc = RECT::default();
    if GetClientRect(hwnd, &mut rc).is_ok() && (rc.right != want_w || rc.bottom != want_h) {
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            want_w,
            want_h,
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

/// 持久化自定义尺寸（逻辑像素）
fn save_size(hwnd: HWND, st: &WidgetState) {
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
        let w = (r.right - r.left) * 96 / st.dpi.max(96) as i32;
        let h = (r.bottom - r.top) * 96 / st.dpi.max(96) as i32;
        let _ = st.svc.db.set_setting(SIZE_KEY, &format!("{w},{h}"));
    }
}

/// 触发后台批量积分刷新（复用主窗口同一条链路），完成后通知窗口重绘
fn spawn_refresh(app: AppHandle, hwnd: isize) {
    tauri::async_runtime::spawn(async move {
        let st = app.state::<AppState>();
        let svc = st.services.clone();
        let mut filter = AccountFilter::default();
        filter.enabled = Some(true);
        let accounts = svc.db.list_accounts(&filter).unwrap_or_default();
        let _ = commands::credit::run_batch_refresh(&svc, &st.registry, accounts, None).await;
        drop(st);
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_RELOAD_DONE, WPARAM(0), LPARAM(0));
        }
    });
}

/// 把坐标收敛到所在显示器的工作区内（多显示器/拔掉副屏后不会跑到屏幕外）
pub(crate) fn clamp_to_work_area(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let probe = RECT { left: x, top: y, right: x + w, bottom: y + h };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = unsafe {
        let mon = MonitorFromRect(&probe, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            let mut wa = RECT::default();
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut wa as *mut RECT as *mut _),
                Default::default(),
            );
            wa
        }
    };
    let nx = x.clamp(work.left + 4, (work.right - w - 4).max(work.left + 4));
    let ny = y.clamp(work.top + 4, (work.bottom - h - 4).max(work.top + 4));
    (nx, ny)
}

unsafe fn widget_thread(app: AppHandle, svc: Arc<Services>) {
    let Ok(hinstance) = GetModuleHandleW(None) else { return };
    let hinstance = hinstance.into();
    let class_name = HSTRING::from("AgkeHubWidgetClass");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(widget_wndproc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    };
    // 类已存在（关闭后快速重开）时 RegisterClassW 返回 0，直接复用即可
    let _ = RegisterClassW(&wc);

    let dpi = 96u32;
    let initial_theme = theme_palette(
        &svc.db
            .get_setting("widget.theme")
            .unwrap_or_else(|| "deep".to_string()),
    );
    let topmost = svc
        .db
        .get_setting(TOPMOST_KEY)
        .map(|s| s != "0")
        .unwrap_or(true);
    // 用户自定义尺寸（"宽,高" 逻辑像素）；无效则用默认
    let (custom_w, custom_h) = svc
        .db
        .get_setting(SIZE_KEY)
        .and_then(|s| {
            s.split_once(',')
                .and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)))
        })
        .unwrap_or((0, 0));
    // 数据更新时间（预览与实际同一份）
    let updated = svc
        .db
        .get_setting(UPDATED_KEY)
        .unwrap_or_else(|| "--:--:--".into());
    let state = Box::new(WidgetState {
        app,
        svc,
        dpi,
        font_title: make_font(dpi, 14, true),
        font_body: make_font(dpi, 12, false),
        font_small: make_font(dpi, 11, false),
        logo: decode_logo(),
        bg: None,
        bg_fingerprint: 0,
        alpha: 255,
        text_override: None,
        card_color: None,
        card_alpha: 255,
        platform: Vec::new(),
        external: Vec::new(),
        scroll_p: 0,
        scroll_e: 0,
        data_fp: 0,
        updated,
        busy: false,
        topmost,
        theme: initial_theme,
        hover: HOVER_NONE,
        btn_refresh: Default::default(),
        btn_pin: Default::default(),
        btn_main: Default::default(),
        btn_close: Default::default(),
        btn_sort: Default::default(),
        custom_w,
        custom_h,
        sizing: false,
        paint_buf: None,
    });

    // 初始位置：上次保存的位置；否则主屏工作区右上角
    let mut x = 0;
    let mut y = 0;
    let mut has_saved = false;
    if let Some((sx, sy)) = state.svc.db.get_setting(POS_KEY).and_then(|s| {
        s.split_once(',')
            .and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)))
    }) {
        x = sx;
        y = sy;
        has_saved = true;
    }
    let w0 = content_width(&state);
    let h0 = content_height(&state);
    if !has_saved {
        let mut wa = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut RECT as *mut _),
            Default::default(),
        );
        x = wa.right - w0 - 16;
        y = wa.top + 60;
    }
    let (x, y) = clamp_to_work_area(x, y, w0, h0);

    let title = HSTRING::from("AgkeHub 小组件");
    let ex_style = if topmost {
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED
    } else {
        WS_EX_TOOLWINDOW | WS_EX_LAYERED
    };
    let hwnd = match CreateWindowExW(
        ex_style,
        PCWSTR(class_name.as_ptr()),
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
    // 分层窗口（初始不透明，reload 定时器/设置通知后应用用户透明度）
    unsafe {
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
    }
    // Win11 圆角窗口（Win10 上该调用失败则静默忽略）
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &DWMWCP_ROUND as *const _ as *const _,
        std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
    );
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    let _ = SetTimer(Some(hwnd), TIMER_RELOAD, 30_000, None);
    let _ = SetTimer(Some(hwnd), TIMER_AUTOREFRESH, 60_000, None);

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WidgetState;
    if !ptr.is_null() {
        // 真实 DPI 可能与创建时的 96 不同（缩放屏）
        let real_dpi = GetDpiForWindow(hwnd);
        if real_dpi != 0 {
            (*ptr).dpi = real_dpi;
            (*ptr).rebuild_fonts();
        }
        reload(&mut *ptr);
        resize_to_content(hwnd, &*ptr);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }

    let _ = ShowWindow(hwnd, SW_SHOW);
    WIDGET_HWND.store(hwnd.0 as isize, Ordering::Relaxed);

    let mut msg = Default::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    WIDGET_HWND.store(0, Ordering::Relaxed);
}

/// 请求鼠标离开通知，否则标题栏移到窗口外时悬停态不会复位
unsafe fn track_mouse_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = TrackMouseEvent(&mut tme);
}

unsafe fn save_position(hwnd: HWND, st: &WidgetState) {
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_ok() {
        let _ = st.svc.db.set_setting(POS_KEY, &format!("{},{}", r.left, r.top));
    }
}

unsafe extern "system" fn widget_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // panic 不得跨 FFI 边界（否则整个进程 abort = 闪退），guard 包裹（与 tray_badge 同模式）
    crate::tray_badge::guard(hwnd, msg, || unsafe { widget_wndproc_inner(hwnd, msg, wp, lp) })
}

unsafe fn widget_wndproc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WidgetState;
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut pt);
            let _ = ScreenToClient(hwnd, &mut pt);
            if !ptr.is_null() {
                let st = &*ptr;
                // 边框拖拽调大小（最小值 = 默认尺寸）
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let grip = scale(RESIZE_GRIP, st.dpi);
                let on_l = pt.x <= grip;
                let on_r = pt.x >= rc.right - grip;
                let on_t = pt.y <= grip;
                let on_b = pt.y >= rc.bottom - grip;
                if on_t && on_l {
                    return LRESULT(13); // HTTOPLEFT
                }
                if on_t && on_r {
                    return LRESULT(14); // HTTOPRIGHT
                }
                if on_b && on_l {
                    return LRESULT(16); // HTBOTTOMLEFT
                }
                if on_b && on_r {
                    return LRESULT(17); // HTBOTTOMRIGHT
                }
                if on_l {
                    return LRESULT(10); // HTLEFT
                }
                if on_r {
                    return LRESULT(11); // HTRIGHT
                }
                if on_t {
                    return LRESULT(12); // HTTOP
                }
                if on_b {
                    return LRESULT(15); // HTBOTTOM
                }
                // 标题栏（除关闭按钮外）交给系统拖动，其余按客户区处理
                if pt.y < scale(TITLE_H, st.dpi) {
                    let c = &st.btn_close;
                    let inside_close = pt.x >= c.left && pt.x <= c.right;
                    if !inside_close {
                        return LRESULT(HTCAPTION as isize);
                    }
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_GETMINMAXINFO => {
            // 最小尺寸 = 默认尺寸（数据感知的默认高度；物理像素）
            if lp.0 != 0 && !ptr.is_null() {
                let (min_w, min_h) = min_size(&*ptr);
                let mmi = &mut *(lp.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = min_w;
                mmi.ptMinTrackSize.y = min_h;
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if ptr.is_null() {
                return LRESULT(0);
            }
            let st = &mut *ptr;
            let x = (lp.0 & 0xFFFF) as u16 as i32;
            let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i32;
            let h = st.hover_at(x, y);
            if h != st.hover {
                st.hover = h;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            if h != HOVER_NONE {
                track_mouse_leave(hwnd);
            }
            LRESULT(0)
        }
        m if m == WM_MOUSELEAVE_MSG => {
            if !ptr.is_null() && (*ptr).hover != HOVER_NONE {
                (*ptr).hover = HOVER_NONE;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if !ptr.is_null() && (*ptr).hover != HOVER_NONE {
                if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                    SetCursor(Some(hand));
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_LBUTTONDOWN => {
            if ptr.is_null() {
                return LRESULT(0);
            }
            let st = &mut *ptr;
            let x = (lp.0 & 0xFFFF) as u16 as i32;
            let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i32;
            let hit = |r: &RECT| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
            if hit(&st.btn_close) {
                let _ = DestroyWindow(hwnd);
            } else if hit(&st.btn_refresh) && !st.busy {
                st.busy = true;
                let _ = InvalidateRect(Some(hwnd), None, false);
                spawn_refresh(st.app.clone(), hwnd.0 as isize);
            } else if hit(&st.btn_pin) {
                // 切换置顶并持久化偏好
                st.topmost = !st.topmost;
                let flag = if st.topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                let _ = SetWindowPos(
                    hwnd,
                    Some(flag),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = st
                    .svc
                    .db
                    .set_setting(TOPMOST_KEY, if st.topmost { "1" } else { "0" });
                let _ = InvalidateRect(Some(hwnd), None, false);
            } else if hit(&st.btn_main) {
                commands::widget::show_main(&st.app);
            } else if hit(&st.btn_sort) {
                // 排序三态切换：默认(—) → 升序(▲) → 降序(▼)，气泡面板同步刷新
                let cur = st
                    .svc
                    .db
                    .get_setting(crate::services::SET_PANEL_SORT)
                    .unwrap_or_default();
                let next = cycle_panel_sort(&cur);
                let _ = st
                    .svc
                    .db
                    .set_setting(crate::services::SET_PANEL_SORT, next);
                reload(st);
                let _ = InvalidateRect(Some(hwnd), None, false);
                crate::tray_badge::notify_badge_reload();
            }
            LRESULT(0)
        }
        WM_SIZING => {
            // 拖拽调大小过程中实时把窗口尺寸同步进 custom_*（物理→逻辑），
            // paint/行数/滚轮区间全程跟手，避免拖拽中按旧尺寸绘制的撕裂与错位
            if lp.0 != 0 && !ptr.is_null() {
                let st = &mut *ptr;
                let r = &*(lp.0 as *const RECT);
                let dpi = st.dpi.max(96) as i32;
                st.custom_w = ((r.right - r.left) * 96 / dpi).max(1);
                st.custom_h = ((r.bottom - r.top) * 96 / dpi).max(1);
                // 拖拽中摘掉 WS_EX_LAYERED：分层窗口逐帧整面重合成，调大小会卡成幻灯片；
                // 普通窗口走标准重绘路径跟手得多，松手后恢复分层与透明度
                if !st.sizing {
                    st.sizing = true;
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
                }
            }
            LRESULT(1)
        }
        WM_EXITSIZEMOVE => {
            // 拖动/调整结束即持久化位置与尺寸（不等到关闭，避免异常退出丢状态）
            if !ptr.is_null() {
                let st = &mut *ptr;
                save_position(hwnd, st);
                // 把物理尺寸写回逻辑尺寸，供 visible_maxes 动态算行数
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r).is_ok() {
                    let w = (r.right - r.left) * 96 / st.dpi.max(96) as i32;
                    let h = (r.bottom - r.top) * 96 / st.dpi.max(96) as i32;
                    st.custom_w = w;
                    st.custom_h = h;
                    save_size(hwnd, st);
                }
                // 恢复分层窗口与整体透明度
                if st.sizing {
                    st.sizing = false;
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), st.alpha, LWA_ALPHA);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // 账号多时滚轮滚动分组列表（平台 / AI 工具各自独立偏移）
            if ptr.is_null() {
                return LRESULT(0);
            }
            let st = &mut *ptr;
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
            if delta == 0 {
                return LRESULT(0);
            }
            // lp 为屏幕坐标，需转客户区
            let mut pt = POINT {
                x: (lp.0 & 0xFFFF) as u16 as i32,
                y: ((lp.0 >> 16) & 0xFFFF) as u16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let (p_top, p_bottom, e_top, e_bottom) = section_ranges(st, rc.bottom - rc.top);
            // 一格滚轮 = 120；每次至少滚 1 行
            let rows = (delta.unsigned_abs() as isize / 120).max(1);
            let step = if delta > 0 { -rows } else { rows };
            let mut scrolled = false;
            let (max_p, max_e) = visible_maxes(st, rc.bottom - rc.top);
            if pt.y >= p_top && pt.y < p_bottom {
                let max_off = st.platform.len().saturating_sub(max_p) as isize;
                if max_off > 0 {
                    st.scroll_p = (st.scroll_p as isize + step).clamp(0, max_off) as usize;
                    scrolled = true;
                }
            } else if pt.y >= e_top && pt.y < e_bottom {
                let max_off = st.external.len().saturating_sub(max_e) as isize;
                if max_off > 0 {
                    st.scroll_e = (st.scroll_e as isize + step).clamp(0, max_off) as usize;
                    scrolled = true;
                }
            }
            if scrolled {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wp.0 == TIMER_RELOAD as usize && !ptr.is_null() {
                let st = &mut *ptr;
                // 数据指纹未变则跳过重绘/重设透明度：30s tick 只做微秒级 DB 读
                if reload(st) {
                    // 行数可能变化（新增账号/工具），高度跟着走，否则底部会被裁掉
                    resize_to_content(hwnd, st);
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), st.alpha, LWA_ALPHA);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            if wp.0 == TIMER_AUTOREFRESH as usize && !ptr.is_null() {
                let st = &mut *ptr;
                // widget.refresh_secs（0 = 关闭），到期自动刷一轮积分
                let interval = st
                    .svc
                    .db
                    .get_setting("widget.refresh_secs")
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|n| n.clamp(0, 3600))
                    .unwrap_or(300);
                if interval > 0 {
                    let last: Option<i64> = st
                        .svc
                        .db
                        .get_setting("widget.last_refresh_at")
                        .and_then(|s| s.parse().ok());
                    let now_ts = chrono::Utc::now().timestamp();
                    let due = match last {
                        Some(t) => now_ts - t >= interval as i64,
                        None => true,
                    };
                    if due {
                        let _ = st.svc.db.set_setting("widget.last_refresh_at", &now_ts.to_string());
                        spawn_refresh(st.app.clone(), hwnd.0 as isize);
                    }
                }
            }
            LRESULT(0)
        }
        m if m == WM_RELOAD_DONE => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                st.busy = false;
                reload(st);
                resize_to_content(hwnd, st);
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), st.alpha, LWA_ALPHA);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        m if m == WM_RESET_SIZE => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                st.custom_w = 0;
                st.custom_h = 0;
                let _ = st.svc.db.set_setting(SIZE_KEY, "");
                resize_to_content(hwnd, st);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !ptr.is_null() {
                paint(hwnd, hdc, &mut *ptr);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_DPICHANGED => {
            if ptr.is_null() {
                return LRESULT(0);
            }
            let st = &mut *ptr;
            st.dpi = (wp.0 & 0xFFFF).max(96) as u32;
            st.rebuild_fonts();
            if lp.0 != 0 {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    content_width(st),
                    content_height(st),
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }
        WM_CLOSE => {
            if !ptr.is_null() {
                save_position(hwnd, &*ptr);
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), TIMER_RELOAD);
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn paint(hwnd: HWND, hdc: HDC, st: &mut WidgetState) {
    // WS_POPUP 无非客户区：客户区即窗口尺寸。
    // 用实时窗口尺寸（而非 content_*）绘制：拖拽调大小全程尺寸正确，不撕裂
    let mut wrc = RECT::default();
    let _ = GetClientRect(hwnd, &mut wrc);
    let w = (wrc.right - wrc.left).max(1);
    let h = (wrc.bottom - wrc.top).max(1);
    let (max_p, max_e) = visible_maxes(st, h);

    // 双缓冲（缓存位图：拖拽调大小时高频重绘，避免每帧分配/释放）
    let need_buf = match &st.paint_buf {
        Some(b) => b.w != w || b.h != h,
        None => true,
    };
    if need_buf {
        let dc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        st.paint_buf = Some(PaintBuf { dc, bmp, w, h });
    }
    let buf = st.paint_buf.as_ref().unwrap();
    let mem = buf.dc;
    let old_bmp = SelectObject(mem, buf.bmp.into());

    let title_h = scale(TITLE_H, st.dpi);
    let foot_h = scale(FOOT_H, st.dpi);
    let pad = scale(PAD, st.dpi);
    let row_h = scale(ROW_H, st.dpi);
    let sec_h = scale(SECTION_H, st.dpi);

    let full = RECT { left: 0, top: 0, right: w, bottom: h };
    let th = &st.theme;

    // 背景（整窗主题底色，与前端同款"卡片浮于底色"的层次感）
    fill(mem, &full, th.bg);

    // 自定义背景图：等比覆盖居中（object-fit: cover），与背景编辑器预览取景一致，不拉伸变形。
    // 遮罩已由编辑器烘焙进图片（所见即所得），此处不再叠运行时遮罩
    if let Some(bgimg) = &st.bg {
        let bg_dc = CreateCompatibleDC(Some(hdc));
        let old_bg = SelectObject(bg_dc, bgimg.hbmp.into());
        let blend_full = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let (bw, bh) = (bgimg.w.max(1) as f64, bgimg.h.max(1) as f64);
        let s = (w as f64 / bw).max(h as f64 / bh);
        let dw = (bw * s).round() as i32;
        let dh = (bh * s).round() as i32;
        let _ = AlphaBlend(
            mem,
            (w - dw) / 2,
            (h - dh) / 2,
            dw,
            dh,
            bg_dc,
            0,
            0,
            bgimg.w,
            bgimg.h,
            blend_full,
        );
        SelectObject(bg_dc, old_bg);
        let _ = DeleteDC(bg_dc);
    }

    // —— 标题栏：主题底色 + logo + 标题 + 关闭按钮，底部一条强调色细线 ——
    let tr = RECT { left: 0, top: 0, right: w, bottom: title_h };
    let mut text_left = pad;
    if let Some(logo) = &st.logo {
        let ls = scale(20, st.dpi);
        let lx = pad;
        let ly = (title_h - ls) / 2;
        let logo_dc = CreateCompatibleDC(Some(hdc));
        let old_logo = SelectObject(logo_dc, logo.hbmp.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = AlphaBlend(mem, lx, ly, ls, ls, logo_dc, 0, 0, logo.size, logo.size, blend);
        SelectObject(logo_dc, old_logo);
        let _ = DeleteDC(logo_dc);
        text_left = pad + ls + scale(8, st.dpi);
    }
    let mut ttr = RECT { left: text_left, top: 0, right: tr.right, bottom: tr.bottom };
    text(mem, "AgkeHub", &mut ttr, st.font_title, th.text, DT_LEFT);

    // 关闭按钮（×）：圆角小方块，悬停高亮
    let bw = scale(30, st.dpi);
    let mut cr = tr;
    cr.right -= 6;
    cr.left = cr.right - bw;
    cr.top = (title_h - scale(26, st.dpi)) / 2;
    cr.bottom = cr.top + scale(26, st.dpi);
    st.btn_close = cr;
    if st.hover == HOVER_CLOSE {
        round_fill(mem, &cr, scale(6, st.dpi), hover_color(th.panel, th.light), COLORREF(0));
    }
    let mut cx = cr;
    text(mem, "×", &mut cx, st.font_title, th.text, DT_CENTER);

    // 强调色细线（标题分隔，对应前端 topbar 的 accent 下划线）
    let strip = RECT { left: 0, top: title_h - scale(2, st.dpi), right: w, bottom: title_h };
    fill(mem, &strip, th.accent);

    let mut y = title_h + pad / 2;

    // 卡片填充（自定义颜色/透明度在 reload 已解析；半透明由 round_fill_alpha 真正透出背景）
    let card_c = card_base(th, st.card_color);
    let card_alpha = st.card_alpha;

    // 排序切换小图标（首组标题行右侧）：▲ 升序 / ▼ 降序 / — 默认（panel.sort 三态循环）
    {
        let mode = st
            .svc
            .db
            .get_setting(crate::services::SET_PANEL_SORT)
            .unwrap_or_default();
        let mut sort_r = RECT {
            left: w - pad - scale(24, st.dpi),
            top: y,
            right: w - pad,
            bottom: y + sec_h,
        };
        st.btn_sort = sort_r;
        if st.hover == HOVER_SORT {
            round_fill(mem, &sort_r, scale(6, st.dpi), hover_color(th.panel, th.light), COLORREF(0));
        }
        text(
            mem,
            sort_glyph(&mode),
            &mut sort_r,
            st.font_body,
            th.accent,
            DT_CENTER,
        );
    }

    draw_section(
        mem, w, pad, sec_h, row_h, st.dpi, st.font_small, st.font_body, th, card_c, card_alpha,
        "平台账号积分", &st.platform, max_p, st.scroll_p, &mut y,
        st.text_override.unwrap_or(th.accent),
    );
    draw_section(
        mem, w, pad, sec_h, row_h, st.dpi, st.font_small, st.font_body, th, card_c, card_alpha,
        "AI 工具余额", &st.external, max_e, st.scroll_e, &mut y,
        st.text_override.unwrap_or(th.accent),
    );

    // 更新时间（按钮区上方右侧，次要色）
    let mut ur = RECT { left: 0, top: y, right: w - pad, bottom: y + sec_h };
    text(mem, &format!("更新于 {}", st.updated), &mut ur, st.font_small, th.sub, DT_RIGHT);

    // 底部按钮（圆角，与前端按钮同款观感）：刷新 | 置顶切换 | 主窗
    let gap = scale(6, st.dpi);
    let btn_w = (w - pad * 2 - gap * 2) / 3;
    let bh = foot_h - scale(10, st.dpi);
    let mut r1 = RECT {
        left: pad,
        top: h - foot_h + 5,
        right: pad + btn_w,
        bottom: h - foot_h + 5 + bh,
    };
    st.btn_refresh = r1;
    // 刷新按钮：与卡片同款（卡片基色+透明度+字体色）；刷新中降级为次要文字
    let label = if st.busy { "刷新中…" } else { "⟳ 刷新" };
    let refresh_hover = st.hover == HOVER_REFRESH;
    let refresh_c = if refresh_hover { hover_color(card_c, th.light) } else { card_c };
    card_button(
        mem, label, &mut r1, st.font_body, scale(7, st.dpi),
        refresh_c, card_alpha, th.border,
        if st.busy { th.sub } else { th.text },
    );

    // 置顶切换按钮：显示当前状态，点击切换（卡片同款）
    let mut r2 = RECT {
        left: r1.right + gap,
        top: r1.top,
        right: r1.right + gap + btn_w,
        bottom: r1.bottom,
    };
    st.btn_pin = r2;
    let pin_label = if st.topmost { "取消置顶" } else { "置顶" };
    let pin_c = if st.hover == HOVER_PIN { hover_color(card_c, th.light) } else { card_c };
    card_button(mem, pin_label, &mut r2, st.font_body, scale(7, st.dpi), pin_c, card_alpha, th.border, th.text);

    let mut r3 = RECT {
        left: r2.right + gap,
        top: r1.top,
        right: r2.right + gap + btn_w,
        bottom: r1.bottom,
    };
    st.btn_main = r3;
    let main_c = if st.hover == HOVER_MAIN { hover_color(card_c, th.light) } else { card_c };
    card_button(mem, "▣ 主窗", &mut r3, st.font_body, scale(7, st.dpi), main_c, card_alpha, th.border, th.text);

    // 外边框（细，主题边色）。必须画进缓冲位图：画在 hdc 上会被下方 BitBlt 整体覆盖，
    // 导致实际窗口从未显示外边框（与编辑器预览不一致）
    frame(mem, &full, th.border);

    let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
    SelectObject(mem, old_bmp);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_section(
    hdc: HDC,
    w: i32,
    pad: i32,
    sec_h: i32,
    row_h: i32,
    dpi: u32,
    font_small: HFONT,
    font_body: HFONT,
    th: &WidgetTheme,
    card_c: COLORREF,
    card_alpha: u8,
    label: &str,
    rows: &[(String, String, String)],
    max: usize,
    offset: usize,
    y: &mut i32,
    val_color: COLORREF,
) {
    // 分组标题：强调色圆点 + 文字（对应前端侧边栏的 active 圆点风格）
    let dot = scale(6, dpi);
    let dot_r = RECT {
        left: pad,
        top: *y + (sec_h - dot) / 2,
        right: pad + dot,
        bottom: *y + (sec_h - dot) / 2 + dot,
    };
    let brush = CreateSolidBrush(th.accent);
    let old_brush = SelectObject(hdc, brush.into());
    let _ = Ellipse(hdc, dot_r.left, dot_r.top, dot_r.right, dot_r.bottom);
    SelectObject(hdc, old_brush);
    let _ = DeleteObject(brush.into());
    let mut lr = RECT {
        left: pad + dot + scale(6, dpi),
        top: *y,
        right: w - pad,
        bottom: *y + sec_h,
    };
    text(hdc, label, &mut lr, font_small, th.sub, DT_LEFT);
    *y += sec_h;
    if rows.is_empty() {
        let mut er = RECT { left: pad + 4, top: *y, right: w - pad, bottom: *y + row_h };
        text(hdc, "暂无数据", &mut er, font_body, th.sub, DT_LEFT);
        *y += row_h + pad / 2;
        return;
    }
    let shown = max.min(rows.len().saturating_sub(offset));
    let ls = scale(16, dpi);
    for (name, val, pid) in rows.iter().skip(offset).take(shown) {
        let rr = RECT { left: pad, top: *y, right: w - pad, bottom: *y + row_h };
        // 圆角行卡片：支持自定义颜色/不透明度（默认面板色 + 细边框），半透明真正透出背景
        round_fill_alpha(hdc, &rr, scale(6, dpi), card_c, th.border, card_alpha);
        // 平台 logo：行卡片左端，垂直居中（外部余额行无 logo，仅留同样缩进对齐）
        if let Some(key) = logo_key(pid) {
            if let Some(bmp) = platform_logos().get(key) {
                let ly = *y + (row_h - ls) / 2;
                let logo_dc = CreateCompatibleDC(Some(hdc));
                let old_logo = SelectObject(logo_dc, bmp.hbmp.into());
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = AlphaBlend(
                    hdc,
                    pad + 10,
                    ly,
                    ls,
                    ls,
                    logo_dc,
                    0,
                    0,
                    bmp.w,
                    bmp.h,
                    blend,
                );
                SelectObject(logo_dc, old_logo);
                let _ = DeleteDC(logo_dc);
            }
        }
        // 名字左列 + 积分右对齐列（与原版一致：名字与积分之间留白，不贴在一起）。
        // 名字列上限再钳到积分列左侧，长名字不会压到积分
        let mut nr = rr;
        nr.left += 10 + ls + scale(6, dpi);
        nr.right = (nr.left + scale(NAME_COL_W, dpi)).min(rr.right - 10 - scale(VALUE_COL_W, dpi) - scale(4, dpi));
        text(hdc, name, &mut nr, font_body, th.text, DT_LEFT | DT_END_ELLIPSIS);
        let mut vr = rr;
        vr.right -= 10;
        vr.left = vr.right - scale(VALUE_COL_W, dpi);
        text(hdc, val, &mut vr, font_body, val_color, DT_RIGHT);
        *y += row_h + scale(ROW_GAP, dpi);
    }
    if rows.len() > max {
        let mut er = RECT { left: pad + 4, top: *y, right: w - pad, bottom: *y + row_h };
        let end = (offset + shown).min(rows.len());
        let more = if offset == 0 {
            format!("…还有 {} 个 · 滚轮查看更多", rows.len() - shown)
        } else {
            format!("↕ 第 {}-{}/{} · 滚轮滚动", offset + 1, end, rows.len())
        };
        text(hdc, &more, &mut er, font_small, th.sub, DT_LEFT);
        *y += row_h;
    }
    *y += pad / 2;
}

pub(crate) unsafe fn fill(hdc: HDC, r: &RECT, c: COLORREF) {
    let brush = CreateSolidBrush(c);
    FillRect(hdc, r, brush);
    // FillRect 用完即可释放（FillRect 是即时绘制的，不持有画刷）
    let _ = DeleteObject(brush.into());
}

/// 画 1px 边框（画刷即时释放，避免每次重绘泄漏 GDI 对象）
pub(crate) unsafe fn frame(hdc: HDC, r: &RECT, c: COLORREF) {
    let brush = CreateSolidBrush(c);
    let _ = FrameRect(hdc, r, brush);
    let _ = DeleteObject(brush.into());
}

/// 解析 #RRGGBB → COLORREF（0x00BBGGRR）
pub(crate) fn parse_color_ref(s: &str) -> Option<COLORREF> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some(COLORREF(((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF)))
}

/// 按不透明度把前景色向背景色混合（模拟半透明卡片）
pub(crate) fn blend_color(fg: COLORREF, bg: COLORREF, alpha: u8) -> COLORREF {
    if alpha >= 255 {
        return fg;
    }
    let a = alpha as u32;
    let ia = 255 - a;
    let (fr, fgn, fb) = (fg.0 & 0xFF, (fg.0 >> 8) & 0xFF, (fg.0 >> 16) & 0xFF);
    let (br, bgn, bb) = (bg.0 & 0xFF, (bg.0 >> 8) & 0xFF, (bg.0 >> 16) & 0xFF);
    COLORREF(
        ((fr * a + br * ia) / 255)
            | (((fgn * a + bgn * ia) / 255) << 8)
            | (((fb * a + bb * ia) / 255) << 16),
    )
}

/// 圆角填充（填充 + 边框一体的 RoundRect，对应前端卡片观感；border 为 0 则用填充色描边即无边效果）
pub(crate) unsafe fn round_fill(hdc: HDC, r: &RECT, radius: i32, fill_c: COLORREF, border_c: COLORREF) {
    let brush = CreateSolidBrush(fill_c);
    let pen = CreatePen(PS_SOLID, 1, if border_c.0 == 0 { fill_c } else { border_c });
    let old_brush = SelectObject(hdc, brush.into());
    let old_pen = SelectObject(hdc, pen.into());
    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(pen.into());
    let _ = DeleteObject(brush.into());
}

/// 半透明圆角卡片：用 32bpp DIB + AlphaBlend 把半透明卡片真正叠加到已绘制的背景图上，
/// 让调低不透明度时卡片透出背景（而非预混成纯主题色）。alpha >= 255 走快速 round_fill。
pub(crate) unsafe fn round_fill_alpha(
    hdc: HDC,
    r: &RECT,
    radius: i32,
    fill_c: COLORREF,
    border_c: COLORREF,
    alpha: u8,
) {
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w <= 0 || h <= 0 || alpha >= 255 {
        round_fill(hdc, r, radius, fill_c, border_c);
        return;
    }
    let rad = radius.max(1);
    let (fr, fg, fb) = (fill_c.0 & 0xFF, (fill_c.0 >> 8) & 0xFF, (fill_c.0 >> 16) & 0xFF);
    // 圆角矩形包含测试：核心矩形恒真，四角到圆心距离判断
    let in_rr = |x: i32, y: i32, rad: i32| -> bool {
        let cx = if x < rad { rad } else if x >= w - rad { w - rad - 1 } else { x };
        let cy = if y < rad { rad } else if y >= h - rad { h - rad - 1 } else { y };
        let dx = x - cx;
        let dy = y - cy;
        dx * dx + dy * dy <= rad * rad
    };
    let mut px = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h {
        for x in 0..w {
            if !in_rr(x, y, rad) {
                continue;
            }
            // 整体为填充（半透明预乘）；描边统一在 AlphaBlend 后用 GDI 画笔重描，
            // 之前在 DIB 里画 1px 环带在实际渲染中过细易被背景吃掉，与预览不一致
            let a = alpha as u32;
            let (cr, cg, cb, ca) = (
                (fr * a / 255) as u32,
                (fg * a / 255) as u32,
                (fb * a / 255) as u32,
                alpha,
            );
            let i = ((y * w + x) * 4) as usize;
            px[i] = cb as u8;
            px[i + 1] = cg as u8;
            px[i + 2] = cr as u8;
            px[i + 3] = ca as u8;
        }
    }
    let hdc_screen = GetDC(None);
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB.0;
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let hbmp = CreateDIBSection(Some(hdc_screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
    ReleaseDC(None, hdc_screen);
    let Ok(hbmp) = hbmp else { return; };
    if bits.is_null() {
        let _ = DeleteObject(hbmp.into());
        return;
    }
    std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
    let dc = CreateCompatibleDC(Some(hdc));
    let old = SelectObject(dc, hbmp.into());
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = AlphaBlend(hdc, r.left, r.top, w, h, dc, 0, 0, w, h, blend);
    SelectObject(dc, old);
    let _ = DeleteDC(dc);
    let _ = DeleteObject(hbmp.into());
    // 描边：GDI 画笔 1px 重描（NULL_BRUSH 只画边不填底），保证与预览一致清晰可见
    let pen = CreatePen(PS_SOLID, 1, border_c);
    let old_pen = SelectObject(hdc, pen.into());
    let null_brush = GetStockObject(NULL_BRUSH);
    let old_brush = SelectObject(hdc, null_brush);
    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(pen.into());
}

/// 卡片填充基色（不预混，供 round_fill_alpha 用）：自定义颜色，默认主题面板色
pub(crate) fn card_base(th: &WidgetTheme, card_color: Option<COLORREF>) -> COLORREF {
    card_color.unwrap_or(th.panel)
}

pub(crate) unsafe fn text(hdc: HDC, s: &str, r: &mut RECT, font: HFONT, color: COLORREF, fmt: DRAW_TEXT_FORMAT) {
    // 空字符串必须跳过：空 Vec 的 as_ptr() 是悬空指针，DrawTextW 会解引用导致进程崩溃（闪退）
    if s.is_empty() {
        return;
    }
    let old = SelectObject(hdc, font.into());
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT);
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut wide, r, fmt | DT_SINGLELINE | DT_VCENTER);
    let _ = SelectObject(hdc, old);
}

/// 卡片同款按钮：卡片基色 + 卡片透明度 + 边框 + 字体色，随背景编辑器的
/// 卡片颜色/不透明度/字体颜色设置一起变化（半透明真正透出背景）
pub(crate) unsafe fn card_button(
    hdc: HDC,
    s: &str,
    r: &mut RECT,
    font: HFONT,
    radius: i32,
    card_c: COLORREF,
    card_alpha: u8,
    border: COLORREF,
    fg: COLORREF,
) {
    round_fill_alpha(hdc, r, radius, card_c, border, card_alpha);
    text(hdc, s, r, font, fg, DT_CENTER);
}
