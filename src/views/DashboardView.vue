<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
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

function trendAccountName(accountId: string): string {
  const acc = accounts.value.find((a) => a.id === accountId);
  return acc ? acc.account_name : "已删账号";
}

// 每账号曲线配色（总和线用主题强调色）
const SERIES_COLORS = ["#3b82f6", "#10b981", "#a855f7", "#f97316", "#06b6d4", "#f43f5e"];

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
      return { text: "查询中…", cls: "badge badge-muted" };
  }
}

// 后端签到数据变更（批量/单次签到完成、自动轮、人工确认）→ 实时刷新"今日已签到"
watch(checkinTick, () => {
  void load();
});

/** 折线图几何计算：路径、坐标轴刻度、数据点（带悬停提示）
 * 语义：总量线 = 总剩余余额（消耗递减）；各账号线 = 累计消耗（递增）。
 * x 轴以“今天”为中心（右侧留白给未来日期，趋势线随天数向右延伸）。
 */
const trendChart = computed(() => {
  const t = trend.value;
  if (!t || t.days.length === 0) return null;
  const all: number[] = [];
  for (const v of t.total) if (v != null) all.push(v);
  for (const s of t.series) for (const v of s.values) if (v != null) all.push(v);
  if (all.length === 0) return null;

  const W = 760, H = 250, padL = 56, padR = 14, padT = 16, padB = 30;
  const yMax = Math.max(...all) * 1.08 || 1;
  const n = t.days.length;
  // 当天居中：窗口 [-k, +k] 天，k 至少 4 天未来视野
  const k = Math.max(n - 1, 4);
  const x = (i: number) =>
    padL + ((k + (i - (n - 1))) / (2 * k)) * (W - padL - padR);
  const y = (v: number) => padT + (1 - v / yMax) * (H - padT - padB);
  const todayX = x(n - 1);

  const line = (vals: (number | null)[]) => {
    let d = "";
    let started = false;
    vals.forEach((v, i) => {
      if (v == null) {
        started = false;
        return;
      }
      d += (started ? " L " : "M ") + x(i).toFixed(1) + " " + y(v).toFixed(1) + " ";
      started = true;
    });
    return d.trim();
  };

  const dots = (vals: (number | null)[], label: string) =>
    vals
      .map((v, i) =>
        v == null
          ? null
          : { cx: x(i), cy: y(v), title: `${label} · ${t.days[i]}：${v.toFixed(2)}` },
      )
      .filter(Boolean) as { cx: number; cy: number; title: string }[];

  // 横轴日期标签：覆盖整个窗口（含右侧未来日期），均匀取样；今天加粗高亮
  const base = t.days[n - 1].split("-").map(Number);
  const fmtOffset = (off: number) => {
    const d = new Date(base[0], base[1] - 1, base[2]);
    d.setDate(d.getDate() + off);
    return `${d.getMonth() + 1}-${String(d.getDate()).padStart(2, "0")}`;
  };
  const xLabels: { x: number; label: string; isToday: boolean; future: boolean }[] = [];
  const slots = 2 * k + 1;
  const step = Math.max(1, Math.ceil(slots / 6));
  for (let j = 0; j < slots; j += step) {
    const off = j - k;
    xLabels.push({ x: padL + (j / (2 * k)) * (W - padL - padR), label: fmtOffset(off), isToday: off === 0, future: off > 0 });
  }
  if ((slots - 1) % step !== 0) {
    xLabels.push({ x: padL + W - padL - padR, label: fmtOffset(k), isToday: false, future: true });
  }
  // 保证“今天”标签存在（可能未落在取样点上）
  if (!xLabels.some((l) => l.isToday)) {
    xLabels.push({ x: todayX, label: fmtOffset(0), isToday: true, future: false });
  }

  const yTicks: { y: number; label: string }[] = [];
  for (let i = 0; i <= 4; i++) {
    const v = (yMax * i) / 4;
    yTicks.push({ y: y(v), label: v >= 1000 ? (v / 1000).toFixed(1) + "k" : v.toFixed(v % 1 ? 1 : 0) });
  }

  const series = t.series.map((s, idx) => ({
    name: trendAccountName(s.account_id),
    color: SERIES_COLORS[idx % SERIES_COLORS.length],
    d: line(s.values),
    dots: dots(s.values, `${trendAccountName(s.account_id)} 消耗`),
  }));

  return {
    W,
    H,
    yTicks,
    xLabels,
    todayX,
    totalD: line(t.total),
    totalDots: dots(t.total, "总剩余"),
    series,
  };
});

const authorizedCount = computed(
  () => accounts.value.filter((a) => a.auth_status === "authorized").length,
);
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

// ============ 趋势图悬浮提示 ============
const chartBox = ref<HTMLDivElement | null>(null);
const trendHover = ref<{ x: number; y: number; title: string } | null>(null);

function showTrendTip(p: { title: string; cx: number; cy: number }, e: MouseEvent) {
  const box = chartBox.value?.getBoundingClientRect();
  const svgEl = (e.currentTarget as SVGCircleElement).ownerSVGElement;
  if (!box || !svgEl) return;
  // preserveAspectRatio="none"：x/y 各自按 viewBox 拉伸比例换算
  const vb = svgEl.viewBox.baseVal;
  const sx = vb.width ? box.width / vb.width : 1;
  const sy = vb.height ? box.height / vb.height : 1;
  // 悬浮框限制在图内（宽约 130px）
  const x = Math.min(p.cx * sx + 12, box.width - 140);
  const y = Math.max(p.cy * sy - 14, 4);
  trendHover.value = { x, y, title: p.title };
}

onMounted(async () => {  void load();
  // 主页自动刷新：app.home_refresh_secs（0 = 关闭）
  try {
    const res = await invoke<{ success: boolean; data: { settings: [string, string][] } }>("settings_get_all");
    const found = res.data.settings.find(([k]) => k === "app.home_refresh_secs");
    const secs = Number(found?.[1] ?? "0");
    if (secs > 0) {
      setInterval(load, secs * 1000);
    }
  } catch {
    /* 读取失败则不启用自动刷新 */
  }
});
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
.trend-svg {
  width: 100%;
  height: auto;
  display: block;
}
/* 趋势图容器：悬浮提示的定位基准；SVG 与图例不撑出横向滚动 */
.chart-box {
  position: relative;
  overflow-x: hidden;
}
.trend-tip {
  position: absolute;
  z-index: 5;
  padding: 5px 9px;
  border-radius: 7px;
  background: var(--panel, rgba(0, 0, 0, 0.75));
  color: var(--text-1);
  font-size: 12px;
  white-space: nowrap;
  pointer-events: none;
  box-shadow: 0 4px 14px rgba(0, 0, 0, 0.18);
  border: 1px solid var(--border);
}
.trend-tick {
  font-size: 10px;
  fill: var(--text-2);
}
.trend-legend {
  display: flex;
  align-items: center;
  gap: 16px;
  flex-wrap: wrap;
  margin-bottom: 8px;
  max-height: 58px;
  overflow-y: auto;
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
.legend-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-2);
}
.legend-line {
  width: 14px;
  height: 3px;
  border-radius: 2px;
  display: inline-block;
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
        <div class="stat-label">账号总数</div>
        <div class="stat-value">{{ accounts.length }}</div>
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
      <div class="stat-card stat-link" @click="$router.push('/about')">
        <div class="stat-label">已接入平台</div>
        <div class="stat-value">{{ platforms.length }}</div>
        <div class="muted">
          {{ platforms.map((p) => p.platform_name).join(" / ") }}
        </div>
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
          <button class="btn btn-sm" style="margin-left: auto" @click="$router.push('/checkin')">
            签到中心
          </button>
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

    <!-- 积分趋势（折线图） -->
    <div class="panel" style="margin-top: 16px">
      <div class="panel-title">
        <span>积分趋势</span>
        <span class="muted" style="margin-left: auto">近 14 天 · 当天居中 · 总剩余递减 / 消耗递增 · {{ stats?.unit ?? "credits" }}</span>
      </div>
      <div v-if="!trendChart" class="empty" style="padding: 24px 0">
        <div class="empty-icon">↗</div>
        趋势数据积累中：每天刷新积分后会自动生成曲线
      </div>
      <template v-else>
        <div ref="chartBox" class="chart-box">
        <div class="trend-legend">
          <span class="legend-item">
            <i class="legend-line" style="background: var(--accent)" />
            总剩余（递减）
          </span>
          <span v-for="s in trendChart.series" :key="s.name" class="legend-item">
            <i class="legend-line" :style="{ background: s.color }" />
            {{ s.name }} 消耗
          </span>
        </div>
        <svg
          :viewBox="`0 0 ${trendChart.W} ${trendChart.H}`"
          class="trend-svg"
          preserveAspectRatio="none"
        >
          <!-- 网格线与纵轴 -->
          <g v-for="tick in trendChart.yTicks" :key="tick.y">
            <line
              :x1="56" :x2="trendChart.W - 14" :y1="tick.y" :y2="tick.y"
              stroke="var(--border)" stroke-width="1" stroke-dasharray="3 4"
            />
            <text :x="48" :y="tick.y + 4" text-anchor="end" class="trend-tick">
              {{ tick.label }}
            </text>
          </g>
          <!-- 当天参考线（x 轴以今天为中心） -->
          <line
            :x1="trendChart.todayX" :x2="trendChart.todayX"
            :y1="16" :y2="trendChart.H - 30"
            stroke="var(--accent)" stroke-width="1" stroke-dasharray="4 4" opacity="0.4"
          />
          <!-- 横轴日期 -->
          <text
            v-for="lb in trendChart.xLabels" :key="'x' + lb.x"
            :x="lb.x" :y="trendChart.H - 8" text-anchor="middle" class="trend-tick"
            :style="lb.isToday ? 'fill: var(--accent); font-weight: 700' : lb.future ? 'opacity: 0.45' : ''"
          >
            {{ lb.isToday ? `今天 ${lb.label}` : lb.label }}
          </text>
          <!-- 每账号曲线 -->
          <path
            v-for="s in trendChart.series" :key="'p' + s.name"
            :d="s.d" fill="none" :stroke="s.color" stroke-width="1.6"
            stroke-linecap="round" stroke-linejoin="round" opacity="0.85"
          />
          <template v-for="s in trendChart.series" :key="'g' + s.name">
            <circle
              v-for="(p, i) in s.dots" :key="'sh' + i"
              :cx="p.cx" :cy="p.cy" r="10" fill="transparent"
              style="pointer-events: all"
              @mouseenter="showTrendTip(p, $event)"
              @mouseleave="trendHover = null"
            />
            <circle
              v-for="(p, i) in s.dots" :key="'sd' + i"
              :cx="p.cx" :cy="p.cy" r="2.6" :fill="s.color"
              @mouseenter="showTrendTip(p, $event)"
              @mouseleave="trendHover = null"
            />
          </template>
          <!-- 总和曲线（强调色，置顶） -->
          <path
            :d="trendChart.totalD" fill="none" stroke="var(--accent)" stroke-width="2.6"
            stroke-linecap="round" stroke-linejoin="round"
          />
          <template v-for="(p, i) in trendChart.totalDots" :key="'tg' + i">
            <circle :cx="p.cx" :cy="p.cy" r="10" fill="transparent" style="pointer-events: all"
              @mouseenter="showTrendTip(p, $event)"
              @mouseleave="trendHover = null"
            />
            <circle :cx="p.cx" :cy="p.cy" r="3.4" fill="var(--accent)"
              @mouseenter="showTrendTip(p, $event)"
              @mouseleave="trendHover = null"
            />
          </template>
        </svg>
        <!-- 趋势悬浮提示（div 实现比 SVG title 可靠） -->
        <div
          v-if="trendHover"
          class="trend-tip"
          :style="{ left: trendHover.x + 'px', top: trendHover.y + 'px' }"
        >
          {{ trendHover.title }}
        </div>
        </div>
      </template>
    </div>
  </template>
</template>
