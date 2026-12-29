<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import {
  accountList,
  accountSetWidgetVisible,
  creditGet,
  creditHistory,
  creditRefreshAll,
  creditStatistics,
} from "../api";
import type { Account, CreditInfo, CreditSnapshot, CreditStatistics } from "../api/types";
import { fmtAvail, fmtNum, fmtTime } from "../utils/status";
import { pushToast, showError } from "../stores/ui";
import EmptyState from "../components/EmptyState.vue";
import PlatformLogo from "../components/PlatformLogo.vue";

const accounts = ref<Account[]>([]);
const credits = ref<Map<string, CreditInfo>>(new Map());
const stats = ref<CreditStatistics | null>(null);
const loading = ref(true);
const refreshing = ref(false);

// 历史面板
const historyAccount = ref<Account | null>(null);
const history = ref<CreditSnapshot[]>([]);
const historyTotal = ref(0);

const withCredit = computed(() => accounts.value);

async function load() {
  loading.value = true;
  try {
    // 先加载账号列表，立即渲染
    const a = await accountList();
    accounts.value = a;
    loading.value = false;
    // 后台并行加载统计与各账号积分缓存
    const s = await creditStatistics().catch(() => null);
    if (s) stats.value = s;
    // 逐账号渐进填充积分（不触发网络刷新）
    const results = await Promise.allSettled(
      a.map((acc) => creditGet(acc.id, false)),
    );
    const map = new Map<string, CreditInfo>();
    results.forEach((r, i) => {
      if (r.status === "fulfilled") map.set(a[i].id, r.value);
    });
    credits.value = map;
  } catch (err) {
    showError(err, "加载积分数据失败");
    loading.value = false;
  }
}
onMounted(load);

function creditOf(acc: Account): CreditInfo | undefined {
  return credits.value.get(acc.id);
}

async function refreshOne(acc: Account) {
  try {
    const info = await creditGet(acc.id, true);
    credits.value.set(acc.id, info);
    if (info.data_status === "unsupported") {
      pushToast("info", "该平台未提供公开积分查询接口");
    } else {
      pushToast("success", "积分已刷新");
    }
  } catch (err) {
    const e = err as { code?: string; message?: string };
    if (e?.code === "UNSUPPORTED_CAPABILITY") {
      pushToast("info", "该平台未提供公开积分查询接口");
    } else {
      showError(err, "刷新失败");
    }
  }
}

async function refreshAll() {
  refreshing.value = true;
  try {
    const items = await creditRefreshAll({});
    const okCount = items.filter((i) => i.ok).length;
    pushToast(
      "success",
      `批量刷新完成：${okCount}/${items.length} 成功（不支持的平台已单独标注）`,
      6000,
    );
    await load();
  } catch (err) {
    showError(err, "批量刷新失败");
  } finally {
    refreshing.value = false;
  }
}

async function openHistory(acc: Account) {
  historyAccount.value = acc;
  try {
    const page = await creditHistory({ account_id: acc.id, page: 1, page_size: 60 });
    history.value = page.items;
    historyTotal.value = page.total;
  } catch (err) {
    showError(err, "查询积分历史失败");
  }
}

function dataStatusMeta(s: string) {
  if (s === "ok") return { text: "正常", cls: "badge-ok" };
  if (s === "unsupported") return { text: "平台不支持", cls: "badge-muted" };
  return { text: "异常", cls: "badge-err" };
}

async function toggleWidgetVisible(acc: Account, visible: boolean) {
  // 乐观更新，失败回滚
  const prev = acc.widget_visible;
  acc.widget_visible = visible;
  try {
    await accountSetWidgetVisible(acc.id, visible);
    pushToast("success", visible ? "已在小组件中展示" : "已从小组件中隐藏");
  } catch (err) {
    acc.widget_visible = prev;
    showError(err, "更新小组件可见性失败");
  }
}
</script>

<template>
  <div class="panel" style="margin-bottom: 16px">
    <div class="actions-row" style="align-items: center">
      <button class="btn btn-primary" :disabled="refreshing" @click="refreshAll">
        ⟳ {{ refreshing ? "刷新中…" : "批量刷新全部" }}
      </button>
      <span class="muted">
        可信积分总量：{{ fmtNum(stats?.total_available_credits) }}
        {{ stats?.unit ?? "" }}（仅统计来源可靠数据，{{ stats?.accounts_with_data ?? 0 }} 个账号）
        · 今日 {{ fmtNum(stats?.today_gained) }} · 近7天 {{ fmtNum(stats?.last_7_days_delta) }} ·
        近30天 {{ fmtNum(stats?.last_30_days_delta) }}
      </span>
    </div>
  </div>

  <div v-if="loading" class="muted">加载中…</div>
  <EmptyState
    v-else-if="withCredit.length === 0"
    title="暂无账号积分"
    desc="添加账号后点击「刷新全部」即可查询各平台真实积分余额"
  >
    <button class="btn btn-primary" @click="$router.push('/accounts')">去添加账号</button>
  </EmptyState>
  <div v-else class="grid" style="grid-template-columns: repeat(auto-fill, minmax(300px, 1fr))">
    <div v-for="a in withCredit" :key="a.id" class="stat-card">
      <div style="display: flex; align-items: center; gap: 10px; margin-bottom: 12px">
        <PlatformLogo :platform-id="a.platform_id" :name="a.platform_id" />
        <div style="flex: 1">
          <div>{{ a.account_name }}</div>
          <div class="muted">{{ a.platform_id }}</div>
        </div>
        <span :class="'badge ' + dataStatusMeta(creditOf(a)?.data_status ?? 'unsupported').cls">
          {{ dataStatusMeta(creditOf(a)?.data_status ?? "unsupported").text }}
        </span>
      </div>
      <div style="display: flex; align-items: baseline; gap: 8px">
        <span style="font-size: 24px; font-weight: 700" class="grad-text">
          {{ fmtAvail(creditOf(a)?.available_credits) }}
        </span>
        <span class="muted">/ 总量 {{ fmtNum(creditOf(a)?.total_credits) }} {{ creditOf(a)?.unit ?? "" }}</span>
      </div>
      <div class="muted" style="margin-top: 4px">
        更新于 {{ fmtTime(creditOf(a)?.updated_at) }}
      </div>
      <div class="actions-row" style="margin-top: 12px; align-items: center">
        <button class="btn btn-sm" @click="refreshOne(a)">刷新</button>
        <button class="btn btn-sm" @click="openHistory(a)">历史</button>
        <label class="widget-check" title="是否在桌面小组件中展示该账号">
          <input
            type="checkbox"
            :checked="a.widget_visible !== false"
            @change="toggleWidgetVisible(a, ($event.target as HTMLInputElement).checked)"
          />
          小组件展示
        </label>
      </div>
    </div>
  </div>

  <!-- 积分历史 -->
  <div
    v-if="historyAccount"
    class="modal-mask"
    @click.self="historyAccount = null"
  >
    <div class="modal" style="width: min(680px, 92vw)">
      <div class="modal-title">积分历史：{{ historyAccount.account_name }}</div>
      <div v-if="history.length === 0" class="empty" style="padding: 20px 0">
        暂无历史快照（该平台可能不支持积分查询）
      </div>
      <table v-else class="table">
        <thead>
          <tr>
            <th>时间</th>
            <th>可用</th>
            <th>总量</th>
            <th>已用</th>
            <th>单位</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="s in history" :key="s.id">
            <td class="muted">{{ fmtTime(s.recorded_at) }}</td>
            <td>{{ fmtNum(s.available_credits) }}</td>
            <td>{{ fmtNum(s.total_credits) }}</td>
            <td>{{ fmtNum(s.used_credits) }}</td>
            <td>{{ s.unit }}</td>
          </tr>
        </tbody>
      </table>
      <div class="modal-actions">
        <button class="btn" @click="historyAccount = null">关闭</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.grad-text {
  background: var(--accent-grad);
  -webkit-background-clip: text;
  background-clip: text;
  color: transparent;
}
.widget-check {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  margin-left: auto;
  font-size: 12px;
  color: var(--text-muted, #78909c);
  cursor: pointer;
  user-select: none;
  white-space: nowrap;
}
.widget-check input {
  accent-color: var(--accent, #ec4899);
  cursor: pointer;
}
</style>
