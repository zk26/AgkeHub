<script setup lang="ts">
import { onMounted, ref } from "vue";
import { save } from "@tauri-apps/plugin-dialog";
import { logClear, logExport, logList } from "../api";
import type { LogEntry } from "../api/types";
import { fmtTime } from "../utils/status";
import { appConfirm, pushToast, showError } from "../stores/ui";

const items = ref<LogEntry[]>([]);
const total = ref(0);
const page = ref(1);
const pageSize = 50;
const levelFilter = ref("");
const keyword = ref("");
const loading = ref(true);
let listRequest = 0;

async function load() {
  const request = ++listRequest;
  loading.value = true;
  try {
    const res = await logList({
      level: levelFilter.value || null,
      keyword: keyword.value || null,
      page: page.value,
      page_size: pageSize,
    });
    if (request !== listRequest) return;
    items.value = res.items;
    total.value = res.total;
  } catch (err) {
    if (request === listRequest) showError(err, "加载日志失败");
  } finally {
    if (request === listRequest) loading.value = false;
  }
}

onMounted(load);

function levelMeta(level: string) {
  if (level === "error") return "badge-err";
  if (level === "warn") return "badge-warn";
  if (level === "info") return "badge-info";
  return "badge-muted";
}

async function doClear() {
  if (
    !(await appConfirm({
      title: "清空日志",
      message: "确认清空全部运行日志？此操作不可恢复。",
      danger: true,
      confirmText: "清空",
    }))
  )
    return;
  try {
    const n = await logClear();
    pushToast("success", `已清除 ${n} 条日志`);
    await load();
  } catch (err) {
    showError(err, "清除日志失败");
  }
}

async function doExport() {
  try {
    const path = await save({
      title: "导出运行日志",
      defaultPath: `agkehub-logs-${new Date().toISOString().slice(0, 10)}.json`,
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (!path) return;
    const n = await logExport(path);
    pushToast("success", `已导出 ${n} 条日志`);
  } catch (err) {
    showError(err, "导出日志失败");
  }
}
</script>

<template>
  <div class="panel" style="margin-bottom: 16px">
    <div class="actions-row" style="align-items: center">
      <select v-model="levelFilter" class="input" style="width: 140px" @change="page = 1; load()">
        <option value="">全部级别</option>
        <option value="info">info</option>
        <option value="warn">warn</option>
        <option value="error">error</option>
      </select>
      <input
        v-model="keyword"
        class="input"
        placeholder="搜索日志内容"
        style="width: 260px"
        @keyup.enter="page = 1; load()"
      />
      <button class="btn" @click="page = 1; load()">搜索</button>
      <div style="flex: 1" />
      <button class="btn" @click="doExport">导出</button>
      <button class="btn btn-danger" @click="doClear">清空</button>
    </div>
  </div>

  <div v-if="loading" class="muted">加载中…</div>
  <div v-else-if="items.length === 0" class="empty">
    <div class="empty-icon">☰</div>
    {{ levelFilter || keyword ? "没有符合条件的日志" : "暂无日志" }}
  </div>
  <div v-else class="panel" style="padding: 6px">
    <table class="table">
      <thead>
        <tr>
          <th>时间</th>
          <th>级别</th>
          <th>分类</th>
          <th>平台</th>
          <th>内容</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="l in items" :key="l.id">
          <td class="muted mono" style="white-space: nowrap">{{ fmtTime(l.created_at) }}</td>
          <td>
            <span :class="'badge ' + levelMeta(l.level)">{{ l.level }}</span>
          </td>
          <td>{{ l.category }}</td>
          <td class="muted">{{ l.platform_id ?? "-" }}</td>
          <td>{{ l.message }}</td>
        </tr>
      </tbody>
    </table>
  </div>
    <div v-if="!loading && (total > pageSize || page > 1)" style="display: flex; justify-content: center; gap: 12px; padding: 12px">
      <button class="btn btn-sm" :disabled="page <= 1" @click="page--; load()">上一页</button>
      <span class="muted">第 {{ page }} 页 / 共 {{ total }} 条</span>
      <button class="btn btn-sm" :disabled="page * pageSize >= total" @click="page++; load()">
        下一页
      </button>
    </div>
</template>
