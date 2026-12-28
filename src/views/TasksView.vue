<script setup lang="ts">
import { onMounted, ref } from "vue";
import {
  scheduledTaskDelete,
  scheduledTaskList,
  scheduledTaskRunNow,
  scheduledTaskSave,
  scheduledTaskToggle,
  taskCancel,
  taskCreate,
  taskGetLogs,
  taskList,
  taskRetry,
} from "../api";
import type { ScheduledTask, TaskLogEntry, TaskRecord } from "../api/types";
import { fmtTime, taskStatusMeta } from "../utils/status";
import { pushToast, showError } from "../stores/ui";

const tasks = ref<TaskRecord[]>([]);
const total = ref(0);
const page = ref(1);
const pageSize = 30;
const statusFilter = ref("");
const loading = ref(true);

// 日志弹窗
const logsFor = ref<TaskRecord | null>(null);
const logs = ref<TaskLogEntry[]>([]);
const logsLoading = ref(false);
let logRequest = 0;
let listRequest = 0;

// —— 定时任务 ——
const schedList = ref<ScheduledTask[]>([]);
const showForm = ref(false);
const editing = ref<ScheduledTask | null>(null);
const form = ref({
  name: "",
  task_type: "checkin",
  schedule_kind: "daily",
  schedule_time: "09:00",
  interval_minutes: 60,
});

const TASK_TYPE_LABEL: Record<string, string> = {
  checkin: "定时签到",
  credit_refresh: "定时积分刷新",
  validate_accounts: "定时校验授权",
};

async function load() {
  const request = ++listRequest;
  loading.value = true;
  try {
    const res = await taskList({
      status: statusFilter.value || null,
      page: page.value,
      page_size: pageSize,
    });
    if (request !== listRequest) return;
    tasks.value = res.items;
    total.value = res.total;
  } catch (err) {
    if (request === listRequest) showError(err, "加载任务失败");
  } finally {
    if (request === listRequest) loading.value = false;
  }
}

async function loadSched() {
  try {
    const res = await scheduledTaskList();
    schedList.value = res.items;
  } catch (err) {
    showError(err, "加载定时任务失败");
  }
}

onMounted(() => {
  load();
  loadSched();
});

async function doCancel(t: TaskRecord) {
  try {
    await taskCancel(t.id);
    pushToast("success", "任务已取消");
    await load();
  } catch (err) {
    showError(err, "取消任务失败");
  }
}

async function doRetry(t: TaskRecord) {
  try {
    await taskRetry(t.id);
    pushToast("success", "已重新创建任务");
    await load();
  } catch (err) {
    showError(err, "重试失败");
  }
}

async function showLogs(t: TaskRecord) {
  const request = ++logRequest;
  logsFor.value = t;
  logs.value = [];
  logsLoading.value = true;
  try {
    const result = await taskGetLogs(t.id);
    if (request === logRequest) logs.value = result;
  } catch (err) {
    if (request === logRequest) showError(err, "加载任务日志失败");
  } finally {
    if (request === logRequest) logsLoading.value = false;
  }
}

async function validateAccounts() {
  try {
    const { task_ids } = await taskCreate({ task_type: "validate_accounts" });
    pushToast("info", `已创建 ${task_ids.length} 个校验任务`);
    setTimeout(load, 1500);
  } catch (err) {
    showError(err, "创建任务失败");
  }
}

function openCreate() {
  editing.value = null;
  form.value = {
    name: "",
    task_type: "checkin",
    schedule_kind: "daily",
    schedule_time: "09:00",
    interval_minutes: 60,
  };
  showForm.value = true;
}

function openEdit(t: ScheduledTask) {
  editing.value = t;
  form.value = {
    name: t.name,
    task_type: t.task_type,
    schedule_kind: t.schedule_kind,
    schedule_time: t.schedule_time ?? "09:00",
    interval_minutes: t.interval_minutes ?? 60,
  };
  showForm.value = true;
}

async function saveSched() {
  try {
    await scheduledTaskSave({
      id: editing.value?.id ?? null,
      name: form.value.name,
      task_type: form.value.task_type,
      schedule_kind: form.value.schedule_kind,
      schedule_time:
        form.value.schedule_kind === "daily" ? form.value.schedule_time : null,
      interval_minutes:
        form.value.schedule_kind === "interval"
          ? Number(form.value.interval_minutes) || 60
          : null,
    });
    pushToast("success", editing.value ? "定时任务已更新" : "定时任务已创建");
    showForm.value = false;
    await loadSched();
  } catch (err) {
    showError(err, "保存定时任务失败");
  }
}

async function removeSched(t: ScheduledTask) {
  try {
    await scheduledTaskDelete(t.id);
    pushToast("success", "已删除定时任务");
    await loadSched();
  } catch (err) {
    showError(err, "删除失败");
  }
}

async function toggleSched(t: ScheduledTask) {
  try {
    await scheduledTaskToggle(t.id, !t.enabled);
    await loadSched();
  } catch (err) {
    showError(err, "切换开关失败");
  }
}

async function runSched(t: ScheduledTask) {
  try {
    await scheduledTaskRunNow(t.id);
    pushToast("success", "已触发执行，稍后可在下方执行记录查看");
    setTimeout(load, 1500);
  } catch (err) {
    showError(err, "执行失败");
  }
}

function schedDesc(t: ScheduledTask): string {
  if (t.schedule_kind === "interval") return `每隔 ${t.interval_minutes ?? 60} 分钟`;
  return `每天 ${t.schedule_time ?? "09:00"}`;
}

function taskTypeName(t: string): string {
  const map: Record<string, string> = {
    credit_refresh: "积分刷新",
    checkin: "自动签到",
    validate_accounts: "授权校验",
    account_validate: "授权校验",
  };
  return map[t] ?? t;
}
</script>

<template>
  <!-- 定时任务 -->
  <div class="panel" style="margin-bottom: 16px">
    <div class="panel-title" style="display: flex; align-items: center; gap: 10px">
      <span>定时任务</span>
      <span class="muted">定时签到 / 定时刷新积分 / 定时校验，到点自动执行</span>
      <button class="btn btn-primary btn-sm" style="margin-left: auto" @click="openCreate">
        ＋ 新建定时任务
      </button>
    </div>

    <div v-if="schedList.length === 0" class="muted" style="padding: 8px 2px">
      暂无定时任务，点击右上角新建。例如：每天 09:00 自动签到。
    </div>
    <table v-else class="table">
      <thead>
        <tr>
          <th>名称</th>
          <th>类型</th>
          <th>计划</th>
          <th>下次执行</th>
          <th>上次结果</th>
          <th>启用</th>
          <th style="width: 220px">操作</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="t in schedList" :key="t.id">
          <td>{{ t.name }}</td>
          <td>{{ TASK_TYPE_LABEL[t.task_type] ?? t.task_type }}</td>
          <td class="mono">{{ schedDesc(t) }}</td>
          <td class="muted">{{ t.next_run_at ? fmtTime(t.next_run_at) : "—" }}</td>
          <td class="muted" style="max-width: 220px">
            {{ t.last_result ?? "尚未执行" }}
          </td>
          <td>
            <span
              class="badge"
              :class="t.enabled ? 'badge-success' : 'badge-muted'"
              style="cursor: pointer"
              @click="toggleSched(t)"
            >
              {{ t.enabled ? "已启用" : "已停用" }}
            </span>
          </td>
          <td>
            <div class="actions-row">
              <button class="btn btn-sm" @click="runSched(t)">立即执行</button>
              <button class="btn btn-sm" @click="openEdit(t)">编辑</button>
              <button class="btn btn-sm btn-danger" @click="removeSched(t)">删除</button>
            </div>
          </td>
        </tr>
      </tbody>
    </table>
  </div>

  <!-- 新建/编辑定时任务 -->
  <div v-if="showForm" class="modal-mask" @click.self="showForm = false">
    <div class="modal" style="width: min(480px, 92vw)">
      <div class="modal-title">{{ editing ? "编辑定时任务" : "新建定时任务" }}</div>
      <div class="field">
        <label>名称</label>
        <input v-model="form.name" class="input" placeholder="例如：每日签到" />
      </div>
      <div class="field">
        <label>任务类型</label>
        <select v-model="form.task_type" class="input">
          <option value="checkin">定时签到</option>
          <option value="credit_refresh">定时积分刷新</option>
          <option value="validate_accounts">定时校验授权</option>
        </select>
      </div>
      <div class="field">
        <label>执行计划</label>
        <select v-model="form.schedule_kind" class="input">
          <option value="daily">每天固定时间</option>
          <option value="interval">每隔 N 分钟</option>
        </select>
      </div>
      <div v-if="form.schedule_kind === 'daily'" class="field">
        <label>每天执行时间</label>
        <input v-model="form.schedule_time" type="time" class="input" />
      </div>
      <div v-else class="field">
        <label>间隔（分钟，最少 5）</label>
        <input
          v-model.number="form.interval_minutes"
          type="number"
          min="5"
          class="input"
        />
      </div>
      <div class="modal-actions">
        <button class="btn" @click="showForm = false">取消</button>
        <button class="btn btn-primary" @click="saveSched">保存</button>
      </div>
    </div>
  </div>

  <!-- 执行记录 -->
  <div class="panel" style="margin-bottom: 16px">
    <div class="actions-row" style="align-items: center">
      <button class="btn btn-primary" @click="validateAccounts">✓ 批量校验全部授权</button>
      <select v-model="statusFilter" class="input" style="width: 160px" @change="page = 1; load()">
        <option value="">全部状态</option>
        <option value="pending">等待中</option>
        <option value="running">执行中</option>
        <option value="succeeded">已完成</option>
        <option value="failed">失败</option>
        <option value="cancelled">已取消</option>
      </select>
      <button class="btn" @click="load">⟳ 刷新列表</button>
      <span class="muted">共 {{ total }} 条</span>
    </div>
  </div>

  <div v-if="loading" class="muted">加载中…</div>
  <div v-else-if="tasks.length === 0" class="empty">
    <div class="empty-icon">◷</div>
    暂无任务记录
  </div>
  <div v-else class="panel" style="padding: 6px">
    <table class="table">
      <thead>
        <tr>
          <th>类型</th>
          <th>账号</th>
          <th>状态</th>
          <th>进度</th>
          <th>创建时间</th>
          <th>结束时间</th>
          <th style="width: 220px">操作</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="t in tasks" :key="t.id">
          <td>{{ taskTypeName(t.task_type) }}</td>
          <td class="mono">{{ t.account_id?.slice(0, 8) ?? "-" }}</td>
          <td>
            <span :class="'badge ' + taskStatusMeta(t.status).cls">
              {{ taskStatusMeta(t.status).text }}
            </span>
            <div v-if="t.error_code" class="mono muted" style="margin-top: 4px">
              {{ t.error_code }}
            </div>
          </td>
          <td class="mono">
            {{ t.progress_done }}/{{ t.progress_total }}
          </td>
          <td class="muted">{{ fmtTime(t.created_at) }}</td>
          <td class="muted">{{ fmtTime(t.finished_at) }}</td>
          <td>
            <div class="actions-row">
              <button class="btn btn-sm" @click="showLogs(t)">日志</button>
              <button
                v-if="t.status === 'pending' || t.status === 'running'"
                class="btn btn-sm btn-danger"
                @click="doCancel(t)"
              >
                取消
              </button>
              <button
                v-if="t.status === 'failed' || t.status === 'cancelled'"
                class="btn btn-sm"
                @click="doRetry(t)"
              >
                重试
              </button>
            </div>
          </td>
        </tr>
      </tbody>
    </table>
    <div style="display: flex; justify-content: center; gap: 12px; padding: 12px">
      <button class="btn btn-sm" :disabled="page <= 1" @click="page--; load()">上一页</button>
      <span class="muted">第 {{ page }} 页</span>
      <button
        class="btn btn-sm"
        :disabled="page * pageSize >= total"
        @click="page++; load()"
      >
        下一页
      </button>
    </div>
  </div>

  <!-- 任务日志 -->
  <div v-if="logsFor" class="modal-mask" @click.self="logsFor = null">
    <div class="modal" style="width: min(640px, 92vw)">
      <div class="modal-title">任务日志：{{ taskTypeName(logsFor.task_type) }}</div>
      <div v-if="logsLoading" class="empty" style="padding: 20px 0">加载中…</div>
      <div v-else-if="logs.length === 0" class="empty" style="padding: 20px 0">暂无日志</div>
      <div
        v-else
        class="mono"
        style="
          max-height: 320px;
          overflow-y: auto;
          background: rgba(7, 11, 33, 0.7);
          padding: 12px;
          border-radius: 8px;
        "
      >
        <div v-for="l in logs" :key="l.id" :style="{ color: l.level === 'error' ? 'var(--danger)' : l.level === 'warn' ? 'var(--warning)' : 'var(--text-1)' }">
          [{{ fmtTime(l.created_at) }}] [{{ l.level }}] {{ l.message }}
        </div>
      </div>
      <div class="modal-actions">
        <button class="btn" @click="logsFor = null">关闭</button>
      </div>
    </div>
  </div>
</template>
