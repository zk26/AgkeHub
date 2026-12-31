<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { useRoute } from "vue-router";
import { invoke } from "@tauri-apps/api/core";
import { onOauthCallback, onCheckinUpdated, accountAuthorizationCallback } from "./api";
import { pushToast, showError, useToasts, bumpCheckin, setUpdateState, updateAvailable, updateLatestVersion, appVersion } from "./stores/ui";
import { useTheme } from "./stores/theme";
import Illustration from "./components/Illustration.vue";
import ConfirmHost from "./components/ConfirmHost.vue";
import UpdateModal from "./components/UpdateModal.vue";

const route = useRoute();
const toasts = useToasts();
// 应用并恢复主题（body[data-theme]）
useTheme();
/** 更新检查弹窗（侧栏版本号点击触发；关于页有独立实例） */
const updater = ref<InstanceType<typeof UpdateModal> | null>(null);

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
      <!-- 版本号：点击检查更新；有更新时右上角红点提示 -->
      <div class="sidebar-footer">
        <span class="footer-title">多平台 AI 账号管理中心</span>
        <button
          class="ver-chip"
          :class="{ 'has-update': updateAvailable }"
          :title="updateAvailable ? `发现新版本 v${updateLatestVersion}，点击查看` : `v${appVersion}，点击检查更新`"
          @click="updateAvailable ? updater?.openKnown() : updater?.check()"
        >
          {{ updater?.checking ? "查询中…" : updateAvailable ? `v${updateLatestVersion}` : `v${appVersion}` }}
        </button>
      </div>
    </aside>

    <div class="main-area">
      <header class="topbar">
        <div>
          <div class="page-title">{{ pageTitle[route.name as string] ?? "Agkehub" }}</div>
          <div class="page-subtitle">统一管理多平台 AI 账号、积分与签到</div>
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
    <!-- 全局更新检查弹窗（侧栏版本号 / 关于页触发） -->
    <UpdateModal ref="updater" />
  </div>
</template>
