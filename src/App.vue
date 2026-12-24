<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { useRoute, useRouter } from "vue-router";
import { invoke } from "@tauri-apps/api/core";
import { onOauthCallback, onCheckinUpdated, accountAuthorizationCallback } from "./api";
import { pushToast, showError, useToasts, bumpCheckin, setUpdateState, updateAvailable, updateLatestVersion } from "./stores/ui";
import { useTheme } from "./stores/theme";
import Illustration from "./components/Illustration.vue";
import ConfirmHost from "./components/ConfirmHost.vue";

const route = useRoute();
const router = useRouter();
const toasts = useToasts();
const widgetPinned = ref(false);
// 应用并恢复主题（body[data-theme]）
useTheme();

async function toggleWidget() {
  try {
    const msg = await invoke<{ success: boolean; data: string }>("widget_toggle");
    widgetPinned.value = !widgetPinned.value;
    pushToast("success", msg.data);
  } catch (err) {
    showError(err, "小组件操作失败");
  }
}

// —— 任务栏余额徽章（胶囊：圆环额度 + 活跃账号 logo，悬停显示详情面板）——
const badgeOn = ref(false);

async function loadBadgeStatus() {
  try {
    const res = await invoke<{ success: boolean; data: boolean }>("tray_badge_status");
    badgeOn.value = res.data;
  } catch {
    badgeOn.value = false;
  }
}

async function toggleBadge() {
  try {
    const msg = await invoke<{ success: boolean; data: string }>("tray_badge_toggle");
    badgeOn.value = !badgeOn.value;
    pushToast("success", msg.data);
  } catch (err) {
    showError(err, "任务栏徽章操作失败");
  }
}

// —— 状态栏显示（托盘悬浮气泡余额概览）——
const traySummary = ref(true);

async function loadTraySummary() {
  try {
    const res = await invoke<{
      success: boolean;
      data: { settings: [string, string][] };
    }>("settings_get_all");
    traySummary.value =
      res.data.settings.find(([k]) => k === "app.tray_summary")?.[1] !== "0";
  } catch {
    traySummary.value = true;
  }
}

async function toggleTraySummary() {
  const next = traySummary.value ? "0" : "1";
  try {
    await invoke("settings_set", { key: "app.tray_summary", value: next });
    traySummary.value = next === "1";
    pushToast(
      "success",
      traySummary.value
        ? "状态栏显示已开启：鼠标悬浮任务栏托盘图标即可查看各账号余额"
        : "状态栏显示已关闭",
    );
  } catch (err) {
    showError(err, "设置失败");
  }
}

const navItems = [
  { path: "/", label: "仪表盘", icon: "◈" },
  { path: "/accounts", label: "账号管理", icon: "◉" },
  { path: "/credits", label: "积分中心", icon: "✦" },
  { path: "/checkin", label: "签到中心", icon: "✓" },
  { path: "/tools", label: "AI 工具余额", icon: "◇" },
  { path: "/tasks", label: "任务中心", icon: "◷" },
  { path: "/logs", label: "运行日志", icon: "☰" },
  { path: "/settings", label: "设置", icon: "⚙" },
  { path: "/about", label: "关于", icon: "♡" },
];

const pageTitle: Record<string, string> = {
  dashboard: "仪表盘",
  accounts: "账号管理",
  credits: "积分中心",
  checkin: "签到中心",
  tools: "AI 工具余额",
  tasks: "任务中心",
  logs: "运行日志",
  settings: "设置",
  about: "关于",
};

const unlisten = ref<(() => void) | null>(null);

onMounted(async () => {
  void loadTraySummary();
  void loadBadgeStatus();
  // OAuth 回调事件：由 Rust 本机监听线程发出
  const un = await onOauthCallback(async (payload) => {
    pushToast("info", "已收到平台授权回调，正在完成授权…");
    try {
      const outcome = await accountAuthorizationCallback({
        account_id: payload.account_id,
        code: payload.code,
        oauth_state: payload.state,
      });
      pushToast(
        "success",
        `授权成功：${outcome.nickname ?? outcome.platform_account_id ?? "账号"}`,
      );
    } catch (err) {
      showError(err, "授权回调处理失败");
    }
  });
  // 签到数据变更：全局广播给仪表盘 / 签到页（watch checkinTick）
  const unCheckin = await onCheckinUpdated(() => bumpCheckin());
  unlisten.value = () => {
    un();
    unCheckin();
  };
  // 启动静默检查更新（3 秒后，失败不提示），有更新时版本号显示红点
  setTimeout(async () => {
    try {
      const res = await invoke<{ success: boolean; data: { has_update: boolean; latest_version: string } }>("update_check");
      setUpdateState(res.data.has_update ? res.data.latest_version : null);
    } catch {
      /* 静默失败 */
    }
  }, 3000);
});

/** 点击侧栏版本号 → 跳关于页检查更新 */
function goAbout() {
  if (route.path === "/about") return;
  void router.push("/about");
}

onUnmounted(() => {
  unlisten.value?.();
});

// 用 dialog 插件测试插件可用性（保持轻量，不做多余初始化）
void invoke;
</script>

<template>
  <div class="app-shell">
    <aside class="sidebar">
      <div class="brand">
        <img src="/app-icon.png" alt="Agkehub" />
        <div class="brand-name">Agkehub</div>
      </div>
      <nav>
        <router-link
          v-for="item in navItems"
          :key="item.path"
          :to="item.path"
          class="nav-item"
          :class="{ active: route.path === item.path }"
        >
          <span class="icon">{{ item.icon }}</span>
          <span>{{ item.label }}</span>
        </router-link>
      </nav>
      <!-- 侧边栏底部：随主题变化的装饰插画 -->
      <div class="sidebar-illus">
        <Illustration compact />
      </div>
      <!-- 版本号：点击跳关于页检查更新，有更新时显示红点；标题与版本号同一行 -->
      <button class="sidebar-footer" :title="updateAvailable ? `发现新版本 v${updateLatestVersion}` : '点击查看关于页'" @click="goAbout">
        <span class="footer-title">多平台 AI 账号管理中心</span>
        <span class="ver-chip" :class="{ 'has-update': updateAvailable }">
          {{ updateAvailable ? `v${updateLatestVersion}` : "v2.0.5" }}
        </span>
      </button>
    </aside>

    <div class="main-area">
      <header class="topbar">
        <div>
          <div class="page-title">{{ pageTitle[route.name as string] ?? "Agkehub" }}</div>
          <div class="page-subtitle">统一管理多平台 AI 账号、积分与签到</div>
        </div>
        <div style="margin-left: auto; display: flex; gap: 8px">
          <button class="btn" @click="toggleTraySummary">
            ◔ {{ traySummary ? "关闭状态栏显示" : "启动状态栏显示" }}
          </button>
          <button class="btn" @click="toggleBadge">
            ◍ {{ badgeOn ? "关闭任务栏徽章" : "启动任务栏徽章" }}
          </button>
          <button class="btn" @click="toggleWidget">
            ◫ {{ widgetPinned ? "关闭桌面小组件" : "固定余额到桌面" }}
          </button>
        </div>
      </header>
      <main class="content">
        <router-view />
      </main>
    </div>

    <div class="toast-host">
      <div
        v-for="t in toasts.toasts"
        :key="t.id"
        class="toast"
        :class="`toast-${t.type}`"
        @click="toasts.toasts = toasts.toasts.filter((x) => x.id !== t.id)"
      >
        {{ t.message }}
      </div>
    </div>

    <!-- 全局主题化确认/信息弹窗（替代原生 confirm/alert） -->
    <ConfirmHost />
  </div>
</template>
