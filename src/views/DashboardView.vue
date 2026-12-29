<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import {
  accountList,
  checkinGetAllStatus,
  creditGet,
  creditStatistics,
  creditTrend,
  platformList,
} from "../api";
import type {
  Account,
  CheckinStatusInfo,
  CreditInfo,
  CreditStatistics,
  CreditTrend,
  PlatformSummary,
} from "../api/types";
import PlatformLogo from "../components/PlatformLogo.vue";
import TrendChart from "../components/TrendChart.vue";
import { showError, checkinTick } from "../stores/ui";
import { fmtNum } from "../utils/status";

const platforms = ref<PlatformSummary[]>([]);
const accounts = ref<Account[]>([]);

function platformName(id: string): string {
  return platforms.value.find((p) => p.platform_id === id)?.platform_name ?? id;
}

/** 每账号积分缓存（读后端快照，不发网络请求） */
const perAccountCredits = ref<CreditInfo[]>([]);

interface DistEntry {
  key: string;
  platformId: string;
  label: string;
  available: number | null;
  total: number | null;
  unit: string;
}

/** 分布条目：按账号逐条拆分（如 WorkBuddy / CodeBuddy · 小号 / 大号） */
const distributionEntries = computed<DistEntry[]>(() => {
  const entries: DistEntry[] = [];
  for (const acc of accounts.value) {
    const info = perAccountCredits.value.find((c) => c.account_id === acc.id);
    if (!info || info.data_status !== "ok") continue;
    if (info.available_credits == null && info.total_credits == null) continue;
    entries.push({
      key: acc.id,
      platformId: acc.platform_id,
      label: `${platformName(acc.platform_id)} · ${acc.account_name}`,
      available: info.available_credits,
      total: info.total_credits,
      unit: info.unit,
    });
  }
  return entries;
});
const checkinStatuses = ref<CheckinStatusInfo[]>([]);
const stats = ref<CreditStatistics | null>(null);
const trend = ref<CreditTrend | null>(null);
const loading = ref(true);
const detailLoading = ref(true);

function checkinStatusOf(accountId: string): string | undefined {
  return checkinStatuses.value.find((s) => s.account_id === accountId)?.status;
}

function checkinMeta(status: string | undefined): { text: string; cls: string } {
  switch (status) {
    case "checked_in":
      return { text: "已签到", cls: "badge badge-ok" };
    case "not_checked_in":
      return { text: "未签到", cls: "badge badge-warn" };
    case "manual_required":
      return { text: "人工确认", cls: "badge badge-muted" };
    case "failed":
      return { text: "失败", cls: "badge badge-err" };
    case "skipped":
      return { text: "已跳过", cls: "badge badge-muted" };
    default:
      return { text: "查询中…", cls: "badge badge-muted badge-loading" };
  }
}

// 后端签到数据变更（批量/单次签到完成、自动轮、人工确认）→ 实时刷新"今日已签到"
watch(checkinTick, () => {
  void load();
});

/** 趋势图系列数据（ECharts：图例带头像，点击名字/头像只看该线）。
 * 已删除账号不再显示（二次导入覆盖后旧记录会迁移复用，不会残留「已删账号」） */
const trendSeries = computed(() =>
  (trend.value?.series ?? [])
    .map((s) => {
      const acc = accounts.value.find((a) => a.id === s.account_id);
      return {
        accountId: s.account_id,
        platformId: s.platform_id,
        name: acc ? acc.account_name : "",
        deleted: !acc,
        values: s.values,
      };
    })
    .filter((s) => !s.deleted),
);

/** 趋势图是否有可信数据点 */
const hasTrendData = computed(() => {
  const t = trend.value;
  if (!t || t.days.length === 0) return false;
  if (t.total.some((v) => v != null)) return true;
  return t.series.some((s) => s.values.some((v) => v != null));
});

const authorizedCount = computed(
  () => accounts.value.filter((a) => a.auth_status === "authorized").length,
);
/** 账号覆盖的平台数（用于统计卡「账号 ✦ 平台」） */
const platformCount = computed(() => new Set(accounts.value.map((a) => a.platform_id)).size);
const checkedInToday = computed(
  () => checkinStatuses.value.filter((s) => s.status === "checked_in").length,
);
const manualPending = computed(
  () =>
    checkinStatuses.value.filter(
      (s) => s.status === "manual_required" || s.status === "not_checked_in",
    ).length,
);

async function load() {
  loading.value = true;
  try {
    // 第一批：本地数据，立即渲染框架
    const [p, a] = await Promise.all([platformList(), accountList()]);
    platforms.value = p;
    accounts.value = a;
    loading.value = false;
    // 第二批：涉及网络查询的状态数据，后台补齐
    try {
      const [c, s] = await Promise.all([checkinGetAllStatus(), creditStatistics()]);
      checkinStatuses.value = c;
      stats.value = s;
    } catch {
      // 状态数据失败不阻塞仪表盘
    }
    // 每账号积分（读本地快照）用于分布按账号拆分
    try {
      perAccountCredits.value = await Promise.all(
        a.map((acc) => creditGet(acc.id, false).catch(() => null)),
      ).then((list) => list.filter((x): x is CreditInfo => x != null));
    } catch {
      // 忽略
    }
    // 趋势数据单独拉取，失败不阻塞
    try {
      trend.value = await creditTrend(14);
    } catch {
      // 忽略
    }
  } catch (err) {
    showError(err, "加载仪表盘数据失败");
  } finally {
    loading.value = false;
    detailLoading.value = false;
  }
}

// ============ 主页自动查询（设置 app.home_refresh_secs，0 = 关闭） ============
const homeRefreshSecs = ref(0);
const autoQueryOn = ref(false);
const queryStopped = ref(false);
let homeTimer: ReturnType<typeof setInterval> | null = null;

function stopAutoQuery() {
  if (homeTimer != null) {
    clearInterval(homeTimer);
    homeTimer = null;
  }
}

function startAutoQuery() {
  stopAutoQuery();
  if (homeRefreshSecs.value > 0 && !queryStopped.value) {
    homeTimer = setInterval(load, homeRefreshSecs.value * 1000);
  }
}

/** 设置了自动查询时显示「停止查询」；点击暂停/恢复 */
function toggleAutoQuery() {
  queryStopped.value = !queryStopped.value;
  if (queryStopped.value) stopAutoQuery();
  else startAutoQuery();
}

onMounted(async () => {
  void load();
  // 主页自动刷新：app.home_refresh_secs（0 = 关闭）
  try {
    const res = await invoke<{ success: boolean; data: { settings: [string, string][] } }>("settings_get_all");
    const found = res.data.settings.find(([k]) => k === "app.home_refresh_secs");
    homeRefreshSecs.value = Number(found?.[1] ?? "0");
    if (homeRefreshSecs.value > 0) {
      autoQueryOn.value = true;
      startAutoQuery();
    }
  } catch {
    /* 读取失败则不启用自动刷新 */
  }
});

// 页面卸载清理定时器，杜绝泄漏（资源占用压到极低）
onUnmounted(stopAutoQuery);
</script>

<style scoped>
.quick-start {
  display: flex;
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
}
.qs-step {
  display: flex;
  align-items: center;
  gap: 10px;
  flex: 1;
  min-width: 220px;
}
.qs-num {
  width: 26px;
  height: 26px;
  border-radius: 50%;
  background: var(--accent-grad);
  color: #fff;
  font-weight: 700;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 13px;
  flex-shrink: 0;
}
.qs-step > div {
  flex: 1;
}
.qs-arrow {
  color: var(--text-2);
}
.stat-link {
  cursor: pointer;
  transition:
    transform 0.15s ease,
    border-color 0.15s ease;
}
.stat-link:hover {
  transform: translateY(-2px);
  border-color: var(--accent-line);
}
/* 面板内容最多显示 4 条，其余内部滚动 */
.scroll-area {
  max-height: 176px;
  overflow-y: auto;
  padding-right: 4px;
}
.scroll-area::-webkit-scrollbar {
  width: 6px;
}
.scroll-area::-webkit-scrollbar-thumb {
  background: var(--border);
  border-radius: 3px;
}
.dist-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
/* 「查询中…」徽章：圆点脉冲 + 轻微明暗浮动，表示后台正在查询 */
.badge-loading {
  animation: badge-breathe 1.2s ease-in-out infinite;
}
.badge-loading .dot {
  animation: dot-pulse 1.2s ease-in-out infinite;
}
@keyframes badge-breathe {
  0%,
  100% {
    opacity: 0.62;
  }
  50% {
    opacity: 1;
  }
}
@keyframes dot-pulse {
  0%,
  100% {
    transform: scale(0.72);
    opacity: 0.45;
  }
  50% {
    transform: scale(1.18);
    opacity: 1;
  }
}
.checkin-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.checkin-row {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--panel);
}
.checkin-info {
  min-width: 0;
}
.checkin-name {
  font-weight: 600;
  font-size: 13px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 180px;
}
.checkin-sub {
  font-size: 11px;
  margin-top: 2px;
}
/* 「账号 ✦ 平台」分隔符：颜色随主题强调色变化 */
.stat-sep {
  color: var(--accent);
  font-size: 0.62em;
  margin: 0 3px;
  vertical-align: 2px;
}
</style>

<template>
  <!-- 骨架屏：本地数据加载前占位 -->
  <div v-if="loading" class="dash-skeleton">
    <div class="grid" style="grid-template-columns: repeat(4, 1fr); margin-bottom: 20px">
      <div v-for="i in 4" :key="i" class="skeleton sk-card" />
    </div>
    <div class="grid" style="grid-template-columns: 1fr 1fr">
      <div class="skeleton sk-panel" />
      <div class="skeleton sk-panel" />
    </div>
  </div>
  <template v-else>
    <!-- 新手引导 -->
    <div v-if="accounts.length === 0" class="panel quick-start" style="margin-bottom: 16px">
      <div class="qs-step">
        <span class="qs-num">1</span>
        <div>
          <div style="font-weight: 600">添加账号</div>
          <div class="muted">桌面端导入 / 扫码登录 / 粘贴 Token 三种方式</div>
        </div>
        <button class="btn btn-primary btn-sm" @click="$router.push('/accounts')">去添加</button>
      </div>
      <div class="qs-arrow">→</div>
      <div class="qs-step">
        <span class="qs-num">2</span>
        <div>
          <div style="font-weight: 600">刷新积分与签到</div>
          <div class="muted">一键批量签到，积分余额实时查询</div>
        </div>
        <button class="btn btn-sm" @click="$router.push('/checkin')">签到中心</button>
      </div>
      <div class="qs-arrow">→</div>
      <div class="qs-step">
        <span class="qs-num">3</span>
        <div>
          <div style="font-weight: 600">固定余额到桌面</div>
          <div class="muted">小组件常驻桌面，余额随手可见</div>
        </div>
        <button class="btn btn-sm" @click="$router.push('/about')">了解更多</button>
      </div>
    </div>

    <div class="grid" style="grid-template-columns: repeat(4, 1fr); margin-bottom: 20px">
      <div class="stat-card stat-link" @click="$router.push('/accounts')">
        <div class="stat-label">账号 / 平台</div>
        <div class="stat-value">
          {{ accounts.length }} <span class="stat-sep">✦</span> {{ platformCount }}
        </div>
        <div class="muted">已授权 {{ authorizedCount }} 个 · 点击管理</div>
      </div>
      <div class="stat-card stat-link" @click="$router.push('/credits')">
        <div class="stat-label">可用积分</div>
        <div class="stat-value grad">
          {{ fmtNum(stats?.total_available_credits) }}
          <span class="muted" style="font-size: 13px">{{ stats?.unit ?? "" }}</span>
        </div>
        <div class="muted">覆盖 {{ stats?.accounts_with_data ?? 0 }} 个账号 · 点击查看</div>
      </div>
      <div class="stat-card stat-link" @click="$router.push('/checkin')">
        <div class="stat-label">今日已签到</div>
        <div class="stat-value" style="color: var(--success)">{{ checkedInToday }}</div>
        <div class="muted">{{ manualPending }} 个账号待处理 · 点击签到</div>
      </div>
      <div class="stat-card stat-link" @click="$router.push('/credits')">
        <div class="stat-label">已使用的积分</div>
        <div class="stat-value" style="color: var(--warning, #f59e0b)">
          {{ fmtNum(stats?.total_used_credits) }}
          <span class="muted" style="font-size: 13px">{{ stats?.unit ?? "" }}</span>
        </div>
        <div class="muted">覆盖 {{ stats?.accounts_with_data ?? 0 }} 个账号 · 点击查看</div>
      </div>
    </div>

    <div class="grid" style="grid-template-columns: 1fr 1fr">
      <div class="panel">
        <div class="panel-title">
          <span>平台积分分布</span>
          <button v-if="distributionEntries.length" class="btn btn-sm" style="margin-left: auto" @click="$router.push('/credits')">
            积分中心
          </button>
        </div>
        <div
          v-if="!distributionEntries.length"
          class="empty"
          style="padding: 28px 0"
        >
          <div class="empty-icon">✦</div>
          暂无可信积分数据（仅统计来源可靠的接口数据）
        </div>
        <div v-else class="scroll-area">
          <div
            v-for="d in distributionEntries"
            :key="d.key"
            style="margin-bottom: 12px"
          >
            <div style="display: flex; justify-content: space-between; margin-bottom: 6px; gap: 8px">
              <span style="display: inline-flex; align-items: center; gap: 7px; min-width: 0">
                <PlatformLogo :platform-id="d.platformId" :name="platformName(d.platformId)" :size="18" />
                <span class="dist-label">{{ d.label }}</span>
              </span>
              <span class="muted" style="white-space: nowrap">
                {{ fmtNum(d.available) }} / {{ fmtNum(d.total) }} {{ d.unit }}
              </span>
            </div>
            <div
              style="
                height: 8px;
                border-radius: 4px;
                background: var(--panel-hover);
                overflow: hidden;
              "
            >
              <div
                :style="{
                  height: '100%',
                  borderRadius: '4px',
                  width:
                    d.total && d.available
                      ? Math.min(100, (d.available / d.total) * 100) + '%'
                      : '100%',
                  background: 'var(--accent-grad)',
                }"
              />
            </div>
          </div>
        </div>
      </div>

      <div class="panel">
        <div class="panel-title">
          <span>今日签到</span>
          <span style="margin-left: auto; display: inline-flex; gap: 8px">
            <button
              v-if="autoQueryOn"
              class="btn btn-sm"
              :class="queryStopped ? 'btn-primary' : ''"
              :title="queryStopped ? '恢复自动查询' : '暂停自动查询'"
              @click="toggleAutoQuery"
            >
              {{ queryStopped ? "恢复查询" : "停止查询" }}
            </button>
            <button class="btn btn-sm" @click="$router.push('/checkin')">
              签到中心
            </button>
          </span>
        </div>
        <div v-if="accounts.length === 0" class="empty" style="padding: 28px 0">
          <div class="empty-icon">✓</div>
          添加账号后可一键签到
        </div>
        <div v-else class="checkin-list scroll-area">
          <div v-for="a in accounts" :key="a.id" class="checkin-row">
            <PlatformLogo :platform-id="a.platform_id" :name="platformName(a.platform_id)" :size="28" />
            <div class="checkin-info">
              <div class="checkin-name">{{ a.account_name }}</div>
              <div class="muted checkin-sub">{{ platformName(a.platform_id) }}</div>
            </div>
            <span :class="checkinMeta(checkinStatusOf(a.id)).cls" style="margin-left: auto">
              <span class="dot" />{{ checkinMeta(checkinStatusOf(a.id)).text }}
            </span>
          </div>
        </div>
      </div>
    </div>

    <!-- 积分趋势（ECharts 折线图） -->
    <div class="panel" style="margin-top: 16px">
      <div class="panel-title">
        <span>积分趋势</span>
        <span class="muted" style="margin-left: auto">近 14 天 · 当天居中 · 可用额度 · {{ stats?.unit ?? "credits" }}</span>
      </div>
      <div v-if="!hasTrendData" class="empty" style="padding: 24px 0">
        <div class="empty-icon">↗</div>
        趋势数据积累中：每天刷新积分后会自动生成曲线
      </div>
      <TrendChart v-else :days="trend!.days" :total="trend!.total" :series="trendSeries" />
    </div>
  </template>
</template>
