// 主题管理：localStorage 持久化 + body[data-theme] 切换
// 同时把当前主题写入后端设置表，供原生 Win32 悬浮窗（widget_native.rs）同步配色
import { ref } from "vue";
import { settingsSet } from "../api";

export interface ThemeDef {
  id: string;
  name: string;
  desc: string;
  swatch: string[];
}

export const THEMES: ThemeDef[] = [
  { id: "cute", name: "草莓奶油", desc: "默认 · 浅色甜粉", swatch: ["#fdf2f6", "#ec4899", "#f472b6"] },
  { id: "fire", name: "暖橙火", desc: "浅色 · 活力橙", swatch: ["#fff8f3", "#ea580c", "#f79255"] },
  { id: "ember", name: "暖棕夜", desc: "深色 · 炉火棕", swatch: ["#15120f", "#f97316", "#fb923c"] },
  { id: "tech", name: "深夜电蓝", desc: "深色 · 科技青", swatch: ["#0b0f1d", "#38bdf8", "#22d3ee"] },
  { id: "deep", name: "深空蓝紫", desc: "深色 · 蓝紫", swatch: ["#0a0e27", "#4f7cff", "#8b5cf6"] },
  { id: "minimal", name: "雾灰简约", desc: "浅色 · 极简灰", swatch: ["#fafafa", "#475569", "#64748b"] },
  { id: "forest", name: "静谧森绿", desc: "深色 · 森林绿", swatch: ["#0d1a13", "#22c55e", "#4ade80"] },
  { id: "gold", name: "黑金轻奢", desc: "深色 · 黑金", swatch: ["#12110e", "#d4a017", "#f0c75e"] },
];

const STORAGE_KEY = "agkehub.theme";
export const theme = ref<string>(localStorage.getItem(STORAGE_KEY) || "cute");

// 一次性清理：旧版「外观自定义」残留（背景图/自定义色/透明度），已移除该功能
localStorage.removeItem("agkehub.appearance");

export function useTheme() {
  const apply = (id: string) => {
    if (!THEMES.some((t) => t.id === id)) return;
    theme.value = id;
    document.body.dataset.theme = id;
    localStorage.setItem(STORAGE_KEY, id);
    // 同步给原生悬浮窗（失败静默，不影响主题切换）
    void settingsSet("widget.theme", id).catch(() => {});
  };
  // 启动时恢复（App.vue onMounted 调用）
  apply(theme.value);
  return { theme, apply };
}
