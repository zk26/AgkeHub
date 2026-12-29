<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import Modal from "./Modal.vue";
import PlatformLogo from "./PlatformLogo.vue";

/// 背景图编辑弹窗：平移缩放裁剪 + 实时预览 + 字体色 / 卡片颜色 / 卡片透明度 / 背景遮罩。
/// 预览与实际面板所见即所得：
/// - 遮罩在保存时烘焙进 PNG（实际面板不再叠运行时遮罩）
/// - 实际面板按等比覆盖居中显示烘焙图，与预览取景一致
/// - mock 布局对齐 GDI 实际绘制（气泡=大圆环+右侧进度卡；小插件=分组行+底部按钮）
const props = defineProps<{
  imgSrc: string;
  /// widget = 桌面小插件预览；bubble = 余额气泡详情面板预览
  target: "widget" | "bubble";
  /// 预览框宽高比 = 实际面板当前宽/高（气泡固定 430/560，小插件按 widget.size）
  aspect: number;
  textColor: string;
  cardColor: string;
  cardAlpha: number;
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

/// 遮罩颜色 = 面板底色（小插件随主题 --bg-1；气泡固定深色玻璃 #20141C）
const maskColor = (() => {
  if (props.target === "bubble") return "#20141C";
  const v = getComputedStyle(document.body).getPropertyValue("--bg-1").trim();
  return /^#[0-9a-fA-F]{6}$/.test(v) ? v : "#0a0e27";
})();

function onImgLoad() {
  const el = imgEl.value;
  if (el) natural.value = { w: el.naturalWidth, h: el.naturalHeight };
  const box = boxRef.value;
  if (box) boxSize.value = { w: box.clientWidth, h: box.clientHeight };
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

const cardStyle = computed(() => ({
  background: rgba(card.value, alpha.value),
}));
const textStyle = computed(() => ({
  color: text.value || "var(--text-0, #eef1ff)",
}));
/// 次要色：自定义字体色时按 GDI 同款公式（55%）派生，否则跟随主题
const subStyle = computed(() => {
  if (!text.value) return { color: "var(--text-1, #a9b1d6)" };
  const hex = text.value.replace("#", "");
  const dark = (x: string) => {
    const v = parseInt(x, 16);
    return Math.round((v * 55) / 100)
      .toString(16)
      .padStart(2, "0");
  };
  return { color: `#${dark(hex.slice(0, 2))}${dark(hex.slice(2, 4))}${dark(hex.slice(4, 6))}` };
});
const maskStyle = computed(() => ({
  background: rgba(maskColor, mask.value),
}));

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
    ctx.scale(zoom.value, zoom.value);
    ctx.drawImage(
      img,
      (-natural.value.w * s0) / 2,
      (-natural.value.h * s0) / 2,
      natural.value.w * s0,
      natural.value.h * s0,
    );
    // 遮罩烘焙进图片：实际面板直接铺这张图，与预览完全一致
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = rgba(maskColor, mask.value);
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

          <!-- 小插件模拟（对齐 widget_native::paint） -->
          <div v-if="target === 'widget'" class="mock mock-widget">
            <div class="mock-titlebar" :style="{ background: 'var(--bg-1, #0a0e27)' }">
              <span class="mock-logo" />
              <span :style="textStyle">AgkeHub</span>
              <span class="mock-x" :style="textStyle">×</span>
              <div class="mock-titleline" />
            </div>
            <div class="mock-sec">
              <i /> <span :style="subStyle">平台账号积分</span>
            </div>
            <div v-for="(r, i) in [['教育号', '0 credits', 'workbuddy'], ['小号', '615 credits', 'workbuddy'], ['小小号', '6.19 credits', 'workbuddy']]" :key="i" class="mock-row" :style="cardStyle">
              <PlatformLogo :platform-id="r[2]" :name="r[0]" :size="16" />
              <span class="mock-name" :style="textStyle">{{ r[0] }}</span>
              <span class="mock-val">{{ r[1] }}</span>
            </div>
            <div class="mock-hint" :style="subStyle">…还有 2 个 · 滚轮查看更多</div>
            <div class="mock-sec">
              <i /> <span :style="subStyle">AI 工具余额</span>
            </div>
            <div v-for="(r, i) in [['DeepSeek主力号', '1.11 CNY'], ['MIMO主号', '0.24 CNY']]" :key="'e' + i" class="mock-row" :style="cardStyle">
              <span class="mock-dot mock-dot-dim" />
              <span class="mock-name" :style="textStyle">{{ r[0] }}</span>
              <span class="mock-val">{{ r[1] }}</span>
            </div>
            <div class="mock-updated" :style="subStyle">更新于 15:39:20</div>
            <div class="mock-btns">
              <span class="mock-btn mock-btn-primary">⟳ 刷新</span>
              <span class="mock-btn" :style="textStyle">置顶</span>
              <span class="mock-btn" :style="textStyle">▣ 主窗</span>
            </div>
          </div>

          <!-- 余额气泡详情面板模拟（对齐 tray_badge::paint_panel） -->
          <div v-else class="mock mock-bubble">
            <div class="mock-b-title">
              <span class="mock-logo mock-logo-lg" />
              <div class="mock-b-tt">
                <span class="mock-b-name" :style="textStyle">Agkehub</span>
                <span class="mock-b-sub" :style="subStyle">多平台 AI 账号管理</span>
              </div>
              <span class="mock-b-btn" :style="textStyle">⟳</span>
              <span class="mock-b-btn" :style="textStyle">⚙</span>
            </div>
            <div class="mock-b-main">
              <div class="mock-b-left">
                <div class="mock-ring">
                  <div class="mock-ring-arc" />
                  <div class="mock-ring-in" />
                  <div class="mock-ring-badge">32%</div>
                </div>
                <div class="mock-b-name2" :style="{ color: 'var(--accent, #d07fff)' }">小号</div>
              </div>
              <div class="mock-b-cards">
                <div v-for="(c, i) in [['✳ 可用额度', '615 credits', 51], ['✳ 已用额度', '585 credits', 48], ['✳ 今日签到', '✓ 已签', 100]]" :key="i" class="mock-stat" :style="cardStyle">
                  <div class="mock-stat-top">
                    <span class="mock-stat-t" :style="subStyle">{{ c[0] }}</span>
                    <span class="mock-stat-pct">{{ c[2] }}%</span>
                  </div>
                  <div class="mock-stat-v" :style="textStyle">{{ c[1] }}</div>
                  <div class="mock-bar"><i :style="{ width: (c[2] as number) + '%' }" /></div>
                </div>
              </div>
            </div>
            <div class="mock-sec mock-sec-list">
              <i /> <span :style="subStyle">账号列表（共 3 个）</span>
            </div>
            <div v-for="(r, i) in [['小号', '615', 'workbuddy'], ['小小号', '6.19', 'workbuddy']]" :key="'b' + i" class="mock-row" :style="cardStyle">
              <span class="mock-dot mock-dot-status" />
              <PlatformLogo :platform-id="r[2]" :name="r[0]" :size="18" />
              <span class="mock-name" :style="textStyle">{{ r[0] }}</span>
              <span class="mock-name mock-row-val" :style="textStyle">{{ r[1] }}</span>
            </div>
            <div class="mock-foot">
              <span :style="subStyle">⚡ 上次刷新 13:33</span>
              <span class="mock-btn mock-btn-detail" :style="textStyle">查看详情 →</span>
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

/* —— 预览内模拟件（布局对齐 GDI 绘制） —— */
.mock {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  font-size: 11px;
  pointer-events: none;
}

/* 小插件 */
.mock-widget {
  gap: 3px;
  padding: 0 6px 6px;
}
.mock-titlebar {
  position: relative;
  display: flex;
  align-items: center;
  gap: 6px;
  height: 12.5%;
  min-height: 24px;
  padding: 0 6px;
  margin: 0 -6px;
  font-weight: 600;
  font-size: 12px;
}
.mock-titleline {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  height: 2px;
  background: var(--accent, #4f7cff);
}
.mock-x {
  margin-left: auto;
  opacity: 0.85;
}
.mock-logo {
  width: 13px;
  height: 13px;
  border-radius: 4px;
  background: linear-gradient(135deg, #6a5cff, #b47aff);
  flex: none;
}
.mock-sec {
  display: flex;
  align-items: center;
  gap: 5px;
  margin-top: 2px;
  font-size: 10px;
}
.mock-sec i {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: var(--accent, #d07fff);
  flex: none;
}
.mock-row {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: 6px;
  padding: 4px 7px;
  border: 1px solid var(--border, rgba(255, 255, 255, 0.08));
}
.mock-dot {
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: linear-gradient(135deg, #4c8cff, #28d0a0);
  flex: none;
}
.mock-dot-dim {
  background: linear-gradient(135deg, #8a8f9c, #5b6070);
}
.mock-dot-status {
  width: 6px;
  height: 6px;
  background: var(--accent, #d07fff);
}
.mock-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.mock-val {
  margin-left: auto;
  color: var(--accent, #d07fff);
  white-space: nowrap;
}
.mock-hint {
  font-size: 9px;
  opacity: 0.9;
  padding: 0 4px;
}
.mock-updated {
  margin-top: auto;
  font-size: 9px;
  text-align: right;
  padding: 2px 2px 0;
}
.mock-btns {
  display: flex;
  gap: 5px;
}
.mock-btn {
  flex: 1;
  text-align: center;
  border-radius: 6px;
  padding: 4px 0;
  background: var(--panel-base, rgba(255, 255, 255, 0.1));
  white-space: nowrap;
}
.mock-btn-primary {
  background: var(--accent, #7a5cff);
  color: #fff;
}

/* 气泡详情面板 */
.mock-bubble {
  gap: 4px;
  padding: 8px 10px;
}
.mock-b-title {
  display: flex;
  align-items: center;
  gap: 7px;
  height: 13%;
  min-height: 30px;
}
.mock-logo-lg {
  width: 18px;
  height: 18px;
  border-radius: 5px;
}
.mock-b-tt {
  display: flex;
  flex-direction: column;
  line-height: 1.2;
}
.mock-b-name {
  font-weight: 700;
  font-size: 12px;
}
.mock-b-sub {
  font-size: 8.5px;
}
.mock-b-btn {
  width: 18px;
  height: 18px;
  border-radius: 6px;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 10px;
  margin-left: 2px;
  background: #482e3a;
}
.mock-bubble .mock-btn {
  background: #482e3a;
}
.mock-b-btn:first-of-type {
  margin-left: auto;
}
.mock-b-main {
  display: flex;
  gap: 8px;
  align-items: flex-start;
}
.mock-b-left {
  width: 40%;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 3px;
}
.mock-ring {
  position: relative;
  width: 88%;
  aspect-ratio: 1;
  border-radius: 50%;
  border: 4px solid #38282e;
}
.mock-ring-arc {
  position: absolute;
  inset: -4px;
  border-radius: 50%;
  background: conic-gradient(var(--accent, #d07fff) 0 32%, transparent 32% 100%);
  -webkit-mask: radial-gradient(farthest-side, transparent calc(100% - 4px), #000 calc(100% - 4px));
  mask: radial-gradient(farthest-side, transparent calc(100% - 4px), #000 calc(100% - 4px));
}
.mock-ring-in {
  position: absolute;
  inset: 8px;
  border-radius: 50%;
  background: linear-gradient(150deg, #ffd6e8, #c7b8ff 55%, #9ad7ff);
}
.mock-ring-badge {
  position: absolute;
  top: -10px;
  left: 50%;
  transform: translateX(-50%);
  background: var(--panel, #331f2a);
  border: 1px solid var(--accent, #d07fff);
  border-radius: 8px;
  font-size: 9px;
  padding: 1px 7px;
}
.mock-b-name2 {
  font-size: 9.5px;
  font-weight: 600;
}
.mock-b-cards {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 5px;
}
.mock-stat {
  border-radius: 7px;
  padding: 4px 7px 5px;
  border: 1px solid var(--border, rgba(255, 255, 255, 0.08));
  display: flex;
  flex-direction: column;
  gap: 1px;
}
.mock-stat-top {
  display: flex;
  align-items: center;
}
.mock-stat-t {
  font-size: 8.5px;
}
.mock-stat-pct {
  margin-left: auto;
  font-size: 8.5px;
  color: #f0d830;
}
.mock-stat-v {
  font-size: 11px;
  font-weight: 700;
}
.mock-bar {
  height: 3px;
  border-radius: 2px;
  background: #3a3448;
  margin-top: 2px;
}
.mock-bar i {
  display: block;
  height: 100%;
  border-radius: 2px;
  background: #f0d830;
}
.mock-sec-list {
  margin-top: 4px;
}
.mock-row-val {
  margin-left: auto;
}
.mock-foot {
  margin-top: auto;
  display: flex;
  align-items: center;
  font-size: 9px;
}
.mock-btn-detail {
  margin-left: auto;
  flex: none;
  padding: 3px 9px;
}
</style>
