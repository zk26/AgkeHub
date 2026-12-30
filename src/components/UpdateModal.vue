<script setup lang="ts">
// 更新检查 + 更新弹窗（关于页与侧栏版本号共用）：check() 触发检查，结果走吐司/弹窗
import { onMounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { openUrl as openExternal } from "@tauri-apps/plugin-opener";
import { pushToast, setUpdateState, appVersion, updateDetails } from "../stores/ui";
import { onUpdateProgress, updateDownloadAndInstall } from "../api";
import Modal from "./Modal.vue";

const APP_VERSION = appVersion;
const checking = ref(false);
const updateModal = ref(false);
/** 软件内更新：下载进度（null = 未在下载） */
const dlProgress = ref<number | null>(null);
const installing = ref(false);
const updateInfo = ref<{
  latest_version: string;
  release_url: string;
  release_notes: string | null;
  source: string;
  asset_url: string | null;
} | null>(null);

onMounted(async () => {
  const un = await onUpdateProgress((p) => {
    dlProgress.value = p.percent;
  });
  window.addEventListener("beforeunload", () => un());
});

/** 更新来源标签（后端源标识 → 用户可读文案） */
function sourceLabel(s: string): string {
  switch (s) {
    case "gitee":
      return "来源：Gitee 镜像（国内快）";
    case "ghfast":
    case "ghproxy":
      return "来源：GitHub 代理加速";
    default:
      return "来源：GitHub";
  }
}

async function check() {
  if (checking.value) return;
  checking.value = true;
  updateModal.value = false;
  updateInfo.value = null;
  try {
    const res = await invoke<{ success: boolean; data: {
      has_update: boolean;
      latest_version: string;
      release_url: string;
      release_notes: string | null;
      source: string;
      asset_url: string | null;
    } }>("update_check");
    const d = res.data;
    // 同步全局红点状态（详情一并缓存，红点亮起时点击版本号直接开弹窗）
    setUpdateState(
      d.has_update ? d.latest_version : null,
      d.has_update
        ? {
            latest_version: d.latest_version,
            release_url: d.release_url,
            release_notes: d.release_notes,
            source: d.source,
            asset_url: d.asset_url,
          }
        : null,
    );
    if (d.has_update) {
      // 有更新直接弹窗展示
      updateInfo.value = {
        latest_version: d.latest_version,
        release_url: d.release_url,
        release_notes: d.release_notes,
        source: d.source,
        asset_url: d.asset_url,
      };
      updateModal.value = true;
    } else {
      pushToast("success", `已是最新版本 v${APP_VERSION.value}`);
    }
  } catch (err) {
    const msg = (err as { message?: string })?.message ?? "检查更新失败";
    pushToast("error", `检查更新失败：${msg}`);
  } finally {
    checking.value = false;
  }
}

/** 红点已亮（已检查到更新）：直接打开缓存的更新弹窗，不再重复请求 */
function openKnown() {
  if (updateDetails.value) {
    updateInfo.value = { ...updateDetails.value };
    updateModal.value = true;
  } else {
    void check();
  }
}

/** 软件内更新：下载安装包并自动运行安装 */
async function installInApp() {
  if (installing.value) return;
  installing.value = true;
  dlProgress.value = 0;
  try {
    const msg = await updateDownloadAndInstall();
    pushToast("success", msg, 6000);
  } catch (err) {
    const e = err as { message?: string };
    pushToast("error", `软件内更新失败：${e?.message ?? "未知错误"}`, 6000);
  } finally {
    installing.value = false;
    setTimeout(() => (dlProgress.value = null), 1500);
  }
}

async function openUrl(url: string) {
  // 用系统浏览器打开；不能用 window.open（WebView2 里会生成空白窗口）
  try {
    await openExternal(url);
  } catch {
    pushToast("info", "浏览器打开失败，请手动访问：" + url);
  }
}

defineExpose({ check, openKnown, checking });
</script>

<template>
  <!-- 更新弹窗（有更新直接弹出） -->
  <Modal v-if="updateModal && updateInfo" title="发现新版本" width="460px" @close="updateModal = false">
    <div style="display: flex; align-items: center; gap: 10px; margin-bottom: 10px">
      <span class="badge badge-warn">新版本 v{{ updateInfo.latest_version }}</span>
      <span class="muted">当前 v{{ APP_VERSION }}</span>
      <span v-if="updateInfo.source" class="badge badge-muted" style="margin-left: auto">
        {{ sourceLabel(updateInfo.source) }}
      </span>
    </div>
    <pre v-if="updateInfo.release_notes" class="update-notes">{{ updateInfo.release_notes }}</pre>
    <div v-if="dlProgress !== null" style="margin: 8px 0 4px">
      <div class="muted" style="margin-bottom: 4px">
        {{ installing ? "下载中…" : "下载完成，正在启动安装…" }}（{{ dlProgress }}%）
      </div>
      <div style="height: 6px; border-radius: 3px; background: var(--bg-2, rgba(0,0,0,.08)); overflow: hidden">
        <div :style="{ width: dlProgress + '%', height: '100%', background: 'var(--accent)', transition: 'width .3s' }" />
      </div>
    </div>
    <div class="modal-actions">
      <button class="btn" @click="updateModal = false">稍后再说</button>
      <button
        class="btn btn-primary"
        :disabled="installing || dlProgress !== null"
        :title="updateInfo.asset_url ? undefined : '该 Release 未提供安装包资产，请前往下载页'"
        @click="installInApp"
      >
        {{ dlProgress !== null ? `${dlProgress}%` : "软件内更新" }}
      </button>
      <button class="btn" @click="openUrl(updateInfo.release_url)">前往下载页</button>
    </div>
  </Modal>
</template>

<style scoped>
.update-notes {
  margin: 10px 0 0;
  padding: 10px;
  background: var(--panel);
  border-radius: 8px;
  font-size: 12px;
  white-space: pre-wrap;
  max-height: 160px;
  overflow: auto;
  font-family: inherit;
}
</style>
