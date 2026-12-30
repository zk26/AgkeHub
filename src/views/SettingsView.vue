<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import {
  databaseBackup,
  dataDirOpen,
  dataDirPath,
  platformCredentialDelete,
  platformCredentialSet,
  settingsGetAll,
  settingsSet,
  widgetResetSize,
} from "../api";
import type { SettingsOverview } from "../api/types";
import { appConfirm, pushToast, showError } from "../stores/ui";
import type { PanelPreviewData } from "../api";
import { panelPreviewData } from "../api";
import { useTheme, THEMES } from "../stores/theme";
import BgEditorModal from "../components/BgEditorModal.vue";

const overview = ref<SettingsOverview>({
  settings: [],
  platform_configs: [],
  widget_has_bg: false,
  bubble_has_bg: false,
});
const loading = ref(true);
const saving = ref(false);
const loadError = ref("");
const { theme, apply: applyTheme } = useTheme();

// 凭证输入
const credForm = ref({ platform_id: "", name: "", value: "" });

const CRED_FIELDS: Record<string, { name: string; label: string }> = {
  trae_enterprise: { name: "app_secret", label: "TRAE 企业版 app_secret" },
};

async function load() {
  loading.value = true;
  loadError.value = "";
  try {
    // 2.5 秒兜底超时：设置页绝不因慢速检测（凭据管理器等）卡死在"正在同步设置…"
    const [data, dir] = await Promise.all([
      Promise.race([
        settingsGetAll(),
        new Promise<never>((_, reject) =>
          setTimeout(() => reject(new Error("设置读取超时，已先显示默认值")), 2500),
        ),
      ]),
      dataDirPath().catch(() => ""),
    ]);
    overview.value = {
      settings: data?.settings ?? [],
      platform_configs: data?.platform_configs ?? [],
      widget_has_bg: !!data?.widget_has_bg,
      bubble_has_bg: !!data?.bubble_has_bg,
    };
    dataDir.value = dir;
  } catch (err) {
    loadError.value = err instanceof Error ? err.message : String(err);
    showError(err, "加载设置失败，可点击重试");
  } finally {
    loading.value = false;
  }
}
onMounted(() => {
  void load();
  void loadAutostart();
});

function settingValue(key: string): string {
  const found = overview.value?.settings.find(([k]) => k === key);
  return found?.[1] ?? "";
}

// —— 开机自启动（注册表状态，不走 settings 表） ——
const autostart = ref(false);

async function loadAutostart() {
  try {
    const res = await invoke<{ success: boolean; data: boolean }>("autostart_get");
    autostart.value = res.data;
  } catch {
    autostart.value = false;
  }
}

async function saveAutostart(on: boolean) {
  try {
    const res = await invoke<{ success: boolean; data: string }>("autostart_set", { enabled: on });
    autostart.value = on;
    pushToast("success", res.data);
  } catch (err) {
    showError(err, "设置开机自启动失败");
  }
}

function defaultFor(key: string): string {
  const map: Record<string, string> = {
    "app.max_concurrency": "3",
    "app.timeout_seconds": "30",
    "app.retry_max_attempts": "3",
    "app.keep_history_on_delete": "true",
    "app.home_refresh_secs": "0",
    "badge.refresh_secs": "300",
    "widget.refresh_secs": "300",
    "tray_badge.enabled": "0",
    "app.auto_widget": "0",
    "bubble.opacity": "255",
    "bubble.width": "148",
    "bubble.height": "42",
    "bubble.content": "balance_pct",
    "bubble.topmost": "1",
    "bubble.theme_follow": "0",
  };
  return map[key] ?? "";
}

// —— 升级兼容：2.0.7 前这些项是自由输入，存量值可能不在下拉选项里 ——
// 动态补一个「当前值 N」选项，避免下拉显示空白让用户误以为设置丢失
const CONCURRENCY_OPTS = ["1", "3", "5", "10", "16", "32"];
const TIMEOUT_OPTS = ["10", "30", "60", "120"];
const RETRY_OPTS = ["1", "2", "3", "5"];
const BADGE_REFRESH_OPTS = ["60", "300", "600", "1800"];

function currentSetting(key: string): string {
  return settingValue(key) || defaultFor(key);
}

function needsCurrentOption(key: string, opts: string[]): boolean {
  const v = currentSetting(key);
  return v !== "" && !opts.includes(v);
}

// —— 状态栏与插件开关（写 settings，后端联动即时生效） ——
const pluginBusy = ref("");

async function togglePlugin(key: string, checked: boolean, label: string) {
  pluginBusy.value = key;
  try {
    await settingsSet(key, checked ? "1" : "0");
    const arr = overview.value?.settings as [string, string][] | undefined;
    if (arr) {
      const item = arr.find(([k]) => k === key);
      if (item) item[1] = checked ? "1" : "0";
      else arr.push([key, checked ? "1" : "0"]);
    }
    pushToast("success", `${label}已${checked ? "开启" : "关闭"}`);
  } catch (err) {
    showError(err, `${label}设置失败`);
  } finally {
    pluginBusy.value = "";
  }
}

function boolSetting(key: string): boolean {
  return (settingValue(key) || defaultFor(key)) === "1";
}

async function saveSetting(key: string, value: string) {
  saving.value = true;
  try {
    await settingsSet(key, value);
    // 本地更新对应键值即可，避免全量重载导致界面卡顿
    const arr = overview.value.settings as [string, string][];
    const item = arr.find(([k]) => k === key);
    if (key === "widget.bg_image" || key === "bubble.bg_image") {
      // 大图不回传前端，只用布尔值记录是否已设置
      if (key === "widget.bg_image") overview.value.widget_has_bg = !!value;
      else overview.value.bubble_has_bg = !!value;
      if (item) item[1] = "";
      else arr.push([key, ""]);
    } else {
      if (item) item[1] = value;
      else arr.push([key, value]);
    }
    pushToast("success", "设置已保存");
  } catch (err) {
    showError(err, "保存设置失败");
  } finally {
    saving.value = false;
  }
}

// —— 悬浮窗 / 余额气泡外观 ——
const widgetOpacity = computed(() => Number(settingValue("widget.opacity") || 255));
const bubbleOpacity = computed(() => Number(settingValue("bubble.opacity") || 255));
const hasBg = computed(() => overview.value.widget_has_bg);
const hasBubbleBg = computed(() => overview.value.bubble_has_bg);

async function saveWidgetOpacity(v: number) {
  if (!Number.isFinite(v) || v < 60 || v > 255) {
    pushToast("error", "不透明度范围为 24%-100%");
    return;
  }
  await saveSetting("widget.opacity", String(Math.round(v)));
}

async function resetWidgetSize() {
  try {
    await widgetResetSize();
    pushToast("success", "小组件已还原默认大小");
  } catch (err) {
    showError(err, "还原大小失败");
  }
}

async function saveBubbleOpacity(v: number) {
  if (!Number.isFinite(v) || v < 60 || v > 255) {
    pushToast("error", "不透明度范围为 24%-100%");
    return;
  }
  await saveSetting("bubble.opacity", String(Math.round(v)));
}

async function onTextColor(e: Event) {
  const v = (e.target as HTMLInputElement).value;
  await saveSetting("widget.text_color", v);
}

async function clearColor() {
  await saveSetting("widget.text_color", "");
}

async function onBgFile(e: Event, key: string) {
  const input = e.target as HTMLInputElement;
  const file = input.files?.[0];
  if (!file) return;
  if (file.size > 8 * 1024 * 1024) {
    pushToast("error", "图片过大（超过 8MB），请先压缩");
    input.value = "";
    return;
  }
  try {
    const dataUrl = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result as string);
      reader.onerror = () => reject(new Error("读取图片失败"));
      reader.readAsDataURL(file);
    });
    // 选图后进编辑弹窗：裁剪取景 / 预览 / 字体色 / 卡片颜色与透明度
    // 先拉取面板当前真实渲染数据，预览 1:1（失败则退回示例数据）
    try {
      panelPreview.value = await panelPreviewData();
    } catch {
      panelPreview.value = null;
    }
    bgEditor.value = {
      target: key.startsWith("widget") ? "widget" : "bubble",
      img: dataUrl,
    };
  } catch (err) {
    showError(err, "读取背景图失败");
  } finally {
    input.value = "";
  }
}

// —— 背景图编辑弹窗 ——
const bgEditor = ref<{ target: "widget" | "bubble"; img: string } | null>(null);
/// 面板真实渲染数据（编辑器预览 1:1 用）
const panelPreview = ref<PanelPreviewData | null>(null);

/// 预览框宽高比 = 实际面板当前宽/高（所见即所得）：
/// 气泡详情面板固定 430×560；小插件优先取后端回传的真实逻辑尺寸，退回 widget.size（空 = 默认 296×425）
const bgAspect = computed(() => {
  if (bgEditor.value?.target === "bubble") return 430 / 560;
  const p = panelPreview.value;
  if (p && p.widget_w > 0 && p.widget_h > 0) return p.widget_w / p.widget_h;
  const sz = (settingValue("widget.size") || "").split(",").map((s) => Number(s.trim()));
  const w = sz[0] > 0 ? sz[0] : 296;
  const h = sz[1] > 0 ? sz[1] : 425;
  return w / h;
});

async function applyBgEditor(payload: {
  bgB64: string;
  textColor: string;
  cardColor: string;
  cardAlpha: number;
}) {
  const t = bgEditor.value?.target;
  bgEditor.value = null;
  if (!t) return;
  const bgKey = t === "widget" ? "widget.bg_image" : "bubble.bg_image";
  const textKey = t === "widget" ? "widget.text_color" : "bubble.text_color";
  const cardKey = t === "widget" ? "widget.card_color" : "bubble.card_color";
  const alphaKey = t === "widget" ? "widget.card_alpha" : "bubble.card_alpha";
  saving.value = true;
  try {
    await Promise.all([
      settingsSet(bgKey, payload.bgB64),
      settingsSet(textKey, payload.textColor),
      settingsSet(cardKey, payload.cardColor),
      settingsSet(alphaKey, String(payload.cardAlpha)),
    ]);
    const arr = overview.value.settings as [string, string][];
    const put = (k: string, v: string) => {
      const item = arr.find(([kk]) => kk === k);
      if (item) item[1] = v;
      else arr.push([k, v]);
    };
    if (t === "widget") overview.value.widget_has_bg = true;
    else overview.value.bubble_has_bg = true;
    put(bgKey, "");
    put(textKey, payload.textColor);
    put(cardKey, payload.cardColor);
    put(alphaKey, String(payload.cardAlpha));
    pushToast("success", "背景与卡片样式已应用");
  } catch (err) {
    showError(err, "保存背景样式失败");
  } finally {
    saving.value = false;
  }
}

async function clearBg(key: string) {
  await saveSetting(key, "");
}

async function resetBubblePosition() {
  await saveSetting("bubble.position", "");
  pushToast("success", "余额气泡位置已恢复默认");
}

async function saveCredential(platformId: string, name: string, value: string) {
  if (!value.trim()) {
    pushToast("info", "请输入凭证值");
    return;
  }
  try {
    await platformCredentialSet(platformId, name, value.trim());
    pushToast("success", "凭证已写入系统安全凭证库");
    await load();
  } catch (err) {
    showError(err, "保存凭证失败");
  }
}

async function deleteCredential(platformId: string, name: string) {
  if (
    !(await appConfirm({
      title: "删除凭证",
      message: `确认删除平台 ${platformId} 的凭证 ${name}？`,
      danger: true,
      confirmText: "删除",
    }))
  )
    return;
  try {
    await platformCredentialDelete(platformId, name);
    pushToast("success", "凭证已删除");
    await load();
  } catch (err) {
    showError(err, "删除凭证失败");
  }
}

async function doBackup() {
  try {
    const path = await save({
      title: "备份数据库",
      defaultPath: `agkehub-backup-${new Date().toISOString().slice(0, 10)}.db`,
      filters: [{ name: "SQLite", extensions: ["db"] }],
    });
    if (!path) return;
    await databaseBackup(path);
    pushToast("success", "数据库备份完成");
  } catch (err) {
    showError(err, "备份失败");
  }
}

const dataDir = ref("");

async function openDataDir() {
  try {
    await dataDirOpen();
  } catch (err) {
    showError(err, "打开数据目录失败");
  }
}
</script>

<template>
  <div v-if="loading" class="muted" style="margin-bottom: 12px; font-size: 12px">
    正在同步设置…
  </div>
  <div
    v-if="loadError"
    class="panel"
    style="margin-bottom: 12px; display: flex; align-items: center; gap: 10px"
  >
    <span class="muted" style="font-size: 12px">设置读取未完成：{{ loadError }}</span>
    <button class="btn btn-sm" style="margin-left: auto" @click="load">重试</button>
  </div>
    <!-- 主题选择 -->
    <div class="panel" style="margin-bottom: 16px">
      <div class="panel-title">主题选择</div>
      <div class="grid" style="grid-template-columns: repeat(4, 1fr); gap: 12px">
        <button
          v-for="t in THEMES"
          :key="t.id"
          class="theme-card"
          :class="{ active: theme === t.id }"
          @click="applyTheme(t.id)"
        >
          <div class="theme-swatch">
            <span v-for="c in t.swatch" :key="c" :style="{ background: c }" />
          </div>
          <div class="theme-name">{{ t.name }}</div>
          <div class="muted">{{ t.desc }}</div>
        </button>
      </div>
    </div>

    <!-- 桌面余额小插件（开关 + 外观合并） -->
    <div class="panel" style="margin-bottom: 16px">
      <div class="panel-title">
        <span>桌面余额小插件</span>
        <span class="muted">半透明悬浮窗，可拖动、可置顶；外观保存后立即生效</span>
      </div>
      <label class="check-row" style="margin-bottom: 12px">
        <input
          type="checkbox"
          :checked="boolSetting('app.auto_widget')"
          :disabled="pluginBusy === 'app.auto_widget'"
          @change="(e: Event) => togglePlugin('app.auto_widget', (e.target as HTMLInputElement).checked, '桌面小插件')"
        />
        启用桌面余额小插件
      </label>
      <div class="grid" style="grid-template-columns: repeat(3, 1fr); gap: 14px">
        <div class="field">
          <label>背景图（{{ hasBg ? "已设置" : "未设置" }}，留空使用主题底色）</label>
          <div style="display: flex; gap: 8px; align-items: center">
            <label class="btn btn-sm" style="cursor: pointer">
              {{ hasBg ? "更换图片" : "选择图片" }}
              <input
                type="file"
                accept="image/png,image/jpeg,image/webp"
                style="display: none"
                @change="onBgFile($event, 'widget.bg_image')"
              />
            </label>
            <button v-if="hasBg" class="btn btn-sm" @click="clearBg('widget.bg_image')">恢复主题底色</button>
          </div>
        </div>
        <div class="field">
          <label>字体颜色（仅覆盖悬浮窗文字）</label>
          <div style="display: flex; gap: 8px; align-items: center">
            <input
              type="color"
              class="input"
              style="width: 52px; height: 32px; padding: 2px"
              :value="settingValue('widget.text_color') || '#ffffff'"
              @change="onTextColor"
            />
            <button class="btn btn-sm" @click="clearColor">跟随主题</button>
          </div>
        </div>
        <div class="field">
          <label>不透明度（{{ Math.round(widgetOpacity / 2.55) }}%）</label>
          <input
            type="range"
            min="60"
            max="255"
            step="1"
            style="width: 100%; margin-top: 6px"
            :value="widgetOpacity"
            @change="
              saveWidgetOpacity(Number(($event.target as HTMLInputElement).value))
            "
          />
        </div>
        <div class="field">
          <label>小组件大小（拖拽边框可调，最小为默认）</label>
          <div style="display: flex; gap: 8px; align-items: center">
            <span class="muted" style="font-size: 12px">拖大后显示更多账号行</span>
            <button class="btn btn-sm" @click="resetWidgetSize">还原默认大小</button>
          </div>
        </div>
      </div>
    </div>

    <!-- 余额气泡（开关 + 外观合并） -->
    <div class="panel" style="margin-bottom: 16px">
      <div class="panel-title">
        <span>余额气泡</span>
        <span class="muted">仅悬停时显示详情，拖动气泡可调整位置；外观保存后立即生效</span>
      </div>
      <label class="check-row" style="margin-bottom: 12px">
        <input
          type="checkbox"
          :checked="boolSetting('tray_badge.enabled')"
          :disabled="pluginBusy === 'tray_badge.enabled'"
          @change="(e: Event) => togglePlugin('tray_badge.enabled', (e.target as HTMLInputElement).checked, '余额气泡')"
        />
        启用余额气泡
      </label>
      <div class="grid" style="grid-template-columns: repeat(3, 1fr); gap: 14px">
        <div class="field">
          <label>背景图（{{ hasBubbleBg ? "已设置" : "未设置" }}，留空使用默认深色底）</label>
          <div style="display: flex; gap: 8px; align-items: center">
            <label class="btn btn-sm" style="cursor: pointer">
              {{ hasBubbleBg ? "更换图片" : "选择图片" }}
              <input
                type="file"
                accept="image/png,image/jpeg,image/webp"
                style="display: none"
                @change="onBgFile($event, 'bubble.bg_image')"
              />
            </label>
            <button v-if="hasBubbleBg" class="btn btn-sm" @click="clearBg('bubble.bg_image')">恢复默认底色</button>
          </div>
        </div>
        <div class="field">
          <label>不透明度（{{ Math.round(bubbleOpacity / 2.55) }}%）</label>
          <input
            type="range"
            min="60"
            max="255"
            step="1"
            style="width: 100%; margin-top: 6px"
            :value="bubbleOpacity"
            @change="saveBubbleOpacity(Number(($event.target as HTMLInputElement).value))"
          />
        </div>
        <div class="field">
          <label>屏幕位置</label>
          <div style="display: flex; gap: 8px; align-items: center">
            <span class="muted" style="font-size: 12px">按住气泡拖动调整</span>
            <button class="btn btn-sm" @click="resetBubblePosition">恢复默认位置</button>
          </div>
        </div>
        <div class="field">
          <label>宽度（像素，{{ currentSetting("bubble.width") }}）</label>
          <input
            class="input"
            type="number"
            min="100"
            max="400"
            :value="currentSetting('bubble.width')"
            @change="(e: Event) => saveSetting('bubble.width', (e.target as HTMLInputElement).value)"
          />
        </div>
        <div class="field">
          <label>高度（像素，{{ currentSetting("bubble.height") }}）</label>
          <input
            class="input"
            type="number"
            min="28"
            max="120"
            :value="currentSetting('bubble.height')"
            @change="(e: Event) => saveSetting('bubble.height', (e.target as HTMLInputElement).value)"
          />
        </div>
        <div class="field">
          <label>显示内容</label>
          <select
            class="input"
            :value="currentSetting('bubble.content')"
            @change="(e: Event) => saveSetting('bubble.content', (e.target as HTMLSelectElement).value)"
          >
            <option value="balance_pct">余额 · 百分比（默认）</option>
            <option value="balance">仅余额</option>
            <option value="balance_name">余额 · 账号名</option>
            <option value="name_balance_pct">账号名 · 余额 · 百分比</option>
          </select>
        </div>
        <div class="field">
          <label style="display: flex; align-items: center; gap: 8px; cursor: pointer">
            <input
              type="checkbox"
              style="margin: 0"
              :checked="currentSetting('bubble.theme_follow') === '1'"
              @change="(e: Event) => saveSetting('bubble.theme_follow', (e.target as HTMLInputElement).checked ? '1' : '0')"
            />
            面板配色跟随应用主题（关闭 = 固定深色玻璃）
          </label>
        </div>
        <div class="field">
          <label>窗口置顶</label>
          <select
            class="input"
            :value="currentSetting('bubble.topmost')"
            @change="(e: Event) => saveSetting('bubble.topmost', (e.target as HTMLSelectElement).value)"
          >
            <option value="1">置顶（默认）</option>
            <option value="0">不置顶</option>
          </select>
        </div>
      </div>
    </div>

    <!-- 外观自定义已移除：仅保留上方主题选择 -->

    <!-- 关于面板已移至独立的「关于」页面 -->

    <!-- 通用设置 -->
    <div class="panel" style="margin-bottom: 16px">
      <div class="panel-title">通用设置</div>
      <div class="grid compact-grid">
        <div class="field">
          <label>最大并发数</label>
          <select
            class="input"
            :value="currentSetting('app.max_concurrency')"
            @change="(e: Event) => saveSetting('app.max_concurrency', (e.target as HTMLSelectElement).value)"
          >
            <option v-if="needsCurrentOption('app.max_concurrency', CONCURRENCY_OPTS)" :value="currentSetting('app.max_concurrency')">
              当前值：{{ currentSetting('app.max_concurrency') }}
            </option>
            <option value="1">1</option>
            <option value="3">3（默认）</option>
            <option value="5">5</option>
            <option value="10">10</option>
            <option value="16">16</option>
            <option value="32">32</option>
          </select>
        </div>
        <div class="field">
          <label>请求超时</label>
          <select
            class="input"
            :value="currentSetting('app.timeout_seconds')"
            @change="(e: Event) => saveSetting('app.timeout_seconds', (e.target as HTMLSelectElement).value)"
          >
            <option v-if="needsCurrentOption('app.timeout_seconds', TIMEOUT_OPTS)" :value="currentSetting('app.timeout_seconds')">
              当前值：{{ currentSetting('app.timeout_seconds') }} 秒
            </option>
            <option value="10">10 秒</option>
            <option value="30">30 秒（默认）</option>
            <option value="60">1 分钟</option>
            <option value="120">2 分钟</option>
          </select>
        </div>
        <div class="field">
          <label>失败重试次数</label>
          <select
            class="input"
            :value="currentSetting('app.retry_max_attempts')"
            @change="(e: Event) => saveSetting('app.retry_max_attempts', (e.target as HTMLSelectElement).value)"
          >
            <option v-if="needsCurrentOption('app.retry_max_attempts', RETRY_OPTS)" :value="currentSetting('app.retry_max_attempts')">
              当前值：{{ currentSetting('app.retry_max_attempts') }} 次
            </option>
            <option value="1">1 次</option>
            <option value="2">2 次</option>
            <option value="3">3 次（默认）</option>
            <option value="5">5 次</option>
          </select>
        </div>
        <div class="field">
          <label>删除账号时默认保留历史记录</label>
          <select
            class="input"
            :value="settingValue('app.keep_history_on_delete') || defaultFor('app.keep_history_on_delete')"
            @change="(e: Event) => saveSetting('app.keep_history_on_delete', (e.target as HTMLSelectElement).value)"
          >
            <option value="true">保留</option>
            <option value="false">不保留</option>
          </select>
        </div>
        <div class="field">
          <label>主页自动刷新（秒，0 = 关闭）</label>
          <select
            class="input"
            :value="settingValue('app.home_refresh_secs') || defaultFor('app.home_refresh_secs')"
            @change="(e: Event) => saveSetting('app.home_refresh_secs', (e.target as HTMLSelectElement).value)"
          >
            <option value="0">关闭</option>
            <option value="30">30 秒</option>
            <option value="60">1 分钟</option>
            <option value="300">5 分钟</option>
            <option value="600">10 分钟</option>
            <option value="1800">30 分钟</option>
          </select>
        </div>
        <div class="field">
          <label>状态栏徽章自动刷新</label>
          <select
            class="input"
            :value="currentSetting('badge.refresh_secs')"
            @change="(e: Event) => saveSetting('badge.refresh_secs', (e.target as HTMLSelectElement).value)"
          >
            <option v-if="needsCurrentOption('badge.refresh_secs', BADGE_REFRESH_OPTS)" :value="currentSetting('badge.refresh_secs')">
              当前值：{{ currentSetting('badge.refresh_secs') }} 秒
            </option>
            <option value="60">1 分钟</option>
            <option value="300">5 分钟（默认）</option>
            <option value="600">10 分钟</option>
            <option value="1800">30 分钟</option>
          </select>
        </div>
        <div class="field">
          <label>桌面小组件自动刷新（秒，0 = 关闭）</label>
          <select
            class="input"
            :value="settingValue('widget.refresh_secs') || defaultFor('widget.refresh_secs')"
            @change="(e: Event) => saveSetting('widget.refresh_secs', (e.target as HTMLSelectElement).value)"
          >
            <option value="0">关闭（仅手动刷新）</option>
            <option value="60">1 分钟</option>
            <option value="300">5 分钟</option>
            <option value="600">10 分钟</option>
            <option value="1800">30 分钟</option>
          </select>
        </div>
        <label class="check-row" style="align-self: end; padding-bottom: 8px">
          <input
            type="checkbox"
            :checked="autostart"
            @change="(e: Event) => saveAutostart((e.target as HTMLInputElement).checked)"
          />
          开机自启动（写入注册表启动项）
        </label>
      </div>
    </div>

    <!-- 平台凭证配置 -->
    <div class="panel" style="margin-bottom: 16px">
      <div class="panel-title">
        <span>平台凭证配置</span>
        <span class="muted">机密仅保存于 Windows 凭证管理器，数据库只存引用</span>
      </div>
      <table class="table">
        <thead>
          <tr>
            <th>平台</th>
            <th>配置状态</th>
            <th>操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="c in overview?.platform_configs ?? []" :key="c.platform_id">
            <td>{{ c.platform_id }}</td>
            <td>
              <span :class="'badge ' + (c.ready ? 'badge-ok' : 'badge-warn')">
                {{ c.ready ? "已就绪" : "未配置" }}
              </span>
              <div v-if="c.message" class="muted" style="margin-top: 4px">{{ c.message }}</div>
            </td>
            <td>
              <div v-if="CRED_FIELDS[c.platform_id]" class="actions-row" style="align-items: center">
                <input
                  v-model="credForm.value"
                  class="input mono"
                  type="password"
                  :placeholder="CRED_FIELDS[c.platform_id].label"
                  style="width: 240px"
                />
                <button
                  class="btn btn-sm btn-primary"
                  @click="
                    saveCredential(
                      c.platform_id,
                      CRED_FIELDS[c.platform_id].name,
                      credForm.value,
                    );
                    credForm.value = '';
                  "
                >
                  保存
                </button>
                <button
                  class="btn btn-sm btn-danger"
                  @click="deleteCredential(c.platform_id, CRED_FIELDS[c.platform_id].name)"
                >
                  删除
                </button>
              </div>
              <span v-else class="muted">无需凭证</span>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- 平台参数（非敏感） -->
    <div class="panel" style="margin-bottom: 16px">
      <div class="panel-title">平台参数（非敏感配置）</div>
      <div class="grid" style="grid-template-columns: repeat(2, 1fr); gap: 12px">
        <div class="field">
          <label>TRAE 企业版 API Base URL（https）</label>
          <input
            class="input mono"
            :value="settingValue('trae_enterprise.base_url')"
            placeholder="https://..."
            @change="(e: Event) => saveSetting('trae_enterprise.base_url', (e.target as HTMLInputElement).value)"
          />
        </div>
        <div class="field">
          <label>TRAE 企业版 app_id</label>
          <input
            class="input mono"
            :value="settingValue('trae_enterprise.app_id')"
            placeholder="企业控制台应用凭据 app_id"
            @change="(e: Event) => saveSetting('trae_enterprise.app_id', (e.target as HTMLInputElement).value)"
          />
        </div>
        <div class="field">
          <label>WorkBuddy / CodeBuddy 与 Qoder 个人账号</label>
          <span class="muted">无需在此配置参数，请前往「账号」页面通过桌面端导入 / 扫码 / 粘贴 Token 登录。</span>
        </div>
      </div>
    </div>

    <!-- 数据安全 -->
    <div class="panel">
      <div class="panel-title">数据安全</div>
      <div class="actions-row">
        <button class="btn btn-primary" @click="doBackup">💾 备份数据库</button>
        <span class="muted">
          所有第三方请求使用 HTTPS；Token / Secret 不进入日志与普通配置文件。
        </span>
      </div>
    </div>

    <!-- 数据管理 -->
    <div class="panel">
      <div class="panel-title">数据管理</div>
      <div class="actions-row">
        <button class="btn" @click="openDataDir">📂 打开数据文件夹</button>
        <span class="muted mono" v-if="dataDir">{{ dataDir }}</span>
      </div>
      <p class="muted" style="margin-top: 10px; font-size: 12.5px; line-height: 1.7">
        数据全部持久化在本机，卸载重装或换机迁移只需拷贝此文件夹：<br />
        · <b>agkehub.db</b> —— 账号、积分历史、签到记录、任务、日志（SQLite）<br />
        · <b>凭证管理器</b> —— Token / API Key 由 Windows 凭证管理器加密保存（控制面板 → 凭据管理器 → Windows 凭据，服务名 Agkehub）<br />
        · <b>主题与外观</b> —— 保存在 WebView 本地存储（跟随应用数据目录）<br />
        · 迁移到新电脑：复制数据文件夹 + 导出凭证管理器中的 Agkehub 条目即可。
      </p>
    </div>

    <!-- 背景图编辑弹窗（裁剪 / 预览 / 字体色 / 卡片颜色与透明度） -->
    <BgEditorModal
      v-if="bgEditor"
      :img-src="bgEditor.img"
      :target="bgEditor.target"
      :aspect="bgAspect"
      :text-color="settingValue(bgEditor.target === 'widget' ? 'widget.text_color' : 'bubble.text_color')"
      :card-color="settingValue(bgEditor.target === 'widget' ? 'widget.card_color' : 'bubble.card_color')"
      :card-alpha="Number(settingValue(bgEditor.target === 'widget' ? 'widget.card_alpha' : 'bubble.card_alpha') || 255)"
      :preview="panelPreview"
      @apply="applyBgEditor"
      @close="bgEditor = null"
    />
</template>

<style scoped>
.compact-grid {
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px 14px;
  align-items: end;
}
.compact-grid .field {
  margin-bottom: 0;
}
.compact-grid .field label {
  margin-bottom: 4px;
  font-size: 11.5px;
}
.compact-grid :deep(.input) {
  padding: 7px 10px;
  font-size: 12.5px;
}
.compact-grid .check-row {
  font-size: 12px;
  padding-bottom: 7px;
}
@media (max-width: 1100px) {
  .compact-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}
</style>
