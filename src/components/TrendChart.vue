<!-- 积分趋势折线图（ECharts）：各账号可用额度，当天居中，图例带头像可点击聚焦单线 -->
<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import * as echarts from "echarts/core";
import type { ComposeOption, EChartsType } from "echarts/core";
import { LineChart } from "echarts/charts";
import type { LineSeriesOption } from "echarts/charts";
import { GridComponent, MarkLineComponent, TooltipComponent } from "echarts/components";
import type {
  GridComponentOption,
  MarkLineComponentOption,
  TooltipComponentOption,
} from "echarts/components";
import { CanvasRenderer } from "echarts/renderers";
import PlatformLogo from "./PlatformLogo.vue";
import { theme as themeId } from "../stores/theme";

echarts.use([LineChart, GridComponent, MarkLineComponent, TooltipComponent, CanvasRenderer]);

type EChartsOption = ComposeOption<
  LineSeriesOption | GridComponentOption | MarkLineComponentOption | TooltipComponentOption
>;

const props = defineProps<{
  days: string[];
  total: (number | null)[];
  series: {
    accountId: string;
    platformId: string;
    name: string;
    deleted?: boolean;
    values: (number | null)[];
  }[];
}>();

/** 图例行：总量 + 各账号（key 用于点击聚焦） */
interface LegendItem {
  key: string;
  name: string;
  color: string;
  platformId: string;
}

const SERIES_COLORS = ["#3b82f6", "#10b981", "#a855f7", "#f97316", "#06b6d4", "#f43f5e"];

function cvar(name: string, fallback: string): string {
  if (typeof getComputedStyle === "undefined") return fallback;
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return v || fallback;
}

/** 在册账号系列 / 已删除账号系列（后者聚合成一个图例） */
const normalSeries = computed(() => props.series.filter((s) => !s.deleted));
const deletedSeries = computed(() => props.series.filter((s) => s.deleted));

/** 已删除账号展开状态：展开后图例下方列出各删除账号（账号 1/账号 2…） */
const deletedExpanded = ref(false);
function toggleDeletedExpand() {
  deletedExpanded.value = !deletedExpanded.value;
  // 收起时若正聚焦某个删除子线，恢复全部
  if (
    !deletedExpanded.value &&
    focused.value !== null &&
    deletedSeries.value.some((s) => s.accountId === focused.value)
  ) {
    focused.value = null;
  }
}

/** 已删除账号的每日合计（全部为 null 的天保持 null） */
const deletedAggValues = computed<(number | null)[]>(() => {
  const out: (number | null)[] = new Array(props.days.length).fill(null);
  for (const s of deletedSeries.value) {
    s.values.forEach((v, i) => {
      if (v != null && i < out.length) out[i] = (out[i] ?? 0) + v;
    });
  }
  return out;
});

/** 展开后的删除子项（名字稳定用于 tooltip 匹配） */
const deletedSubItems = computed(() =>
  deletedSeries.value.map((s, i) => ({
    key: s.accountId,
    name: `账号 ${i + 1}`,
    platformId: s.platformId,
    color: SERIES_COLORS[(normalSeries.value.length + i) % SERIES_COLORS.length],
    values: s.values,
  })),
);

const legendItems = computed<LegendItem[]>(() => {
  // 依赖主题变量：切主题时图例色同步刷新
  void themeId.value;
  const items: LegendItem[] = [
    { key: "__total__", name: "总量", color: cvar("--accent", "#ec4899"), platformId: "" },
  ];
  normalSeries.value.forEach((s, i) => {
    items.push({
      key: s.accountId,
      name: s.name,
      color: SERIES_COLORS[i % SERIES_COLORS.length],
      platformId: s.platformId,
    });
  });
  if (deletedSeries.value.length > 0) {
    items.push({
      key: "__deleted__",
      name: "已删除账号",
      color: cvar("--text-2", "#98989e"),
      platformId: deletedSeries.value[0]?.platformId ?? "",
    });
  }
  return items;
});

/** 聚焦模式：null = 全部显示；否则只看该线 */
const focused = ref<string | null>(null);
function toggleFocus(key: string) {
  focused.value = focused.value === key ? null : key;
}

// ============ x 轴：当天居中（左半历史 + 右半未来留白） ============
const layout = computed(() => {
  const n = props.days.length;
  const k = Math.max(n - 1, 4);
  const base = props.days[n - 1].split("-").map(Number);
  const fmtOffset = (off: number) => {
    const d = new Date(base[0], base[1] - 1, base[2]);
    d.setDate(d.getDate() + off);
    return `${d.getMonth() + 1}-${String(d.getDate()).padStart(2, "0")}`;
  };
  const categories: string[] = [];
  for (let off = -k; off <= k; off++) categories.push(fmtOffset(off));
  return { n, k, categories };
});

function alignValues(vals: (number | null)[]): (number | null)[] {
  const { n, k, categories } = layout.value;
  const out: (number | null)[] = new Array(categories.length).fill(null);
  for (let i = 0; i < n && i < vals.length; i++) out[i - (n - 1) + k] = vals[i];
  return out;
}

function fmtNum(v: number, digits = 2): string {
  return Number(v)
    .toFixed(digits)
    .replace(/\.?0+$/, "");
}

// ============ ECharts 渲染 ============
const boxEl = ref<HTMLDivElement | null>(null);
let chart: EChartsType | null = null;
let ro: ResizeObserver | null = null;

function buildOption(): EChartsOption {
  const accent = cvar("--accent", "#ec4899");
  const textSub = cvar("--text-2", "#98989e");
  const border = cvar("--border", "rgba(0,0,0,0.08)");
  const { k, categories } = layout.value;

  // 决定画哪些线：聚焦时只画对应一条；否则总量 + 在册账号 +（聚合/展开的）已删除账号
  type Line = {
    key: string;
    name: string;
    color: string;
    values: (number | null)[];
    isTotal: boolean;
  };
  const deletedColor = cvar("--text-2", "#98989e");
  const lines: Line[] = [];
  const totalLine: Line = {
    key: "__total__",
    name: "总量",
    color: cvar("--accent", "#ec4899"),
    values: props.total,
    isTotal: true,
  };
  const aggLine: Line = {
    key: "__deleted__",
    name: "已删除账号",
    color: deletedColor,
    values: deletedAggValues.value,
    isTotal: false,
  };
  if (focused.value === null) {
    lines.push(totalLine);
    for (const s of normalSeries.value) {
      lines.push({
        key: s.accountId,
        name: s.name,
        color: SERIES_COLORS[normalSeries.value.indexOf(s) % SERIES_COLORS.length],
        values: s.values,
        isTotal: false,
      });
    }
    if (deletedSeries.value.length > 0) {
      if (deletedExpanded.value) {
        for (const sub of deletedSubItems.value) {
          lines.push({ key: sub.key, name: sub.name, color: sub.color, values: sub.values, isTotal: false });
        }
      } else {
        lines.push(aggLine);
      }
    }
  } else if (focused.value === "__total__") {
    lines.push(totalLine);
  } else if (focused.value === "__deleted__") {
    lines.push(aggLine);
  } else {
    const n = normalSeries.value.find((s) => s.accountId === focused.value);
    if (n) {
      lines.push({
        key: n.accountId,
        name: n.name,
        color: SERIES_COLORS[normalSeries.value.indexOf(n) % SERIES_COLORS.length],
        values: n.values,
        isTotal: false,
      });
    } else {
      const sub = deletedSubItems.value.find((s) => s.key === focused.value);
      if (sub) {
        lines.push({ key: sub.key, name: sub.name, color: sub.color, values: sub.values, isTotal: false });
      }
    }
  }

  const series = lines.map((it) => {
    const isTotal = it.isTotal;
    return {
      name: it.name,
      type: "line" as const,
      data: alignValues(it.values),
      smooth: 0.3,
      symbol: "circle",
      symbolSize: isTotal ? 7 : 5,
      showSymbol: true,
      lineStyle: { width: isTotal ? 3 : 1.8, color: it.color },
      itemStyle: { color: it.color },
      emphasis: { focus: "series" as const, scale: 1.5 },
      // 当天参考线（挂在总量线上）
      markLine: isTotal
        ? {
            silent: true,
            symbol: "none",
            lineStyle: { type: "dashed" as const, color: accent, opacity: 0.45 },
            label: {
              show: true,
              formatter: "今天",
              position: "insideEndTop" as const,
              color: accent,
              fontSize: 11,
            },
            data: [{ xAxis: categories[k] }],
          }
        : undefined,
    };
  });

  return {
    animation: true,
    animationDuration: 900,
    animationEasing: "cubicOut",
    animationDurationUpdate: 500,
    grid: { left: 6, right: 14, top: 14, bottom: 26, containLabel: true },
    tooltip: {
      trigger: "item",
      // 两排显示：第一排 名称 + 数值（较前日增减），第二排时间；限制在容器内防超界
      confine: true,
      backgroundColor: "rgba(28,20,32,0.92)",
      borderColor: "transparent",
      padding: [7, 10],
      textStyle: { color: "#fff", fontSize: 12 },
      formatter: (params: unknown) => {
        const p = params as {
          seriesName: string;
          dataIndex: number;
          value: number | [string, number] | null;
          marker: string;
        };
        const line = lines.find((l) => l.name === p.seriesName);
        const vals = line?.values ?? [];
        const vRaw = Array.isArray(p.value) ? p.value[1] : p.value;
        const v = vRaw == null ? 0 : Number(vRaw);
        const dayIdx = p.dataIndex - k + (layout.value.n - 1);
        const prev = dayIdx > 0 ? vals[dayIdx - 1] : null;
        const delta = prev == null ? null : v - prev;
        const deltaTxt =
          delta == null
            ? ""
            : `（较前日 ${delta > 0 ? "+" : ""}${fmtNum(delta)}）`;
        const day = props.days[dayIdx] ?? "";
        return `${p.marker}${p.seriesName} ${fmtNum(v)}${deltaTxt}<br/><span style="opacity:.65">${day}</span>`;
      },
    },
    xAxis: {
      type: "category",
      data: categories,
      boundaryGap: false,
      axisLine: { lineStyle: { color: border } },
      axisTick: { show: false },
      axisLabel: { color: textSub, fontSize: 11 },
    },
    yAxis: {
      type: "value",
      splitLine: { lineStyle: { color: border, type: "dashed" } },
      axisLabel: {
        color: textSub,
        fontSize: 11,
        formatter: (v: number) => (v >= 1000 ? `${(v / 1000).toFixed(1)}k` : String(v)),
      },
    },
    series,
  };
}

function render() {
  if (!boxEl.value) return;
  if (!chart) {
    chart = echarts.init(boxEl.value, undefined, { renderer: "canvas" });
  }
  chart.setOption(buildOption(), { notMerge: true });
}

onMounted(() => {
  render();
  if (typeof ResizeObserver !== "undefined" && boxEl.value) {
    ro = new ResizeObserver(() => chart?.resize());
    ro.observe(boxEl.value);
  }
});

watch([() => props.days, () => props.total, () => props.series, focused, deletedExpanded, themeId], render);

onBeforeUnmount(() => {
  ro?.disconnect();
  ro = null;
  chart?.dispose();
  chart = null;
});
</script>

<template>
  <div class="trend-wrap">
    <!-- 图例：头像 + 名字 + 颜色点，点击只看该线，再点恢复全部；已删除账号聚合在最后，气泡展开 -->
    <div class="trend-legend">
      <template v-for="it in legendItems" :key="it.key">
        <!-- 常规图例项 -->
        <button
          v-if="it.key !== '__deleted__'"
          type="button"
          class="legend-item"
          :class="{
            dim: focused !== null && focused !== it.key,
            on: focused === it.key,
          }"
          :title="focused === it.key ? '点击恢复全部' : '点击只看这条线'"
          @click="toggleFocus(it.key)"
        >
          <PlatformLogo :platform-id="it.platformId" :name="it.name" :size="18" />
          <span class="legend-name">{{ it.name }}</span>
          <span class="legend-dot" :style="{ background: it.color }" />
        </button>
        <!-- 已删除账号 + 气泡展开 -->
        <div v-else class="legend-anchor">
          <button
            type="button"
            class="legend-item"
            :class="{ on: deletedExpanded }"
            :title="deletedExpanded ? '点击收起已删除账号' : '点击展开已删除账号'"
            @click="toggleDeletedExpand()"
          >
            <PlatformLogo :platform-id="it.platformId" :name="it.name" :size="18" />
            <span class="legend-name">{{ it.name }}</span>
            <span class="legend-dot" :style="{ background: it.color }" />
            <span class="legend-caret">{{ deletedExpanded ? "▾" : "▸" }}</span>
          </button>
          <!-- 气泡浮层：不挤压下方图表 -->
          <div v-if="deletedExpanded && deletedSubItems.length" class="legend-popover">
            <button
              v-for="sub in deletedSubItems"
              :key="sub.key"
              type="button"
              class="legend-item legend-sub"
              :class="{ dim: focused !== null && focused !== sub.key, on: focused === sub.key }"
              :title="focused === sub.key ? '点击恢复全部' : '点击只看这条线'"
              @click="toggleFocus(sub.key)"
            >
              <PlatformLogo :platform-id="sub.platformId" :name="sub.name" :size="18" />
              <span class="legend-name">{{ sub.name }}</span>
              <span class="legend-dot" :style="{ background: sub.color }" />
            </button>
          </div>
        </div>
      </template>
    </div>
    <div ref="boxEl" class="trend-chart"></div>
  </div>
</template>

<style scoped>
.trend-wrap {
  width: 100%;
}
.trend-legend {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 10px;
  margin-bottom: 8px;
}
.legend-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 3px 9px 3px 4px;
  border: 1px solid var(--border, rgba(0, 0, 0, 0.08));
  border-radius: 999px;
  background: var(--panel, #fff);
  font-size: 12px;
  color: var(--text-1, #333);
  cursor: pointer;
  transition:
    opacity 0.18s ease,
    border-color 0.18s ease,
    transform 0.18s ease;
}
.legend-item:hover {
  border-color: var(--accent-line, #f472b6);
  transform: translateY(-1px);
}
.legend-item.dim {
  opacity: 0.38;
}
.legend-item.on {
  border-color: var(--accent-line, #f472b6);
  box-shadow: 0 0 0 2px var(--accent-soft, rgba(236, 72, 153, 0.15));
}
.legend-name {
  max-width: 110px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.legend-caret {
  font-size: 10px;
  opacity: 0.7;
}
.legend-sub {
  padding-left: 10px;
}
.legend-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex: none;
}
/* 已删除账号锚点：气泡浮层定位参照 */
.legend-anchor {
  position: relative;
  display: inline-flex;
}
/* 气泡浮层：悬浮显示，不挤压下方图表 */
.legend-popover {
  position: absolute;
  top: calc(100% + 6px);
  left: 0;
  z-index: 30;
  display: flex;
  flex-wrap: wrap;
  gap: 6px 8px;
  padding: 8px 10px;
  min-width: 220px;
  max-width: 480px;
  background: var(--panel, #fff);
  border: 1px solid var(--border, rgba(0, 0, 0, 0.1));
  border-radius: 12px;
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.14);
  animation: popIn 0.16s ease;
}
@keyframes popIn {
  from {
    opacity: 0;
    transform: translateY(-4px);
  }
  to {
    opacity: 1;
    transform: translateY(0);
  }
}
.trend-chart {
  width: 100%;
  height: 260px;
}
</style>
