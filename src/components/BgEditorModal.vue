<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import Modal from "./Modal.vue";

/// 背景图编辑弹窗：平移缩放裁剪 + 实时预览 + 字体色 / 卡片颜色 / 卡片透明度。
/// 保存时按预览可视区域烘焙 PNG（宽 512），与原背景图存储格式一致（base64 PNG 无前缀）。
const props = defineProps<{
  imgSrc: string;
  /// widget = 桌面小插件预览；bubble = 余额气泡/详情面板预览
  target: "widget" | "bubble";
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
const boxRef = ref<HTMLDivElement | null>(null);
const imgEl = ref<HTMLImageElement | null>(null);
const natural = ref({ w: 0, h: 0 });
const busy = ref(false);

/// 裁剪目标宽高比：小插件竖版 / 气泡面板近方版
const aspect = computed(() => (props.target === "widget" ? 296 / 500 : 380 / 540));

function onImgLoad() {
  const el = imgEl.value;
  if (el) natural.value = { w: el.naturalWidth, h: el.naturalHeight };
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

// —— 预览样式 ——
const imgStyle = computed(() => ({
  transform: `translate(${panX.value}px, ${panY.value}px) scale(${zoom.value})`,
}));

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
  color: text.value || "#ffffff",
}));

// —— 烘焙保存 ——
async function save() {
  const box = boxRef.value;
  const img = imgEl.value;
  if (!box || !img || !natural.value.w) return;
  busy.value = true;
  try {
    const bakeW = 512;
    const bakeH = Math.round(bakeW / aspect.value);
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

          <!-- 小插件模拟 -->
          <div v-if="target === 'widget'" class="mock mock-widget" :style="textStyle">
            <div class="mock-title">
              <span class="mock-logo" />
              <span>AgkeHub</span>
              <span class="mock-x">×</span>
            </div>
            <div class="mock-sec"><i /> 平台账号积分</div>
            <div v-for="n in 3" :key="n" class="mock-row" :style="cardStyle">
              <span class="mock-dot" />
              <span class="mock-name">{{ ["教育号", "小号", "小小号"][n - 1] }}</span>
              <span class="mock-val">{{ ["0 credits", "615 credits", "6.19 credits"][n - 1] }}</span>
            </div>
            <div class="mock-sec"><i /> AI 工具余额</div>
            <div class="mock-row" :style="cardStyle">
              <span class="mock-dot" />
              <span class="mock-name">DeepSeek主力号</span>
              <span class="mock-val">1.11 CNY</span>
            </div>
            <div class="mock-btns">
              <span class="mock-btn mock-btn-primary">⟳ 刷新</span>
              <span class="mock-btn" :style="cardStyle">置顶</span>
              <span class="mock-btn" :style="cardStyle">▣ 主窗</span>
            </div>
          </div>

          <!-- 余额气泡 / 详情面板模拟（含卡片） -->
          <div v-else class="mock mock-bubble" :style="textStyle">
            <div class="mock-title">
              <span class="mock-logo" />
              <span>Agkehub</span>
              <span class="mock-x">⟳ ⚙</span>
            </div>
            <div class="mock-stat" :style="cardStyle">
              <span class="mock-stat-t">✳ 可用额度</span>
              <span class="mock-stat-v">615 credits</span>
              <span class="mock-bar"><i style="width: 51%" /></span>
            </div>
            <div class="mock-stat" :style="cardStyle">
              <span class="mock-stat-t">✳ 已用额度</span>
              <span class="mock-stat-v">585 credits</span>
              <span class="mock-bar"><i style="width: 48%" /></span>
            </div>
            <div class="mock-stat" :style="cardStyle">
              <span class="mock-stat-t">✳ 今日签到</span>
              <span class="mock-stat-v">✓ 已签</span>
              <span class="mock-bar"><i style="width: 100%" /></span>
            </div>
            <div class="mock-sec"><i /> 账号列表（共 3 个）</div>
            <div v-for="n in 2" :key="n" class="mock-row" :style="cardStyle">
              <span class="mock-dot" />
              <span class="mock-name">{{ ["小号", "小小号"][n - 1] }}</span>
              <span class="mock-val">{{ ["615", "6.19"][n - 1] }}</span>
            </div>
            <div class="mock-foot">⚡ 上次刷新 13:33 · 查看详情 →</div>
          </div>
        </div>
        <div class="muted" style="font-size: 12px; margin-top: 6px">
          拖动预览平移取景，滚轮下方滑杆缩放；保存后按当前取景裁剪
        </div>
      </div>

      <!-- 右：编辑控件 -->
      <div class="ctrl-col">
        <div class="field">
          <label>缩放（{{ Math.round(zoom * 100) }}%）</label>
          <input type="range" min="1" max="3" step="0.01" :value="zoom" @input="onZoomInput" />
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
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: cover;
  transform-origin: center;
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

/* —— 预览内模拟件 —— */
.mock {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 8px;
  font-size: 11px;
  pointer-events: none;
}
.mock-title {
  display: flex;
  align-items: center;
  gap: 6px;
  font-weight: 600;
  font-size: 12px;
}
.mock-logo {
  width: 14px;
  height: 14px;
  border-radius: 4px;
  background: linear-gradient(135deg, #6a5cff, #b47aff);
}
.mock-x {
  margin-left: auto;
  opacity: 0.85;
}
.mock-sec {
  display: flex;
  align-items: center;
  gap: 5px;
  opacity: 0.85;
  margin-top: 2px;
  font-size: 10px;
}
.mock-sec i {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: #d07fff;
}
.mock-row {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: 6px;
  padding: 5px 8px;
  border: 1px solid rgba(255, 255, 255, 0.08);
}
.mock-dot {
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: linear-gradient(135deg, #4c8cff, #28d0a0);
}
.mock-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.mock-val {
  margin-left: auto;
  color: #d07fff;
}
.mock-btns {
  margin-top: auto;
  display: flex;
  gap: 6px;
}
.mock-btn {
  flex: 1;
  text-align: center;
  border-radius: 6px;
  padding: 5px 0;
  background: rgba(255, 255, 255, 0.1);
}
.mock-btn-primary {
  background: #7a5cff;
  color: #fff;
}
.mock-stat {
  display: flex;
  flex-direction: column;
  gap: 2px;
  border-radius: 8px;
  padding: 6px 9px;
  border: 1px solid rgba(255, 255, 255, 0.08);
}
.mock-stat-t {
  font-size: 10px;
  opacity: 0.85;
}
.mock-stat-v {
  font-size: 13px;
  font-weight: 600;
}
.mock-bar {
  height: 3px;
  border-radius: 2px;
  background: rgba(255, 255, 255, 0.15);
  margin-top: 2px;
}
.mock-bar i {
  display: block;
  height: 100%;
  border-radius: 2px;
  background: #d07fff;
}
.mock-foot {
  margin-top: auto;
  opacity: 0.75;
  font-size: 10px;
  text-align: right;
}
</style>
