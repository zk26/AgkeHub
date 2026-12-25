<!-- 积分趋势折线图（ECharts）：总量线递减 / 账号消耗线递增，当天居中，图例带头像可点击聚焦单线 -->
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
  series: { accountId: string; platformId: string; name: string; values: (number | null)[] }[];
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

const legendItems = computed<LegendItem[]>(() => {
  // 依赖主题变量：切主题时图例色同步刷新
  void themeId.value;
  const items: LegendItem[] = [
    { key: "__total__", name: "总量", color: cvar("--accent", "#ec4899"), platformId: "" },
  ];
  props.series.forEach((s, i) => {
    items.push({
      key: s.accountId,
      name: s.name,
      color: SERIES_COLORS[i % SERIES_COLORS.length],
      platformId: s.platformId,
    });
  });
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

  const visible = legendItems.value.filter(
    (it) => focused.value === null || focused.value === it.key,
  );

  const valueMap = new Map<string, (number | null)[]>();
  valueMap.set("__total__", props.total);
  props.series.forEach((s) => valueMap.set(s.accountId, s.values));

  const series = visible.map((it) => {
    const isTotal = it.key === "__total__";
    return {
      name: it.name,
      type: "line" as const,
      data: alignValues(valueMap.get(it.key) ?? []),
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
        const key = visible.find((it) => it.name === p.seriesName)?.key ?? "";
        const vals = valueMap.get(key) ?? [];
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

watch([() => props.days, () => props.total, () => props.series, focused, themeId], render);

onBeforeUnmount(() => {
  ro?.disconnect();
  ro = null;
  chart?.dispose();
  chart = null;
});
</script>

<template>
  <div class="trend-wrap">
    <!-- 图例：头像 + 名字，点击只看该线，再点恢复全部 -->
    <div class="trend-legend">
      <button
        v-for="it in legendItems"
        :key="it.key"
        type="button"
        class="legend-item"
        :class="{ dim: focused !== null && focused !== it.key, on: focused === it.key }"
        :title="focused === it.key ? '点击恢复全部' : '点击只看这条线'"
        @click="toggleFocus(it.key)"
      >
        <PlatformLogo :platform-id="it.platformId" :name="it.name" :size="18" />
        <span class="legend-name">{{ it.name }}</span>
      </button>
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
.trend-chart {
  width: 100%;
  height: 260px;
}
</style>
