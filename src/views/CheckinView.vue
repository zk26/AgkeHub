<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import {
  accountList,
  checkinConfirmManual,
  checkinExecute,
  checkinGetAllStatus,
  checkinHistory,
  checkinOpenOfficial,
  checkinPrepareBatch,
  taskGet,
} from "../api";
import type {
  Account,
  CheckinPrepareResult,
  CheckinRecord,
  CheckinStatusInfo,
  TaskRecord,
} from "../api/types";
import { checkinStatusMeta, fmtTime } from "../utils/status";
import { pushToast, showError, checkinTick } from "../stores/ui";
import EmptyState from "../components/EmptyState.vue";
import PlatformLogo from "../components/PlatformLogo.vue";

const accounts = ref<Account[]>([]);
const statuses = ref<CheckinStatusInfo[]>([]);
const loading = ref(true);
const preparing = ref(false);
const prepareResult = ref<CheckinPrepareResult | null>(null);

// 批量签到勾选（默认全选，load 时重置）
const selected = ref<Set<string>>(new Set());
function toggleSelect(id: string, on: boolean) {
  if (on) selected.value.add(id);
  else selected.value.delete(id);
  // 触发响应式更新
  selected.value = new Set(selected.value);
  persistSelection();
}
const selectedCount = computed(() => selected.value.size);

// 人工确认弹窗
const confirming = ref<Account | null>(null);
const confirmForm = ref({ status: "success", reward: "", date: new Date().toISOString().slice(0, 10) });

// 历史
const history = ref<CheckinRecord[]>([]);
const showHistory = ref(false);

const statusMap = computed(() => {
  const m = new Map<string, CheckinStatusInfo>();
  statuses.value.forEach((s) => m.set(s.account_id, s));
  return m;
});

async function load() {
  loading.value = true;
  try {
    const [a, s] = await Promise.all([accountList({ enabled: true }), checkinGetAllStatus()]);
    accounts.value = a;
    statuses.value = s;
    // 恢复用户勾选（与当前账号取交集；首次使用默认全选）
    let saved: string[] | null = null;
    try {
      const raw = localStorage.getItem("checkin.selected_ids");
      saved = raw ? (JSON.parse(raw) as string[]) : null;
    } catch {
      saved = null;
    }
    if (Array.isArray(saved)) {
      selected.value = new Set(a.filter((x) => saved.includes(x.id)).map((x) => x.id));
    } else {
      selected.value = new Set(a.map((x) => x.id));
    }
  } catch (err) {
    showError(err, "加载签到状态失败");
  } finally {
    loading.value = false;
  }
}

/** 勾选变化持久化，下次进入页面记住 */
function persistSelection() {
  try {
    localStorage.setItem("checkin.selected_ids", JSON.stringify([...selected.value]));
  } catch {
    /* 存储失败不影响使用 */
  }
}
onMounted(load);

// 后端签到数据变更 → 刷新列表徽章；批量签到进行中不刷新（避免重置勾选）
watch(checkinTick, () => {
  if (!preparing.value) void load();
});

async function prepare() {
  preparing.value = true;
  try {
    const ids = [...selected.value];
    prepareResult.value = await checkinPrepareBatch({
      account_ids: ids,
    });
    pushToast(
      "info",
      `准备完成：自动签到 ${prepareResult.value.supported} · 需人工 ${prepareResult.value.manual_required} · 不支持 ${prepareResult.value.unsupported} · 未授权 ${prepareResult.value.unauthorized}`,
      6000,
    );
  } catch (err) {
    showError(err, "准备批量签到失败");
  } finally {
    preparing.value = false;
  }
}

/** 轮询单个签到任务直到结束（约 90s 超时） */
function pollTask(taskId: string): Promise<boolean> {
  return new Promise((resolve) => {
    const poll = setInterval(async () => {
      try {
        const t: TaskRecord = await taskGet(taskId);
        if (t.status === "succeeded") {
          clearInterval(poll);
          resolve(true);
        } else if (t.status === "failed" || t.status === "cancelled") {
          clearInterval(poll);
          showError(new Error(t.error_message ?? "任务失败"), "签到任务失败");
          resolve(false);
        }
      } catch {
        clearInterval(poll);
        resolve(false);
      }
    }, 1500);
    setTimeout(() => {
      clearInterval(poll);
      resolve(false);
    }, 90_000);
  });
}

/** 批量签到：仅对勾选且平台支持的账号逐个执行 */
async function executeBatch() {
  const ids = [...selected.value];
  if (ids.length === 0) {
    pushToast("info", "请先勾选要参与批量签到的账号");
    return;
  }
  preparing.value = true;
  let ok = 0;
  let skipped = 0;
  let failed = 0;
  try {
    const res = await checkinPrepareBatch({ account_ids: ids });
    for (const item of res.items) {
      if (item.mode !== "supported") {
        skipped += 1;
        continue;
      }
      try {
        const { task_id } = await checkinExecute(item.account_id);
        if (await pollTask(task_id)) ok += 1;
        else failed += 1;
      } catch {
        failed += 1;
      }
    }
    const parts = [`成功 ${ok}`];
    if (skipped) parts.push(`跳过 ${skipped}（不支持/未授权）`);
    if (failed) parts.push(`失败 ${failed}`);
    pushToast(ok + failed > 0 && failed === 0 ? "success" : "info", `批量签到完成：${parts.join(" · ")}`);
    await load();
  } catch (err) {
    showError(err, "批量签到失败");
  } finally {
    preparing.value = false;
  }
}

async function executeOne(account: Account) {
  try {
    const { task_id } = await checkinExecute(account.id);
    pushToast("info", "签到任务已创建，等待执行…");
    const ok = await pollTask(task_id);
    if (ok) pushToast("success", "签到成功");
    await load();
  } catch (err) {
    const e = err as { code?: string; message?: string };
    if (e?.code === "UNSUPPORTED_CAPABILITY") {
      pushToast("info", "该平台不支持自动签到，请人工签到后确认");
    } else {
      showError(err, "执行签到失败");
    }
  }
}

async function openOfficial(account: Account) {
  try {
    const url = await checkinOpenOfficial(account.id);
    pushToast("info", `已打开官方入口：${url}`);
  } catch (err) {
    const e = err as { code?: string; message?: string };
    if (e?.code === "UNSUPPORTED_CAPABILITY") {
      pushToast("info", "该平台未提供经过验证的官方签到入口");
    } else {
      showError(err, "打开官方入口失败");
    }
  }
}

function openConfirm(account: Account) {
  confirming.value = account;
  confirmForm.value = {
    status: "success",
    reward: "",
    date: new Date().toISOString().slice(0, 10),
  };
}

async function submitConfirm() {
  if (!confirming.value) return;
  try {
    await checkinConfirmManual({
      account_id: confirming.value.id,
      checkin_date: confirmForm.value.date,
      status: confirmForm.value.status as "success" | "failed" | "skipped",
      reward: confirmForm.value.reward || null,
    });
    pushToast("success", "签到结果已确认（人工确认，非平台验证数据）");
    confirming.value = null;
    await load();
  } catch (err) {
    showError(err, "确认签到失败");
  }
}

async function loadHistory() {
  try {
    const page = await checkinHistory({ page: 1, page_size: 100 });
    history.value = page.items;
    showHistory.value = true;
  } catch (err) {
    showError(err, "查询签到历史失败");
  }
}

function statusOf(account: Account): CheckinStatusInfo | undefined {
  return statusMap.value.get(account.id);
}

const recordStatusLabels: Record<CheckinRecord["status"], string> = {
  success: "成功",
  failed: "失败",
  skipped: "已跳过",
};
</script>

<template>
  <div class="panel" style="margin-bottom: 16px">
    <div class="actions-row" style="align-items: center">
      <button class="btn btn-primary" :disabled="preparing || selectedCount === 0" @click="executeBatch">
        ⚡ {{ preparing ? "签到中…" : `批量签到（已选 ${selectedCount}）` }}
      </button>
      <button class="btn" :disabled="preparing || selectedCount === 0" @click="prepare">准备明细</button>
      <button class="btn" @click="loadHistory">历史记录</button>
      <span class="muted" v-if="prepareResult">
        自动 {{ prepareResult.supported }} · 人工 {{ prepareResult.manual_required }} · 不支持
        {{ prepareResult.unsupported }} · 未授权 {{ prepareResult.unauthorized }}
      </span>
      <span class="muted" v-else>勾选参与批量签到的账号，不支持的平台会自动跳过</span>
    </div>
  </div>

  <div v-if="loading" class="muted">加载中…</div>
  <EmptyState
    v-else-if="accounts.length === 0"
    title="暂无启用账号"
    desc="先在账号管理中添加并启用账号，即可一键批量签到；支持 TRAE、WorkBuddy / CodeBuddy、Qoder 平台"
  >
    <button class="btn btn-primary" @click="$router.push('/accounts')">去添加账号</button>
    <button class="btn" @click="$router.push('/tools')">添加 AI 工具余额</button>
  </EmptyState>
  <div v-else class="grid" style="grid-template-columns: repeat(auto-fill, minmax(320px, 1fr))">
    <div v-for="a in accounts" :key="a.id" class="stat-card" :class="{ 'card-disabled': !selected.has(a.id) }">
      <div style="display: flex; align-items: center; gap: 10px">
        <PlatformLogo :platform-id="a.platform_id" :name="a.platform_id" />
        <div style="flex: 1; min-width: 0">
          <div>{{ a.account_name }}</div>
          <div class="muted">{{ a.platform_id }}</div>
        </div>
        <label class="batch-check" title="勾选后参与批量签到">
          <input
            type="checkbox"
            :checked="selected.has(a.id)"
            @change="toggleSelect(a.id, ($event.target as HTMLInputElement).checked)"
          />
          参与批量
        </label>
        <span
          :class="
            'badge ' + checkinStatusMeta(statusOf(a)?.status ?? 'unknown').cls
          "
        >
          {{ checkinStatusMeta(statusOf(a)?.status ?? "unknown").text }}
        </span>
      </div>
      <div class="muted" style="margin: 10px 0">
        <template v-if="statusOf(a)?.status === 'manual_required' || statusOf(a)?.status === 'unknown'">
          平台无签到 API：请在官方客户端完成签到后点击「确认结果」。
        </template>
        <template v-else-if="statusOf(a)?.status === 'checked_in'">今日已完成签到 🎉</template>
        <template v-else-if="statusOf(a)?.status === 'failed'">最近一次签到失败，可重试。</template>
        <template v-else>可尝试自动签到。</template>
      </div>
      <div class="actions-row">
        <button
          v-if="prepareResult?.items.find((i) => i.account_id === a.id)?.mode === 'supported'"
          class="btn btn-sm btn-primary"
          @click="executeOne(a)"
        >
          自动签到
        </button>
        <button class="btn btn-sm" @click="openConfirm(a)">确认结果</button>
        <button class="btn btn-sm" @click="openOfficial(a)">官方入口</button>
      </div>
    </div>
  </div>

  <!-- 准备结果明细 -->
  <div v-if="prepareResult" class="panel" style="margin-top: 16px">
    <div class="panel-title">批量签到准备明细</div>
    <table class="table">
      <thead>
        <tr>
          <th>账号</th>
          <th>平台</th>
          <th>模式</th>
          <th>说明</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="i in prepareResult.items" :key="i.account_id">
          <td>{{ i.account_name }}</td>
          <td>{{ i.platform_id }}</td>
          <td>
            <span
              :class="
                'badge ' +
                (i.mode === 'supported'
                  ? 'badge-ok'
                  : i.mode === 'manual_required'
                    ? 'badge-warn'
                    : i.mode === 'unauthorized'
                      ? 'badge-err'
                      : 'badge-muted')
              "
            >
              {{ i.mode }}
            </span>
          </td>
          <td class="muted">{{ i.reason ?? "-" }}</td>
        </tr>
      </tbody>
    </table>
  </div>

  <!-- 人工确认 -->
  <div v-if="confirming" class="modal-mask" @click.self="confirming = null">
    <div class="modal">
      <div class="modal-title">确认签到结果：{{ confirming.account_name }}</div>
      <div class="field">
        <label>签到日期</label>
        <input v-model="confirmForm.date" type="date" class="input" />
      </div>
      <div class="field">
        <label>签到结果</label>
        <select v-model="confirmForm.status" class="input">
          <option value="success">签到成功</option>
          <option value="failed">签到失败</option>
          <option value="skipped">跳过</option>
        </select>
      </div>
      <div class="field">
        <label>奖励描述（可选）</label>
        <input v-model="confirmForm.reward" class="input" placeholder="例如：+10 credits" />
      </div>
      <p class="muted">该记录将标记为 manual_confirmation（人工确认），不会伪装成平台 API 验证结果。</p>
      <div class="modal-actions">
        <button class="btn" @click="confirming = null">取消</button>
        <button class="btn btn-primary" @click="submitConfirm">确认</button>
      </div>
    </div>
  </div>

  <!-- 签到历史 -->
  <div v-if="showHistory" class="modal-mask" @click.self="showHistory = false">
    <div class="modal" style="width: min(720px, 92vw)">
      <div class="modal-title">签到历史</div>
      <div v-if="history.length === 0" class="empty" style="padding: 20px 0">暂无记录</div>
      <table v-else class="table">
        <thead>
          <tr>
            <th>日期</th>
            <th>账号</th>
            <th>平台</th>
            <th>结果</th>
            <th>方式</th>
            <th>记录时间</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in history" :key="r.id">
            <td>{{ r.checkin_date }}</td>
            <td>{{ accounts.find((a) => a.id === r.account_id)?.account_name ?? r.account_id.slice(0, 8) }}</td>
            <td>{{ r.platform_id }}</td>
            <td>
              <span
                :class="
                  'badge ' +
                  (r.status === 'success' ? 'badge-ok' : r.status === 'failed' ? 'badge-err' : 'badge-muted')
                "
              >
                {{ recordStatusLabels[r.status] ?? r.status }}
              </span>
            </td>
            <td>{{ r.operation_type === 'manual_confirmation' ? '人工确认' : 'API' }}</td>
            <td class="muted">{{ fmtTime(r.created_at) }}</td>
          </tr>
        </tbody>
      </table>
      <div class="modal-actions">
        <button class="btn" @click="showHistory = false">关闭</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.batch-check {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  color: var(--text-2);
  white-space: nowrap;
  cursor: pointer;
  user-select: none;
}
.batch-check input {
  accent-color: var(--accent);
  width: 14px;
  height: 14px;
  cursor: pointer;
}
.card-disabled {
  opacity: 0.55;
}
</style>
