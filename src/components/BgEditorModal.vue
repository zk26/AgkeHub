<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import Modal from "./Modal.vue";
import PlatformLogo from "./PlatformLogo.vue";
import stickerNeon from "../assets/art/sticker-neon.png";
import stickerFire from "../assets/art/sticker-fire.png";
import stickerKmi from "../assets/art/sticker-kmi.png";
import stickerTech from "../assets/art/sticker-tech.png";
import stickerMinimal from "../assets/art/sticker-minimal.png";
import stickerForest from "../assets/art/sticker-forest.png";
import stickerGold from "../assets/art/sticker-gold.png";

/// 背景图编辑弹窗：平移缩放裁剪 + 实时预览 + 字体色 / 卡片颜色 / 卡片透明度 / 背景遮罩。
/// 预览与实际面板所见即所得：
/// - 遮罩在保存时烘焙进 PNG（实际面板不再叠运行时遮罩）
/// - 实际面板按等比覆盖居中显示烘焙图，与预览取景一致
/// - mock 按原生 GDI 绘制的固定坐标系 1:1 建模（小插件 296 逻辑宽、气泡面板 430×560），
///   transform: scale() 缩放到预览框，颜色取自 widget_native::theme_palette / tray_badge::dark_theme
const props = defineProps<{
  imgSrc: string;
  /// widget = 桌面小插件预览；bubble = 余额气泡详情面板预览
  target: "widget" | "bubble";
  /// 预览框宽高比 = 实际面板当前宽/高（气泡固定 430/560，小插件按 widget.size）
  aspect: number;
  textColor: string;
  cardColor: string;
  cardAlpha: number;
  /// 面板当前真实渲染数据（与原生窗口同源；null 时退回示例数据）
  preview: import("../api").PanelPreviewData | null;
}>();

const emit = defineEmits<{
  apply: [
    payload: {
      bgB64: string;
      textColor: string;
      cardColor: string;
      cardAlpha: number;
    },
  ];
  close: [];
}>();

/// 当前主题 id（优先后端回传的 widget.theme，其次 body[data-theme]）
const themeId = props.preview?.theme_id || document.body.dataset.theme || "deep";

// —— 编辑态 ——
const zoom = ref(1);
const panX = ref(0);
const panY = ref(0);
const text = ref(props.textColor);
const card = ref(props.cardColor);
const alpha = ref(props.cardAlpha);
/// 背景遮罩不透明度（烘焙进图片；150 ≈ 旧版运行时遮罩观感）
const mask = ref(150);
const boxRef = ref<HTMLDivElement | null>(null);
const imgEl = ref<HTMLImageElement | null>(null);
const natural = ref({ w: 0, h: 0 });
/// 预览框实测尺寸（img 绝对定位换算用）
const boxSize = ref({ w: 0, h: 0 });
const busy = ref(false);

/// 遮罩颜色在下方主题调色板声明后取值（= 面板底色，烘焙进图片）

function onImgLoad() {
  const el = imgEl.value;
  if (el) natural.value = { w: el.naturalWidth, h: el.naturalHeight };
  const box = boxRef.value;
  if (box) boxSize.value = { w: box.clientWidth, h: box.clientHeight };
  if (el) autoTrimBars(el);
}

/// 自动裁掉四周纯色留白边（letterbox 黑/白边）：烘焙图不再带入难看的色带。
/// 裁剪后写回 img.src，重新触发 load；第二遍检测不到明显留白即停止（无死循环）
let trimmed = false;
function autoTrimBars(img: HTMLImageElement) {
  if (trimmed) return;
  const w = img.naturalWidth;
  const h = img.naturalHeight;
  if (!w || !h || w * h > 6_000_000) return;
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const ctx = c.getContext("2d", { willReadFrequently: true });
  if (!ctx) return;
  ctx.drawImage(img, 0, 0);
  let data: Uint8ClampedArray;
  try {
    data = ctx.getImageData(0, 0, w, h).data;
  } catch {
    return;
  }
  const tol = 20;
  const rowUniform = (y: number) => {
    let r0 = 255, g0 = 255, b0 = 255, r1 = 0, g1 = 0, b1 = 0;
    for (let x = 0; x < w; x++) {
      const i = (y * w + x) * 4;
      if (data[i + 3] < 8) continue;
      r0 = Math.min(r0, data[i]); r1 = Math.max(r1, data[i]);
      g0 = Math.min(g0, data[i + 1]); g1 = Math.max(g1, data[i + 1]);
      b0 = Math.min(b0, data[i + 2]); b1 = Math.max(b1, data[i + 2]);
    }
    return r1 - r0 + (g1 - g0) + (b1 - b0) <= tol * 3;
  };
  const colUniform = (x: number) => {
    let r0 = 255, g0 = 255, b0 = 255, r1 = 0, g1 = 0, b1 = 0;
    for (let y = 0; y < h; y++) {
      const i = (y * w + x) * 4;
      if (data[i + 3] < 8) continue;
      r0 = Math.min(r0, data[i]); r1 = Math.max(r1, data[i]);
      g0 = Math.min(g0, data[i + 1]); g1 = Math.max(g1, data[i + 1]);
      b0 = Math.min(b0, data[i + 2]); b1 = Math.max(b1, data[i + 2]);
    }
    return r1 - r0 + (g1 - g0) + (b1 - b0) <= tol * 3;
  };
  let top = 0, bottom = h - 1, left = 0, right = w - 1;
  while (top < bottom && rowUniform(top)) top++;
  while (bottom > top && rowUniform(bottom)) bottom--;
  while (left < right && colUniform(left)) left++;
  while (right > left && colUniform(right)) right--;
  // 四边都几乎没有留白（<4% 或 <4px）→ 无需裁剪
  if (top < 4 && left < 4 && h - 1 - bottom < 4 && w - 1 - right < 4) return;
  if (right - left < 8 || bottom - top < 8) return;
  const cw = right - left + 1;
  const ch = bottom - top + 1;
  const c2 = document.createElement("canvas");
  c2.width = cw;
  c2.height = ch;
  const ctx2 = c2.getContext("2d");
  if (!ctx2) return;
  ctx2.drawImage(c, left, top, cw, ch, 0, 0, cw, ch);
  trimmed = true;
  img.src = c2.toDataURL("image/png");
}

/// 覆盖填充缩放（object-fit: cover 的比例）
function coverScale(boxW: number, boxH: number) {
  const { w, h } = natural.value;
  if (!w || !h) return 1;
  return Math.max(boxW / w, boxH / h);
}

function maxPan() {
  const box = boxRef.value;
  if (!box) return { x: 0, y: 0 };
  const s0 = coverScale(box.clientWidth, box.clientHeight);
  return {
    x: Math.max(0, (natural.value.w * s0 * zoom.value - box.clientWidth) / 2),
    y: Math.max(0, (natural.value.h * s0 * zoom.value - box.clientHeight) / 2),
  };
}

function clampPan() {
  const m = maxPan();
  panX.value = Math.max(-m.x, Math.min(m.x, panX.value));
  panY.value = Math.max(-m.y, Math.min(m.y, panY.value));
}

function onZoomInput(e: Event) {
  zoom.value = Number((e.target as HTMLInputElement).value);
  clampPan();
}

// —— 拖动平移 ——
let dragging = false;
let lastX = 0;
let lastY = 0;

function onPointerDown(e: PointerEvent) {
  dragging = true;
  lastX = e.clientX;
  lastY = e.clientY;
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
}
function onPointerMove(e: PointerEvent) {
  if (!dragging) return;
  panX.value += e.clientX - lastX;
  panY.value += e.clientY - lastY;
  lastX = e.clientX;
  lastY = e.clientY;
  clampPan();
}
function onPointerUp() {
  dragging = false;
}
onBeforeUnmount(() => {
  dragging = false;
});

function resetView() {
  zoom.value = 1;
  panX.value = 0;
  panY.value = 0;
}

// —— 预览样式：整图按 cover 比例绝对定位，拖拽是整图滑动，永不露黑边 ——
//（旧实现对 box 大小的 img 做 transform，平移会把容器底色拖出来 = 黑边）
const imgStyle = computed(() => {
  const { w, h } = natural.value;
  const box = boxSize.value;
  if (!w || !h || !box.w || !box.h) return { visibility: "hidden" as const };
  const s0 = Math.max(box.w / w, box.h / h);
  const dw = w * s0 * zoom.value;
  const dh = h * s0 * zoom.value;
  return {
    width: `${dw}px`,
    height: `${dh}px`,
    left: `calc(50% - ${dw / 2}px + ${panX.value}px)`,
    top: `calc(50% - ${dh / 2}px + ${panY.value}px)`,
  };
});

function rgba(hexOrEmpty: string, a: number): string {
  let hex = (hexOrEmpty || "#2A1F33").replace("#", "");
  if (hex.length !== 6) hex = "2A1F33";
  const r = parseInt(hex.slice(0, 2), 16);
  const g = parseInt(hex.slice(2, 4), 16);
  const b = parseInt(hex.slice(4, 6), 16);
  return `rgba(${r},${g},${b},${Math.max(0, Math.min(1, a / 255))})`;
}

const maskStyle = computed(() => ({
  background: rgba(maskColor.value, mask.value),
}));

// ============================================================
// 原生渲染 1:1 建模（对齐 widget_native.rs / tray_badge.rs）
// ============================================================

/// 镜像 widget_native::theme_palette（COLORREF 按 BBGGRR 已转成 #RRGGBB）
interface Pal {
  bg: string;
  panel: string;
  accent: string;
  text: string;
  sub: string;
  border: string;
  btn: string;
}
const WIDGET_PALETTES: Record<string, Pal> = {
  fire: { bg: "#fff8f3", panel: "#ffe9dc", accent: "#ea580c", text: "#3d2820", sub: "#a1806f", border: "#f0d9c8", btn: "#ffddc9" },
  ember: { bg: "#15120f", panel: "#241d16", accent: "#f97316", text: "#fff3ea", sub: "#b39a86", border: "#38302a", btn: "#2e251c" },
  cute: { bg: "#fdf2f6", panel: "#fce0ea", accent: "#ec4899", text: "#4a2436", sub: "#b38098", border: "#f3cfdf", btn: "#fad4e4" },
  tech: { bg: "#0b0f1d", panel: "#131b31", accent: "#38bdf8", text: "#eaf6ff", sub: "#8fa3c0", border: "#1f2c4d", btn: "#1a2647" },
  minimal: { bg: "#fafafa", panel: "#f0f0f0", accent: "#475569", text: "#1f2937", sub: "#9ca3af", border: "#e2e2e2", btn: "#e8eaee" },
  forest: { bg: "#0d1a13", panel: "#16281e", accent: "#22c55e", text: "#eafff3", sub: "#93b8a4", border: "#24402f", btn: "#1d3527" },
  gold: { bg: "#12110e", panel: "#201d15", accent: "#d4a017", text: "#fff8e6", sub: "#b3a684", border: "#3a3423", btn: "#2e2918" },
  deep: { bg: "#0a0e27", panel: "#141a3a", accent: "#4f7cff", text: "#eef1ff", sub: "#9aa3c7", border: "#262e55", btn: "#1c2347" },
};
const wPal = computed(() => WIDGET_PALETTES[themeId] ?? WIDGET_PALETTES.deep);

/// 气泡配色跟随应用主题（bubble.theme_follow），关闭 = 固定深色玻璃
const bFollow = computed(() => props.preview?.bubble_theme_follow ?? false);

/// 遮罩颜色 = 面板底色（跟随模式取主题底色；气泡深色玻璃 #20141C）
const maskColor = computed(() => {
  if (props.target === "bubble") return bFollow.value ? wPal.value.bg : "#20141C";
  return WIDGET_PALETTES[themeId]?.bg ?? "#0a0e27";
});

/// 镜像 theme_sticker_key → 前端贴纸资产
const STICKERS: Record<string, string> = {
  fire: stickerFire,
  ember: stickerFire,
  cute: stickerKmi,
  tech: stickerTech,
  minimal: stickerMinimal,
  forest: stickerForest,
  gold: stickerGold,
};
const stickerSrc = STICKERS[themeId] ?? stickerNeon;

/// 次要色 = 主色 55% 暗度（对齐 themed() 的 sub 派生公式，整数截断与 Rust 一致）
function darken(hex: string): string {
  const h = hex.replace("#", "");
  const d = (i: number) =>
    Math.floor((parseInt(h.slice(i, i + 2), 16) * 55) / 100)
      .toString(16)
      .padStart(2, "0");
  return `#${d(0)}${d(2)}${d(4)}`;
}

// —— 小插件颜色（widget_native） ——
const wText = computed(() => (text.value ? text.value : wPal.value.text));
const wSub = computed(() => (text.value ? darken(text.value) : wPal.value.sub));
/// 卡片填充：rgba 真透明（透出背景图），与原生 round_fill_alpha 一致
const wCard = computed(() => rgba(card.value || wPal.value.panel, alpha.value));
/// 描边用 inset 阴影：与 round_fill_alpha 的内环一致，且不影响盒模型尺寸
const wCardStyle = computed(() => ({
  background: wCard.value,
  boxShadow: `inset 0 0 0 1px ${wPal.value.border}`,
}));

// —— 气泡面板颜色：跟随模式用主题调色板（细节色同 panel_detail_colors 派生），否则深色玻璃 ——
const B_DARK = {
  bg: "#20141C",
  panel: "#331F2A",
  accent: "#FF7FD0",
  text: "#FFFFFF",
  sub: "#B0A098",
  border: "#48323C",
  btn: "#482E3A",
  ring: "#38282E",
  bar: "#F0D830",
  barTrack: "#48343A",
  activeRow: "#523040",
  dotOff: "#605055",
};
const bPal = computed(() => {
  if (!bFollow.value) {
    // 编辑器必然在应用背景图：镜像原生 panel_detail_colors 的 bg-image 派生规则
    // （固定黄色百分比/深色轨道在浅色背景图上不可读 → 从字体色派生）
    const sub = text.value ? darken(text.value) : B_DARK.sub;
    return {
      ...B_DARK,
      sub,
      ring: sub,
      bar: B_DARK.accent,
      barTrack: sub,
      activeRow: B_DARK.panel,
      dotOff: sub,
    };
  }
  const p = wPal.value;
  return {
    bg: p.bg,
    panel: p.panel,
    accent: p.accent,
    text: p.text,
    sub: p.sub,
    border: p.border,
    btn: p.btn,
    ring: p.border,
    bar: p.accent,
    barTrack: p.border,
    activeRow: p.panel,
    dotOff: p.sub,
  };
});
const bText = computed(() => (text.value ? text.value : bPal.value.text));
const bSub = computed(() => (text.value ? darken(text.value) : bPal.value.sub));
const bCard = computed(() => rgba(card.value || bPal.value.panel, alpha.value));
const bCardStyle = computed(() => ({
  background: bCard.value,
  boxShadow: `inset 0 0 0 1px ${bPal.value.border}`,
}));
/// 活跃账号行高亮：半透明活跃底色透出背景 + accent 描边
/// （底色镜像原生 card_base：自定义卡片色优先，否则面板色）
const bActiveRow = computed(() => ({
  background: rgba(card.value || bPal.value.activeRow, alpha.value),
  boxShadow: `inset 0 0 0 1px ${bPal.value.accent}`,
}));

// —— mock 坐标系（96dpi 逻辑像素） ——
/// 小插件 = 真实窗口逻辑宽（widget_w，默认 296）；气泡面板 = 430×560（PANEL_W/H）
const MOCK_W = computed(() =>
  props.target === "bubble" ? 430 : props.preview?.widget_w || 296,
);
/// mock 逻辑高度 = 真实窗口逻辑高（widget_h）；气泡固定 560
const MOCK_H = computed(() =>
  props.target === "bubble"
    ? 560
    : props.preview?.widget_h || (MOCK_W.value ? MOCK_W.value / props.aspect : 425),
);
const mockScale = computed(() => {
  const bw = boxSize.value.w;
  if (!bw) return 0;
  return bw / MOCK_W.value;
});
const mockStyle = computed(() => {
  const s = mockScale.value;
  if (!s) return { display: "none" };
  return {
    width: `${MOCK_W.value}px`,
    height: `${MOCK_H.value}px`,
    transform: `scale(${s})`,
  };
});

// —— mock 数据：优先后端回传的真实面板数据，失败时退回示例数据 ——
/// 镜像 widget_native::visible_maxes：由窗口高度推导两组可见行数（96dpi 逻辑）
function visibleMaxes(nP: number, nE: number, winH: number): [number, number] {
  const rowH = 26, gap = 3, secH = 22, half = 5, titleH = 36, footH = 42;
  const skeleton = half + titleH + secH + footH + half + (secH + half) * 2;
  const need = (mp: number, me: number) => {
    const hp = nP > mp ? rowH : 0;
    const he = nE > me ? rowH : 0;
    const ep = nP === 0 ? rowH : 0;
    const ee = nE === 0 ? rowH : 0;
    return skeleton + (mp + me) * (rowH + gap) + hp + he + ep + ee;
  };
  let mp = Math.min(nP, 8), me = Math.min(nE, 5);
  if (need(mp, me) <= winH) {
    while (mp < nP && need(mp + 1, me) <= winH) mp++;
    while (me < nE && need(mp, me + 1) <= winH) me++;
    return [mp, me];
  }
  mp = Math.min(nP, 1);
  me = Math.min(nE, 1);
  for (;;) {
    let grew = false;
    if (mp < nP && need(mp + 1, me) <= winH) { mp++; grew = true; }
    if (me < nE && need(mp, me + 1) <= winH) { me++; grew = true; }
    if (!grew) break;
  }
  return [mp, me];
}

const WIDGET_FALLBACK: Array<{ name: string; value: string; platform_id: string }> = [
  { name: "教育号", value: "0 credits", platform_id: "workbuddy" },
  { name: "小号", value: "100 credits", platform_id: "workbuddy" },
  { name: "大号", value: "0 credits", platform_id: "workbuddy" },
  { name: "一只小可子", value: "50 credits", platform_id: "trae" },
  { name: "小可子", value: "200 credits", platform_id: "trae" },
  { name: "用户995281", value: "156.19 credits", platform_id: "trae" },
];
const WIDGET_EXT_FALLBACK: Array<{ name: string; value: string; platform_id: string }> = [
  { name: "DeepSeek主力号", value: "1.11 CNY", platform_id: "" },
  { name: "MIMO主号", value: "0.24 CNY", platform_id: "" },
];

/// 悬浮窗：两组可见行 + 溢出提示（与原生绘制同规则）
const widgetMock = computed(() => {
  const rows = props.preview?.widget_rows?.length ? props.preview.widget_rows : WIDGET_FALLBACK;
  const ext = props.preview?.widget_external?.length ? props.preview.widget_external : WIDGET_EXT_FALLBACK;
  const [mp, me] = visibleMaxes(rows.length, ext.length, MOCK_H.value || 425);
  return {
    rows: rows.slice(0, mp),
    rowHint: rows.length > mp ? `…还有 ${rows.length - mp} 个 · 滚轮查看更多` : "",
    ext: ext.slice(0, me),
    extHint: ext.length > me ? `…还有 ${ext.length - me} 个 · 滚轮查看更多` : "",
    updated: props.preview?.widget_updated || "更新于 --:--:--",
  };
});
const widgetUpdatedText = computed(() => {
  const t = widgetMock.value.updated;
  return t.startsWith("更新于") ? t : `更新于 ${t}`;
});
/// 积分数值颜色：字体色覆盖时跟随覆盖（对齐 draw_section val_color），否则 accent
const wValColor = computed(() => (text.value ? text.value : wPal.value.accent));
/// 名字列宽：对齐 draw_section（nr.left=42，nr.right=min(212, w-124)）
const wNameW = computed(() => Math.max(0, Math.min(212, MOCK_W.value - 124) - 42));
/// 排序图标（panel.sort 三态）：▲ 升序 / ▼ 降序 / — 默认
const sortGlyph = computed(() => {
  const m = props.preview?.panel_sort;
  return m === "asc" ? "▲" : m === "desc" ? "▼" : "—";
});
/// 置顶按钮文案跟随实际状态（对齐 pin_label）
const pinLabel = computed(() =>
  props.preview?.widget_topmost ? "取消置顶" : "置顶",
);

/// 气泡：账号列表固定显示 4 行 + 滚动提示（PANEL_LIST_MAX_ROWS = 4）
const bubbleMock = computed(() => {
  const rows = props.preview?.bubble_rows?.length
    ? props.preview.bubble_rows
    : [
        { name: "教育号", value: "0", platform_id: "workbuddy" },
        { name: "小号", value: "100", platform_id: "workbuddy" },
        { name: "大号", value: "0", platform_id: "workbuddy" },
        { name: "一只小可子", value: "50", platform_id: "trae" },
        { name: "小可子", value: "200", platform_id: "trae" },
        { name: "用户995281", value: "156.19", platform_id: "trae" },
        { name: "Viking002", value: "0.5", platform_id: "qoder" },
      ];
  const shown = Math.min(rows.length, 4);
  const listH = 30 + shown * 36 + 10;
  return {
    rows: rows.slice(0, shown),
    total: rows.length,
    shown,
    hint: rows.length > shown ? `▼ 还有 ${rows.length - shown} 个，滚轮滚动查看` : "",
    listH,
    footTop: 290 + listH + 10,
    /// 滚动条滑块高度 = 轨道高 × 可见比例（最小 12）
    thumbH: Math.max((listH - 40) * (shown / Math.max(rows.length, 1)), 12),
    activeIdx: (() => {
      const want = props.preview?.bubble_active_name;
      const idx = want ? rows.findIndex((r) => r.name === want) : -1;
      if (idx >= 0) return Math.min(idx, shown - 1);
      return rows.length ? 0 : -1;
    })(),
    activeName: props.preview?.bubble_active_name || rows[0]?.name || "暂无账号",
    pct: props.preview ? props.preview.bubble_active_pct : 32,
    cards: props.preview
      ? ([
          ["可用额度", props.preview.bubble_available, props.preview.bubble_active_pct],
          ["已用额度", props.preview.bubble_used, props.preview.bubble_used_pct],
          ["今日签到", props.preview.bubble_checked_text, props.preview.bubble_checked_pct],
        ] as Array<[string, string, number]>)
      : ([
          ["可用额度", "615 credits", 51],
          ["已用额度", "585 credits", 48],
          ["今日签到", "✓ 已签", 100],
        ] as Array<[string, string, number]>),
    updated: props.preview?.bubble_updated || "--:--",
  };
});

// —— 烘焙保存（遮罩一并烘焙进图片） ——
async function save() {
  const box = boxRef.value;
  const img = imgEl.value;
  if (!box || !img || !natural.value.w) return;
  busy.value = true;
  try {
    const bakeW = 512;
    const bakeH = Math.round(bakeW / props.aspect);
    const canvas = document.createElement("canvas");
    canvas.width = bakeW;
    canvas.height = bakeH;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Canvas 不可用");
    const s0 = coverScale(box.clientWidth, box.clientHeight);
    const k = bakeW / box.clientWidth;
    ctx.translate(bakeW / 2 + panX.value * k, bakeH / 2 + panY.value * k);
    // 烘焙画布是预览框的 k 倍：zoom 与图片尺寸都必须乘 k，否则烘焙结果是原图整幅铺开
    ctx.scale(zoom.value * k, zoom.value * k);
    ctx.drawImage(
      img,
      (-natural.value.w * s0) / 2,
      (-natural.value.h * s0) / 2,
      natural.value.w * s0,
      natural.value.h * s0,
    );
    // 遮罩烘焙进图片：实际面板直接铺这张图，与预览完全一致
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = rgba(maskColor.value, mask.value);
    ctx.fillRect(0, 0, bakeW, bakeH);
    const b64 = canvas.toDataURL("image/png").split(",")[1];
    if (b64.length > 1_500_000) {
      throw new Error("裁剪结果过大，请缩小缩放比例或换更简单的图片");
    }
    emit("apply", {
      bgB64: b64,
      textColor: text.value.trim(),
      cardColor: card.value.trim(),
      cardAlpha: alpha.value,
    });
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <Modal title="背景图编辑" width="720px" @close="emit('close')">
    <div class="bg-editor">
      <!-- 左：预览（拖动平移） -->
      <div class="preview-col">
        <div
          ref="boxRef"
          class="preview-box"
          :style="{ aspectRatio: String(aspect) }"
          @pointerdown="onPointerDown"
          @pointermove="onPointerMove"
          @pointerup="onPointerUp"
          @pointercancel="onPointerUp"
        >
          <img ref="imgEl" :src="imgSrc" :style="imgStyle" class="preview-img" @load="onImgLoad" />
          <!-- 背景遮罩（与烘焙一致） -->
          <div class="preview-mask" :style="maskStyle" />

          <div class="mock-scale" :style="mockStyle">
            <!-- 小插件模拟：296 逻辑宽，坐标对齐 widget_native::paint -->
            <div v-if="target === 'widget'" class="mock mock-widget">
              <!-- 标题栏（透明底，bg 图透出；logo + 标题 + × + 底部 2px 强调色线） -->
              <div class="w-title">
                <img class="w-logo" src="/app-icon.png" alt="" />
                <span class="w-appname" :style="{ color: wText }">AgkeHub</span>
                <span class="w-close" :style="{ color: wText }">×</span>
                <div class="w-titleline" :style="{ background: wPal.accent }" />
              </div>

              <div class="w-body">
                <!-- 平台账号积分（首组标题行右侧 = 排序三态小图标） -->
                <div class="w-group">
                  <div class="w-sec">
                    <i :style="{ background: wPal.accent }" />
                    <span :style="{ color: wSub }">平台账号积分</span>
                    <span class="w-sort" :style="{ color: wPal.accent }">{{ sortGlyph }}</span>
                  </div>
                  <template v-if="widgetMock.rows.length">
                    <div v-for="r in widgetMock.rows" :key="r.name" class="w-row" :style="wCardStyle">
                      <PlatformLogo :platform-id="r.platform_id" :name="r.name" :size="16" />
                      <span class="w-name" :style="{ color: wText, width: wNameW + 'px' }">{{ r.name }}</span>
                      <span class="w-spacer" />
                      <span class="w-val" :style="{ color: wValColor }">{{ r.value }}</span>
                    </div>
                    <div v-if="widgetMock.rowHint" class="w-hint" :style="{ color: wSub }">
                      {{ widgetMock.rowHint }}
                    </div>
                  </template>
                  <div v-else class="w-empty" :style="{ color: wSub }">暂无数据</div>
                </div>

                <!-- AI 工具余额（行无 logo，缩进同款） -->
                <div class="w-group">
                  <div class="w-sec">
                    <i :style="{ background: wPal.accent }" />
                    <span :style="{ color: wSub }">AI 工具余额</span>
                  </div>
                  <template v-if="widgetMock.ext.length">
                    <div v-for="r in widgetMock.ext" :key="r.name" class="w-row" :style="wCardStyle">
                      <span class="w-nologo" />
                      <span class="w-name" :style="{ color: wText, width: wNameW + 'px' }">{{ r.name }}</span>
                      <span class="w-spacer" />
                      <span class="w-val" :style="{ color: wValColor }">{{ r.value }}</span>
                    </div>
                    <div v-if="widgetMock.extHint" class="w-hint" :style="{ color: wSub }">
                      {{ widgetMock.extHint }}
                    </div>
                  </template>
                  <div v-else class="w-empty" :style="{ color: wSub }">暂无数据</div>
                </div>
              </div>

              <!-- 更新时间（内容流之后、按钮区上方右侧） -->
              <div class="w-updated" :style="{ color: wSub }">{{ widgetUpdatedText }}</div>

              <!-- 底部按钮：与卡片同款（卡片基色+透明度+边框+字体色） -->
              <div class="w-foot">
                <span class="w-btn" :style="{ ...wCardStyle, color: wText }">⟳ 刷新</span>
                <span class="w-btn" :style="{ ...wCardStyle, color: wText }">{{ pinLabel }}</span>
                <span class="w-btn" :style="{ ...wCardStyle, color: wText }">▣ 主窗</span>
              </div>

              <!-- 1px 外边框 -->
              <div class="w-frame" :style="{ boxShadow: `inset 0 0 0 1px ${wPal.border}` }" />
            </div>

            <!-- 余额气泡详情面板模拟：430×560，坐标对齐 tray_badge::paint_panel -->
            <div v-else class="mock mock-bubble">
              <!-- 标题栏：logo + 名称/副标题 + ⟳/⚙ 按钮 -->
              <div class="b-title">
                <img class="b-logo" src="/app-icon.png" alt="" />
                <div class="b-tt">
                  <span class="b-name" :style="{ color: bText }">Agkehub</span>
                  <span class="b-tsub" :style="{ color: bSub }">多平台 AI 账号管理</span>
                </div>
                <span class="b-btn" :style="{ ...bCardStyle, color: bText }">⟳</span>
                <span class="b-btn" :style="{ ...bCardStyle, color: bText }">⚙</span>
              </div>

              <!-- 左：大圆环（进度弧 + 主题贴纸 + 平台 logo + 百分比徽章） -->
              <div class="b-ring">
                <div class="b-ring-track" :style="{ borderColor: bPal.ring }" />
                <div
                  class="b-ring-arc"
                  :style="{
                    background: `conic-gradient(${bPal.accent} 0 ${bubbleMock.pct}%, transparent ${bubbleMock.pct}% 100%)`,
                  }"
                />
                <img class="b-sticker" :src="stickerSrc" alt="" />
                <div v-if="bubbleMock.rows.length" class="b-ring-logo-wrap">
                  <PlatformLogo
                    :platform-id="bubbleMock.rows[Math.max(bubbleMock.activeIdx, 0)].platform_id"
                    :name="bubbleMock.rows[Math.max(bubbleMock.activeIdx, 0)].name"
                    :size="28"
                  />
                </div>
              </div>
              <div
                class="b-ring-badge"
                :style="{
                  background: bPal.panel,
                  boxShadow: `inset 0 0 0 1px ${bPal.accent}`,
                  color: bText,
                }"
              >
                {{ bubbleMock.rows.length ? `${bubbleMock.pct}%` : "—" }}
              </div>
              <div class="b-ring-name" :style="{ color: bPal.accent }">
                {{ bubbleMock.activeName }}
              </div>

              <!-- 右：三张进度卡 -->
              <div class="b-cards">
                <div v-for="c in bubbleMock.cards" :key="c[0]" class="b-stat" :style="bCardStyle">
                  <i class="b-dot" :style="{ background: bPal.accent }" />
                  <span class="b-stat-t" :style="{ color: bSub }">{{ c[0] }}</span>
                  <span class="b-stat-v" :style="{ color: bText }">{{ c[1] }}</span>
                  <span class="b-stat-pct" :style="{ color: bPal.bar }">{{ c[2] }}%</span>
                  <div class="b-bar" :style="{ background: bPal.barTrack }">
                    <i :style="{ width: c[2] + '%', background: bPal.bar }" />
                  </div>
                </div>
              </div>

              <!-- 账号列表容器（真实数据 + 滚动提示 + 细滚动条，高度随行数） -->
              <div class="b-list" :style="{ ...bCardStyle, height: bubbleMock.listH + 'px' }">
                <div class="b-list-head" :style="{ color: bSub }">
                  账号列表（共 {{ bubbleMock.total }} 个）
                </div>
                <span class="b-sort" :style="{ color: bPal.accent }">{{ sortGlyph }}</span>
                <div
                  v-for="(r, i) in bubbleMock.rows"
                  :key="r.name"
                  class="b-row"
                  :style="i === bubbleMock.activeIdx ? bActiveRow : undefined"
                >
                  <i
                    class="b-row-dot"
                    :style="{ background: i === bubbleMock.activeIdx ? bPal.accent : bPal.dotOff }"
                  />
                  <PlatformLogo :platform-id="r.platform_id" :name="r.name" :size="18" />
                  <span class="b-row-name" :style="{ color: bText }">{{ r.name }}</span>
                  <span class="b-row-val" :style="{ color: bPal.bar }">{{ r.value }}</span>
                </div>
                <div v-if="bubbleMock.hint" class="b-list-hint" :style="{ color: bSub }">
                  {{ bubbleMock.hint }}
                </div>
                <div
                  v-if="bubbleMock.hint"
                  class="b-scrollbar"
                  :style="{ background: bPal.barTrack }"
                >
                  <i :style="{ height: bubbleMock.thumbH + 'px', background: bPal.accent }" />
                </div>
              </div>

              <!-- 底部：上次刷新 + 查看详情（位置随列表高度） -->
              <div class="b-foot" :style="{ top: bubbleMock.footTop + 'px' }">
                <span class="b-updated" :style="{ color: bSub }">⚡ 上次刷新 {{ bubbleMock.updated }}</span>
                <span class="b-btn-detail" :style="{ ...bCardStyle, color: bText }">查看详情 →</span>
              </div>
            </div>
          </div>
        </div>
        <div class="muted" style="font-size: 12px; margin-top: 6px">
          拖动预览平移取景，滚轮下方滑杆缩放；保存后按当前取景裁剪，预览即最终效果
        </div>
      </div>

      <!-- 右：编辑控件 -->
      <div class="ctrl-col">
        <div class="field">
          <label>缩放（{{ Math.round(zoom * 100) }}%）</label>
          <input type="range" min="1" max="3" step="0.01" :value="zoom" @input="onZoomInput" />
        </div>
        <div class="field">
          <label>背景遮罩（{{ Math.round((mask / 255) * 100) }}%，压暗背景让文字更清晰）</label>
          <input type="range" min="0" max="255" step="1" :value="mask" @input="mask = Number(($event.target as HTMLInputElement).value)" />
        </div>
        <div class="field">
          <label>字体颜色（{{ text ? text : "跟随主题" }}）</label>
          <div style="display: flex; gap: 8px; align-items: center">
            <input type="color" class="input" style="width: 52px; height: 32px; padding: 2px" :value="text || '#ffffff'" @input="text = ($event.target as HTMLInputElement).value" />
            <button class="btn btn-sm" @click="text = ''">跟随主题</button>
          </div>
        </div>
        <div class="field">
          <label>卡片颜色（{{ card ? card : "跟随主题" }}）</label>
          <div style="display: flex; gap: 8px; align-items: center">
            <input type="color" class="input" style="width: 52px; height: 32px; padding: 2px" :value="card || '#2a1f33'" @input="card = ($event.target as HTMLInputElement).value" />
            <button class="btn btn-sm" @click="card = ''">跟随主题</button>
          </div>
        </div>
        <div class="field">
          <label>卡片不透明度（{{ Math.round((alpha / 255) * 100) }}%）</label>
          <input type="range" min="0" max="255" step="1" :value="alpha" @input="alpha = Number(($event.target as HTMLInputElement).value)" />
        </div>
        <div style="flex: 1" />
        <div style="display: flex; gap: 8px">
          <button class="btn" :disabled="busy" @click="save">{{ busy ? "处理中…" : "✓ 保存并应用" }}</button>
          <button class="btn" @click="resetView">重置取景</button>
          <button class="btn" style="margin-left: auto" @click="emit('close')">取消</button>
        </div>
      </div>
    </div>
  </Modal>
</template>

<style scoped>
.bg-editor {
  display: flex;
  gap: 18px;
  align-items: stretch;
}
.preview-col {
  flex: 0 0 300px;
}
.preview-box {
  position: relative;
  width: 100%;
  overflow: hidden;
  border-radius: 10px;
  border: 1px solid var(--border, #3c3248);
  cursor: grab;
  user-select: none;
  touch-action: none;
  background: #1c1420;
}
.preview-box:active {
  cursor: grabbing;
}
.preview-img {
  position: absolute;
  /* 尺寸与位置由脚本显式给出（cover 比例 + 平移），拖动时整图滑动不露黑边 */
  max-width: none;
  pointer-events: none;
  user-select: none;
}
.preview-mask {
  position: absolute;
  inset: 0;
  pointer-events: none;
}
.ctrl-col {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-width: 0;
}
.ctrl-col .field input[type="range"] {
  width: 100%;
  margin-top: 6px;
}

/* —— 预览内模拟件：固定坐标系（96dpi 逻辑像素）+ scale 缩放，1:1 对齐 GDI 绘制 —— */
.mock-scale {
  position: absolute;
  top: 0;
  left: 0;
  transform-origin: 0 0;
  pointer-events: none;
}
.mock {
  position: relative;
  width: 100%;
  height: 100%;
  font-family: "Microsoft YaHei UI", "Microsoft YaHei", sans-serif;
  /* 盒模型统一 border-box：高度含内阴影描边，与 GDI 矩形完全一致 */
  box-sizing: border-box;
}
.mock * {
  box-sizing: border-box;
}

/* ===================== 小插件（296 逻辑宽） ===================== */
.mock-widget {
  display: flex;
  flex-direction: column;
  overflow: hidden;
  border-radius: 6px;
}
/* 标题栏 36px：透明底（bg 图透出），logo 20 + 标题 + ×，底部 2px 强调色线 */
.w-title {
  position: relative;
  height: 36px;
  flex: none;
}
.w-logo {
  position: absolute;
  left: 10px;
  top: 8px;
  width: 20px;
  height: 20px;
}
.w-appname {
  position: absolute;
  left: 38px;
  top: 0;
  height: 36px;
  line-height: 36px;
  font-size: 14px;
  font-weight: 700;
}
.w-close {
  position: absolute;
  right: 6px;
  top: 5px;
  width: 30px;
  height: 26px;
  line-height: 26px;
  text-align: center;
  font-size: 14px;
  font-weight: 700;
}
.w-titleline {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  height: 2px;
}
.w-body {
  padding: 5px 10px 0;
  flex: none;
}
/* 每组尾距 pad/2=5（draw_section 尾部 y += pad/2） */
.w-group {
  padding-bottom: 5px;
}
/* 分组标题 22px：accent 圆点 6px + 文字 11px + 右侧排序小图标 */
.w-sec {
  position: relative;
  height: 22px;
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
}
.w-sec i {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  flex: none;
}
/* 排序三态小图标（首组标题行右侧）：▲ 升序 / ▼ 降序 / — 默认 */
.w-sort {
  position: absolute;
  right: 0;
  top: 0;
  width: 24px;
  height: 22px;
  line-height: 22px;
  text-align: center;
  font-size: 12px;
}
/* 行卡片 26px + 3px 间距：logo 16 + 名字列（右缘钳制 130px）+ 积分右对齐列 100px */
.w-row {
  height: 26px;
  border-radius: 6px;
  margin-bottom: 3px;
  display: flex;
  align-items: center;
  padding-left: 10px;
  padding-right: 10px;
  overflow: hidden;
  flex: none;
}
.w-row :deep(svg),
.w-row :deep(img) {
  flex: none;
  margin-right: 6px;
}
.w-nologo {
  width: 16px;
  margin-right: 6px;
  flex: none;
}
.w-name {
  font-size: 12px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  flex: none;
}
.w-spacer {
  flex: 1;
}
.w-val {
  width: 100px;
  font-size: 12px;
  text-align: right;
  white-space: nowrap;
  flex: none;
}
.w-hint {
  height: 26px;
  line-height: 26px;
  padding-left: 4px;
  font-size: 11px;
  flex: none;
}
/* 空数据行（draw_section 空态“暂无数据”） */
.w-empty {
  height: 26px;
  line-height: 26px;
  padding-left: 4px;
  font-size: 12px;
}
/* 更新时间：内容流之后右侧，11px（与上方组尾距相接） */
.w-updated {
  flex: none;
  height: 22px;
  line-height: 22px;
  text-align: right;
  padding-right: 10px;
  font-size: 11px;
}
/* 底部按钮：h32，左右 10、下 5、间距 6；刷新 accent 底白字 */
.w-foot {
  margin-top: auto;
  margin-left: 10px;
  margin-right: 10px;
  margin-bottom: 5px;
  height: 32px;
  display: flex;
  gap: 6px;
  flex: none;
}
.w-btn {
  flex: 1;
  border-radius: 7px;
  text-align: center;
  line-height: 32px;
  font-size: 12px;
  white-space: nowrap;
  overflow: hidden;
}
.w-frame {
  position: absolute;
  inset: 0;
  border-radius: 6px;
  pointer-events: none;
}

/* ===================== 气泡详情面板（430×560） ===================== */
.mock-bubble {
  overflow: hidden;
  border-radius: 8px;
}
/* 标题栏 52px：logo 30 + 名称/副标题 + 两个 30px 方按钮 */
.b-title {
  position: relative;
  height: 52px;
}
.b-logo {
  position: absolute;
  left: 16px;
  top: 11px;
  width: 30px;
  height: 30px;
}
.b-tt {
  position: absolute;
  left: 56px;
  top: 0;
  height: 52px;
  /* 宽度镜像原生矩形：名称右缘 = w/2（215），副标题右缘 = w/2+40（255），否则 CJK 副标题逐字竖排折行 */
  width: 199px;
}
/* 名称行中心 18（原生 6..30 VCenter）、副标题行中心 36（原生 26..46） */
.b-name {
  position: absolute;
  top: 6px;
  width: 159px;
  height: 24px;
  line-height: 24px;
  font-size: 14px;
  font-weight: 700;
  white-space: nowrap;
  overflow: hidden;
}
.b-tsub {
  position: absolute;
  top: 26px;
  width: 100%;
  height: 20px;
  line-height: 20px;
  font-size: 11px;
  white-space: nowrap;
  overflow: hidden;
}
.b-btn {
  position: absolute;
  top: 11px;
  width: 30px;
  height: 30px;
  border-radius: 8px;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 14px;
  font-weight: 700;
}
.b-btn:nth-of-type(1) {
  left: 344px;
}
.b-btn:nth-of-type(2) {
  left: 384px;
}
/* 大圆环：中心 (111,162)，半径 78，描边 9px → 外框 165×165（内部子元素相对此盒定位） */
.b-ring {
  position: absolute;
  left: 28.5px;
  top: 79.5px;
  width: 165px;
  height: 165px;
}
/* 底环：9px 描边圆环（内孔透明露出贴纸底色） */
.b-ring-track {
  position: absolute;
  inset: 0;
  border-radius: 50%;
  border: 9px solid;
  box-sizing: border-box;
}
.b-ring-arc {
  position: absolute;
  inset: 0;
  border-radius: 50%;
  /* conic 从顶部顺时针，与 GDI Arc（-90° 起）一致；radial mask 挖出 9px 环带 */
  -webkit-mask: radial-gradient(farthest-side, transparent calc(100% - 9px), #000 calc(100% - 9px));
  mask: radial-gradient(farthest-side, transparent calc(100% - 9px), #000 calc(100% - 9px));
}
/* 圆环中心：主题贴纸 132×132（inner_r=66），AlphaBlend 235/255 */
.b-sticker {
  position: absolute;
  left: 16.5px;
  top: 16.5px;
  width: 132px;
  height: 132px;
  opacity: 0.9216;
}
/* 平台 logo：inner 右下角，白色圆底托住 */
.b-ring-logo-wrap {
  position: absolute;
  left: 117.5px;
  top: 117.5px;
  width: 34px;
  height: 34px;
  border-radius: 50%;
  background: #ffffff;
  display: flex;
  align-items: center;
  justify-content: center;
}
/* 百分比徽章 52×22：圆环顶部居中（文字 VCenter 于整个 22px） */
.b-ring-badge {
  position: absolute;
  left: 85px;
  top: 82px;
  width: 52px;
  height: 22px;
  border-radius: 8px;
  text-align: center;
  line-height: 22px;
  font-size: 11px;
}
/* 账号名：圆环下方居中，accent 色 */
.b-ring-name {
  position: absolute;
  left: 27px;
  top: 246px;
  width: 168px;
  height: 26px;
  line-height: 26px;
  text-align: center;
  font-size: 11px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
/* 三张进度卡：left 226、宽 188、高 64、间距 10、圆角 10 */
.b-cards {
  position: absolute;
  left: 226px;
  top: 66px;
  width: 188px;
}
.b-stat {
  position: relative;
  height: 64px;
  border-radius: 10px;
  margin-bottom: 10px;
  overflow: hidden;
}
.b-dot {
  position: absolute;
  left: 12px;
  top: 12px;
  width: 12px;
  height: 12px;
  border-radius: 50%;
}
.b-stat-t {
  position: absolute;
  left: 32px;
  right: 50px;
  top: 6px;
  height: 18px;
  line-height: 18px;
  font-size: 11px;
  white-space: nowrap;
  overflow: hidden;
}
.b-stat-v {
  position: absolute;
  left: 32px;
  right: 50px;
  top: 20px;
  height: 24px;
  line-height: 24px;
  font-size: 14px;
  font-weight: 700;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.b-stat-pct {
  position: absolute;
  right: 0;
  width: 52px;
  top: 8px;
  height: 18px;
  line-height: 18px;
  text-align: right;
  font-size: 11px;
}
.b-bar {
  position: absolute;
  left: 32px;
  right: 14px;
  bottom: 8px;
  height: 4px;
  border-radius: 2px;
  overflow: hidden;
}
.b-bar i {
  display: block;
  height: 100%;
}
/* 账号列表：left/right 16、top 290（cy+2）、头 30 + 行×(34+2) + 10（高度随真实行数） */
.b-list {
  position: absolute;
  left: 16px;
  right: 16px;
  top: 290px;
  border-radius: 10px;
  padding-top: 30px;
  overflow: hidden;
}
.b-list-head {
  position: absolute;
  left: 12px;
  top: 6px;
  height: 24px;
  line-height: 24px;
  font-size: 11px;
}
.b-row {
  position: relative;
  height: 34px;
  margin: 0 8px 2px;
  border-radius: 8px;
  display: flex;
  align-items: center;
  padding-left: 8px;
  overflow: hidden;
}
.b-row :deep(svg),
.b-row :deep(img) {
  flex: none;
  margin-left: 6px;
  margin-right: 6px;
}
.b-row-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  flex: none;
}
.b-row-name {
  width: 248px;
  font-size: 12px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  flex: none;
}
.b-row-val {
  margin-left: auto;
  width: 84px;
  font-size: 12px;
  text-align: right;
  flex: none;
}
/* 滚动提示：原生矩形 ry..ry+6（= 容器底-10..-4）VCenter 文字 */
.b-list-hint {
  position: absolute;
  left: 12px;
  top: calc(100% - 10px);
  height: 6px;
  line-height: 6px;
  font-size: 11px;
}
/* 排序三态小图标（列表头右侧）：▲ 升序 / ▼ 降序 / — 默认 */
.b-sort {
  position: absolute;
  right: 12px;
  top: 6px;
  width: 28px;
  height: 24px;
  line-height: 24px;
  text-align: center;
  font-size: 12px;
}
/* 右侧细滚动条：距右 6px、宽 3px，滑块按可见比例 4/7 */
.b-scrollbar {
  position: absolute;
  right: 6px;
  top: 30px;
  bottom: 10px;
  width: 3px;
}
.b-scrollbar i {
  display: block;
  width: 100%;
}
/* 底部：上次刷新 + 查看详情按钮 110×36（top 随列表高度动态） */
.b-foot {
  position: absolute;
  left: 16px;
  right: 16px;
  height: 36px;
}
.b-updated {
  position: absolute;
  left: 0;
  top: 0;
  width: 180px;
  height: 36px;
  line-height: 36px;
  font-size: 11px;
  white-space: nowrap;
  overflow: hidden;
}
.b-btn-detail {
  position: absolute;
  right: 0;
  top: 0;
  width: 110px;
  height: 36px;
  border-radius: 8px;
  text-align: center;
  line-height: 36px;
  font-size: 12px;
  white-space: nowrap;
  overflow: hidden;
}
</style>
