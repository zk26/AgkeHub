<script setup lang="ts">
import { onMounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { openUrl as openExternal } from "@tauri-apps/plugin-opener";
import { pushToast, setUpdateState, updateAvailable, appVersion } from "../stores/ui";
import { onUpdateProgress, updateDownloadAndInstall } from "../api";
import Modal from "../components/Modal.vue";
import sponsorQr from "../assets/sponsor-qr.jpg";
import stickerFuture from "../assets/art/sticker-future.png";
import stickerWidget from "../assets/art/sticker-widget-girl.jpg";

const APP_VERSION = appVersion;
const AUTHOR = "ikee002";
const HOMEPAGE = "https://ikee002.top";
const REPO = "zk26/AgkeHub";
const REPO_URL = `https://github.com/${REPO}`;

const checking = ref(false);
const updateModal = ref(false);
/** 软件内更新：下载进度（null = 未在下载） */
const dlProgress = ref<number | null>(null);
const installing = ref(false);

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
const updateInfo = ref<{
  latest_version: string;
  release_url: string;
  release_notes: string | null;
  source: string;
  asset_url: string | null;
} | null>(null);

async function checkUpdate() {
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
    // 同步全局红点状态
    setUpdateState(d.has_update ? d.latest_version : null);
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

async function copySponsor() {
  try {
    await navigator.clipboard.writeText(HOMEPAGE);
    pushToast("success", "已复制主页地址，感谢支持！");
  } catch {
    pushToast("info", "复制失败，请手动截图扫码");
  }
}
</script>

<template>
  <!-- 品牌头图 -->
  <div class="panel about-hero" style="margin-bottom: 16px">
    <div class="about-hero-left">
      <div class="about-logo"><img src="/app-icon.png" alt="Agkehub logo" draggable="false" /></div>
      <div>
        <div class="about-name">Agkehub</div>
        <div class="muted">多平台 AI 账号管理中心 · 积分 / 签到 / 余额一站式</div>
      </div>
    </div>
    <div style="margin-left: auto; display: flex; align-items: center; gap: 10px">
      <div class="actions-row" style="flex-direction: column; align-items: flex-end; gap: 4px">
        <!-- 点击版本号检查更新（结果走吐司 / 弹窗）；有更新时红点提示 -->
        <button
          class="version-chip"
          :class="{ 'has-update': updateAvailable }"
          :disabled="checking"
          @click="checkUpdate"
        >
          {{ checking ? "检查中…" : `v${APP_VERSION}` }}
          <span v-if="updateAvailable" class="red-dot" />
        </button>
        <span class="muted" style="font-size: 11px">点击版本号检查更新</span>
      </div>
      <img :src="stickerFuture" alt="Agkehub 插画" class="about-hero-art" draggable="false" />
    </div>
  </div>

  <!-- 更新弹窗（有更新直接弹出） -->
  <Modal v-if="updateModal && updateInfo" title="发现新版本" width="460px" @close="updateModal = false">
    <div style="display: flex; align-items: center; gap: 10px; margin-bottom: 10px">
      <span class="badge badge-warn">新版本 v{{ updateInfo.latest_version }}</span>
      <span class="muted">当前 v{{ APP_VERSION }}</span>
      <span v-if="updateInfo.source" class="badge badge-muted" style="margin-left: auto">
        {{ sourceLabel(updateInfo.source) }}
      </span>
    </div>
    <pre v-if="updateInfo.release_notes" class="about-notes">{{ updateInfo.release_notes }}</pre>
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

  <!-- 项目信息 -->
  <div class="panel" style="margin-bottom: 16px">
    <div class="panel-title">项目信息</div>
    <div class="grid" style="grid-template-columns: auto 1fr; gap: 8px 16px">
      <span class="muted">作者</span>
      <span>{{ AUTHOR }}</span>
      <span class="muted">主页</span>
      <a class="about-link" @click.prevent="openUrl(HOMEPAGE)" href="#">{{ HOMEPAGE }}</a>
      <span class="muted">GitHub</span>
      <a class="about-link" @click.prevent="openUrl(REPO_URL)" href="#">{{ REPO_URL }}</a>
      <span class="muted">问题反馈</span>
      <a class="about-link" @click.prevent="openUrl(REPO_URL + '/issues')" href="#">
        GitHub Issues · 提交 Bug / 功能建议
      </a>
    </div>
  </div>

  <div class="about-grid">
    <!-- 功能亮点 -->
    <div class="panel">
      <div class="panel-title">功能亮点</div>
      <ul class="about-list">
        <li>多平台账号统一管理：TRAE 个人版 / 企业版、WorkBuddy、CodeBuddy、Qoder</li>
        <li>三种登录方式：桌面端凭据导入 / 扫码登录 / 手动粘贴 Token</li>
        <li>每日自动签到 + 签到记录，真实接口幂等处理</li>
        <li>其他 AI 工具余额记账（DeepSeek / Moonshot / 硅基流动 / OpenAI 自动查询）</li>
        <li>桌面余额小组件 + 系统托盘，余额随手可见</li>
        <li>8 套主题 + 外观自定义（背景图 / 主题色 / 透明度）</li>
        <li>本地 HTTP API，供其他脚本查询余额、推送流水</li>
      </ul>
    </div>

    <!-- 安全与隐私 -->
    <div class="panel">
      <div class="panel-title">安全与隐私</div>
      <ul class="about-list">
        <li>凭证仅存 Windows 凭证管理器，数据库不落明文 Token</li>
        <li>API Key 只做只读查询，不产生任何消耗性调用</li>
        <li>本地 HTTP API 仅绑定 127.0.0.1，需访问令牌</li>
        <li>日志自动脱敏，任何接口调用不采集个人数据</li>
      </ul>
    </div>
  </div>

  <!-- 赞助 -->
  <div class="panel about-sponsor">
    <div class="panel-title">
      <span>支持作者</span>
      <span class="muted">如果 Agkehub 对你有帮助，请作者喝杯咖啡 ☕</span>
    </div>
    <div class="about-sponsor-body">
      <img :src="stickerWidget" alt="Agkehub 小助手" class="sponsor-helper" draggable="false" />
      <img :src="sponsorQr" alt="赞助二维码" class="sponsor-qr" />
      <div class="about-sponsor-text">
        <div>扫码赞助支持持续开发</div>
        <div class="muted" style="margin-top: 6px">
          更多工具与更新动态见作者主页：
          <a class="about-link" @click.prevent="openUrl(HOMEPAGE)" href="#">{{ HOMEPAGE }}</a>
        </div>
        <button class="btn btn-sm" style="margin-top: 10px" @click="copySponsor">复制主页地址</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.about-hero {
  display: flex;
  align-items: center;
  gap: 16px;
}
.about-hero-left {
  display: flex;
  align-items: center;
  gap: 14px;
}
.about-logo {
  width: 54px;
  height: 54px;
  border-radius: 14px;
  background: var(--accent-grad);
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
  box-shadow: 0 6px 18px var(--accent-shadow);
}
.about-logo img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.about-name {
  font-size: 20px;
  font-weight: 700;
}
.version-chip {
  position: relative;
  border: 1px solid var(--accent-line);
  background: var(--accent-soft);
  color: var(--accent-text);
  border-radius: 999px;
  padding: 5px 14px;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
}
.version-chip:hover:not(:disabled) {
  background: var(--panel-hover);
}

/* 版本号红点（有更新） */
.red-dot {
  position: absolute;
  top: -3px;
  right: -3px;
  width: 9px;
  height: 9px;
  border-radius: 50%;
  background: #ef4444;
  animation: ver-dot-pulse 1.6s ease-in-out infinite;
}
.about-notes {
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
.about-link {
  color: var(--accent-text);
  cursor: pointer;
  text-decoration: none;
}
.about-link:hover {
  text-decoration: underline;
}
.about-list {
  margin: 0;
  padding-left: 18px;
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 13px;
  color: var(--text-1);
}
.about-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 16px;
  margin-bottom: 16px;
}
.about-sponsor-body {
  display: flex;
  align-items: center;
  gap: 20px;
}
.about-hero-art {
  width: 96px;
  height: 84px;
  object-fit: contain;
  filter: drop-shadow(0 6px 14px var(--accent-shadow, rgba(0, 0, 0, 0.14)));
  user-select: none;
}
.sponsor-helper {
  width: 110px;
  height: 110px;
  object-fit: cover;
  border-radius: 14px;
  border: 1px solid var(--border);
  user-select: none;
}
.sponsor-qr {
  width: 150px;
  height: 150px;
  border-radius: 12px;
  border: 1px solid var(--border);
  object-fit: cover;
}
.about-sponsor-text {
  font-size: 14px;
}
</style>
