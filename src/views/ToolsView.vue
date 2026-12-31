<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import {
  apiServerSetPort,
  apiServerStart,
  apiServerStatus,
  apiServerStop,
  externalEntryAdd,
  externalEntryDelete,
  externalEntryList,
  externalEntryUpdate,
  externalKeySet,
  externalManualSet,
  externalPlatformBalances,
  externalProviders,
  externalQuery,
  externalQueryAll,
  externalRecordList,
  externalTransactionAdd,
  externalTransactionList,
} from "../api";
import type {
  ApiServerStatus,
  ExternalBalanceRecord,
  ExternalEntryView,
  ExternalProvider,
  ExternalTransaction,
} from "../api/types";
import { fmtNum, fmtTime } from "../utils/status";
import { appConfirm, pushToast, showError } from "../stores/ui";
import Modal from "../components/Modal.vue";
import EmptyState from "../components/EmptyState.vue";
import iconDeepseek from "../assets/providers/deepseek.png";
import iconMoonshot from "../assets/providers/moonshot.png";
import iconSiliconflow from "../assets/providers/siliconflow.png";
import iconZhipu from "../assets/providers/zhipu.png";
import iconDoubao from "../assets/providers/doubao.png";
import iconOpenai from "../assets/providers/openai.png";
import iconMimo from "../assets/providers/mimo.png";

// 内置官方图标的 provider；手动「其他」条目回退首字母色块
const providerIcons: Record<string, string> = {
  deepseek: iconDeepseek,
  moonshot: iconMoonshot,
  siliconflow: iconSiliconflow,
  zhipu: iconZhipu,
  doubao: iconDoubao,
  openai: iconOpenai,
  mimo: iconMimo,
};

const entries = ref<ExternalEntryView[]>([]);
const providers = ref<ExternalProvider[]>([]);
const platformBalances = ref<
  { account_id: string; account_name: string; platform_id: string; available_credits: number | null; unit: string; updated_at: string | null }[]
>([]);
const loading = ref(true);
const queryingAll = ref(false);

// 添加条目
const showAdd = ref(false);
const addKind = ref<"api" | "manual">("api");
/** 本地 HTTP API 弹窗 */
const showApiModal = ref(false);
const addForm = ref({
  name: "",
  provider_id: "",
  api_key: "",
  base_url: "",
  currency: "CNY",
  note: "",
});
const adding = ref(false);

/** 当前选中的内置平台（null = 无） */
const selectedProvider = computed(() =>
  providers.value.find((p) => p.id === addForm.value.provider_id) ?? null,
);

// 记账
const txEntry = ref<ExternalEntryView | null>(null);
const txForm = ref({ tx_type: "recharge", amount: "", remark: "" });

// 历史
const historyEntry = ref<ExternalEntryView | null>(null);
const historyTab = ref<"records" | "transactions">("records");
const records = ref<ExternalBalanceRecord[]>([]);
const transactions = ref<ExternalTransaction[]>([]);

// 编辑 / 密钥
const editing = ref<ExternalEntryView | null>(null);
const keyEntry = ref<ExternalEntryView | null>(null);
const keyValue = ref("");
const manualEntry = ref<ExternalEntryView | null>(null);
const manualBalance = ref("");

// HTTP API
const server = ref<ApiServerStatus | null>(null);
const serverPort = ref("17888");

const summary = computed(() => {
  const byCurrency = new Map<string, number>();
  for (const e of entries.value) {
    if (e.balance != null) {
      byCurrency.set(e.currency, (byCurrency.get(e.currency) ?? 0) + e.balance);
    }
  }
  return [...byCurrency.entries()];
});

function providerName(id: string | null): string {
  if (!id) return "手动条目";
  return providers.value.find((p) => p.id === id)?.name ?? id;
}

async function load() {
  loading.value = true;
  try {
    const [e, p, s, pb] = await Promise.all([
      externalEntryList(),
      externalProviders(),
      apiServerStatus(),
      externalPlatformBalances(),
    ]);
    entries.value = e;
    providers.value = p;
    server.value = s;
    serverPort.value = String(s.port ?? 17888);
    platformBalances.value = pb;
  } catch (err) {
    showError(err, "加载失败");
  } finally {
    loading.value = false;
  }
}

async function refreshAll() {
  queryingAll.value = true;
  try {
    const results = await externalQueryAll();
    const ok = results.filter((r) => r.data_status === "ok").length;
    pushToast(ok ? "success" : "error", `查询完成：成功 ${ok} / ${results.length}`);
    await load();
  } catch (err) {
    showError(err, "批量查询失败");
  } finally {
    queryingAll.value = false;
  }
}

async function queryOne(e: ExternalEntryView) {
  try {
    const r = await externalQuery(e.id ?? e.id);
    if (r.data_status === "ok") {
      pushToast("success", `${r.name}：${r.balance} ${r.currency}`);
    } else {
      pushToast("error", `${r.name}：查询失败`);
    }
    await load();
  } catch (err) {
    showError(err, "查询失败");
  }
}

function providerCurrency(id: string): string {
  return providers.value.find((p) => p.id === id)?.currency ?? "CNY";
}

async function submitAdd() {
  adding.value = true;
  try {
    if (addKind.value === "api") {
      const manualLike = selectedProvider.value && !selectedProvider.value.api_query;
      await externalEntryAdd({
        name: addForm.value.name,
        provider_id: addForm.value.provider_id,
        api_key: addForm.value.api_key,
        base_url: addForm.value.base_url || null,
        currency: providerCurrency(addForm.value.provider_id),
        note: addForm.value.note || null,
      });
      pushToast(
        "success",
        manualLike ? "条目已添加（该平台暂无公开余额接口，创建为手动记账）" : "条目已添加，API Key 校验通过",
      );
    } else {
      const view = await externalEntryAdd({
        name: addForm.value.name,
        provider_id: null,
        currency: addForm.value.currency,
        note: addForm.value.note || null,
      });
      const b = Number(addForm.value.api_key); // 复用字段：手动条目时填初始余额
      if (addForm.value.api_key && Number.isFinite(b)) {
        await externalManualSet(view.id, b, "初始余额");
      }
      pushToast("success", "手动条目已添加");
    }
    showAdd.value = false;
    await load();
  } catch (err) {
    showError(err, "添加失败");
  } finally {
    adding.value = false;
  }
}

async function submitTx() {
  if (!txEntry.value) return;
  const amount = Number(txForm.value.amount);
  if (!Number.isFinite(amount) || amount === 0) {
    pushToast("info", "请输入有效金额");
    return;
  }
  try {
    await externalTransactionAdd({
      entry_id: txEntry.value.id,
      tx_type: txForm.value.tx_type as "recharge" | "consume" | "adjust",
      amount,
      remark: txForm.value.remark || null,
    });
    pushToast("success", "已记账");
    txEntry.value = null;
    await load();
  } catch (err) {
    showError(err, "记账失败");
  }
}

async function openHistory(e: ExternalEntryView) {
  historyEntry.value = e;
  historyTab.value = "records";
  try {
    const [r, t] = await Promise.all([
      externalRecordList(e.id, 1, 100),
      externalTransactionList(e.id, 1, 100),
    ]);
    records.value = r.items;
    transactions.value = t.items;
  } catch (err) {
    showError(err, "加载历史失败");
  }
}

async function saveEdit() {
  if (!editing.value) return;
  try {
    await externalEntryUpdate({
      entry_id: editing.value.id,
      name: editing.value.name,
      note: editing.value.note ?? "",
      enabled: editing.value.enabled,
      currency: editing.value.currency,
      avatar: avatarDraft.value,
    });
    pushToast("success", "已保存");
    editing.value = null;
    await load();
  } catch (err) {
    showError(err, "保存失败");
  }
}

// —— 头像（编辑弹窗内上传，前端压缩到 128px 圆形展示，原图 base64 存 DB） ——
const avatarDraft = ref("");
const avatarFileInput = ref<HTMLInputElement | null>(null);

function openEdit(e: ExternalEntryView) {
  editing.value = e;
  avatarDraft.value = e.avatar ?? "";
}

async function onAvatarFile(ev: Event) {
  const inp = ev.target as HTMLInputElement;
  const f = inp.files?.[0];
  inp.value = "";
  if (!f) return;
  try {
    avatarDraft.value = await readImageAsAvatar(f);
  } catch (err) {
    showError(err, "头像处理失败");
  }
}

/** 图片压缩到 128px 内切边（cover 居中），PNG data URL */
function readImageAsAvatar(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(file);
    const img = new Image();
    img.onload = () => {
      URL.revokeObjectURL(url);
      const size = 128;
      const canvas = document.createElement("canvas");
      canvas.width = size;
      canvas.height = size;
      const ctx = canvas.getContext("2d");
      if (!ctx) {
        reject(new Error("Canvas 不可用"));
        return;
      }
      // cover 居中裁方
      const s = Math.max(size / img.width, size / img.height);
      const dw = img.width * s;
      const dh = img.height * s;
      ctx.drawImage(img, (size - dw) / 2, (size - dh) / 2, dw, dh);
      resolve(canvas.toDataURL("image/png"));
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error("图片读取失败"));
    };
    img.src = url;
  });
}

async function saveKey() {
  if (!keyEntry.value) return;
  try {
    await externalKeySet(keyEntry.value.id, keyValue.value);
    pushToast("success", "API Key 已保存，可点击「查询」验证");
    keyEntry.value = null;
    keyValue.value = "";
  } catch (err) {
    showError(err, "保存失败");
  }
}

async function saveManualBalance() {
  if (!manualEntry.value) return;
  const b = Number(manualBalance.value);
  if (!Number.isFinite(b)) {
    pushToast("info", "请输入有效数字");
    return;
  }
  try {
    await externalManualSet(manualEntry.value.id, b, "手动设置余额");
    pushToast("success", "余额已更新");
    manualEntry.value = null;
    await load();
  } catch (err) {
    showError(err, "更新失败");
  }
}

async function doDelete(e: ExternalEntryView) {
  if (
    !(await appConfirm({
      title: "删除条目",
      message: `确认删除条目「${e.name}」？其历史记录将一并删除。`,
      danger: true,
      confirmText: "删除",
    }))
  )
    return;
  try {
    await externalEntryDelete(e.id);
    pushToast("success", "已删除");
    await load();
  } catch (err) {
    showError(err, "删除失败");
  }
}

async function startServer() {
  try {
    server.value = await apiServerStart();
    pushToast("success", `HTTP API 已启动：${server.value.base_url}`);
  } catch (err) {
    showError(err, "启动失败");
  }
}

async function stopServer() {
  try {
    await apiServerStop();
    await load();
    pushToast("info", "HTTP API 已停止");
  } catch (err) {
    showError(err, "停止失败");
  }
}

async function savePort() {
  const p = Number(serverPort.value);
  if (!Number.isInteger(p) || p < 1024 || p > 65535) {
    pushToast("info", "端口范围 1024-65535");
    return;
  }
  try {
    await apiServerSetPort(p);
    pushToast("success", "端口已保存");
  } catch (err) {
    showError(err, "保存失败");
  }
}

function txLabel(t: string): string {
  return t === "recharge" ? "充值" : t === "consume" ? "消耗" : "调整";
}

function sourceLabel(s: string): string {
  return s === "api_query" ? "API 查询" : s === "manual_edit" ? "手动设置" : "记账";
}

async function copyToken() {
  try {
    await navigator.clipboard.writeText(server.value?.token ?? "");
    pushToast("success", "已复制");
  } catch {
    pushToast("info", "复制失败，请手动选择文本复制");
  }
}

onMounted(load);
</script>

<template>
  <!-- 汇总卡片 -->
  <div class="panel" style="margin-bottom: 16px">
    <div class="panel-title">余额汇总</div>
    <div class="actions-row" style="align-items: center; flex-wrap: wrap">
      <template v-if="summary.length">
        <div v-for="[cur, total] in summary" :key="cur" style="margin-right: 24px">
          <div style="font-size: 22px; font-weight: 600">{{ total.toFixed(2) }}</div>
          <div class="muted">{{ cur }}（AI 工具）</div>
        </div>
      </template>
      <span v-else class="muted">暂无数据，添加条目后自动汇总</span>
      <div style="flex: 1" />
      <button class="btn btn-primary" :disabled="queryingAll" @click="refreshAll">
        {{ queryingAll ? "查询中…" : "刷新全部 API 条目" }}
      </button>
      <button
        class="btn"
        @click="
          addForm = { name: '', provider_id: providers[0]?.id ?? '', api_key: '', base_url: '', currency: 'CNY', note: '' };
          addKind = 'api';
          showAdd = true;
        "
      >
        ＋ 添加条目
      </button>
      <button class="btn" @click="showApiModal = true">本地 API</button>
    </div>
    <div v-if="platformBalances.length" style="margin-top: 12px">
      <div class="muted" style="margin-bottom: 6px">平台账号积分（来自账号管理）：</div>
      <div class="actions-row" style="flex-wrap: wrap">
        <span v-for="p in platformBalances" :key="p.account_id" class="badge badge-muted" style="margin-right: 8px">
          {{ p.account_name }}：{{ fmtNum(p.available_credits) }} {{ p.unit }}
        </span>
      </div>
    </div>
  </div>

  <!-- 条目列表 -->
  <div v-if="loading" class="muted">加载中…</div>
  <EmptyState
    v-else-if="entries.length === 0"
    title="暂无 AI 工具条目"
    desc="添加内置平台（DeepSeek / Moonshot / 硅基流动 / OpenAI）自动查询余额，或创建手动记账条目跟踪任意 AI 工具的花费"
  >
    <button class="btn btn-primary" @click="showAdd = true">＋ 添加条目</button>
    <button class="btn" @click="refreshAll">刷新全部</button>
  </EmptyState>
  <div v-else class="panel" style="padding: 6px">
    <table class="table">
      <thead>
        <tr>
          <th>名称</th>
          <th>类型</th>
          <th>余额</th>
          <th>数据来源</th>
          <th>更新时间</th>
          <th style="width: 320px">操作</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="e in entries" :key="e.id">
          <td>
            <div class="entry-name-cell">
              <img v-if="e.avatar" :src="e.avatar" class="entry-avatar" draggable="false" alt="" />
              <img v-else-if="providerIcons[e.provider_id ?? '']" :src="providerIcons[e.provider_id ?? '']" class="entry-avatar" draggable="false" alt="" />
              <span v-else class="entry-avatar entry-avatar-fallback">{{ e.name.charAt(0) }}</span>
              <div>
                <div>{{ e.name }}</div>
                <div class="muted">{{ e.note ?? "" }}</div>
              </div>
            </div>
          </td>
          <td>
            <span :class="'badge ' + (e.kind === 'api' ? 'badge-ok' : 'badge-muted')">
              {{ providerName(e.provider_id) }}
            </span>
            <span v-if="!e.enabled" class="badge badge-warn">已停用</span>
          </td>
          <td style="font-size: 16px; font-weight: 600">
            {{ fmtNum(e.balance) }}
            <span class="muted" style="font-size: 12px">{{ e.currency }}</span>
          </td>
          <td class="muted">{{ e.balance_source ? sourceLabel(e.balance_source) : "-" }}</td>
          <td class="muted">{{ fmtTime(e.updated_at) }}</td>
          <td>
            <div class="actions-row">
              <button v-if="e.kind === 'api'" class="btn btn-sm" @click="queryOne(e)">查询</button>
              <button v-if="e.kind === 'manual'" class="btn btn-sm" @click="manualEntry = e; manualBalance = String(e.balance ?? '')">
                设余额
              </button>
              <button class="btn btn-sm" @click="txEntry = e; txForm = { tx_type: 'recharge', amount: '', remark: '' }">
                记账
              </button>
              <button class="btn btn-sm" @click="openHistory(e)">历史</button>
              <button v-if="e.kind === 'api'" class="btn btn-sm" @click="keyEntry = e; keyValue = ''">
                密钥
              </button>
              <button class="btn btn-sm" @click="openEdit(e)">编辑</button>
              <button class="btn btn-sm btn-danger" @click="doDelete(e)">删除</button>
            </div>
          </td>
        </tr>
      </tbody>
    </table>
  </div>

  <!-- 本地 HTTP API（弹窗） -->
  <Modal v-if="showApiModal" title="本地 HTTP API" width="640px" @close="showApiModal = false">
    <div class="actions-row" style="align-items: center">
      <span :class="'badge ' + (server?.running ? 'badge-ok' : 'badge-muted')">
        {{ server?.running ? "运行中" : "未启动" }}
      </span>
      <span v-if="server?.running" class="mono">{{ server.base_url }}</span>
      <input v-model="serverPort" class="input mono" style="width: 110px" placeholder="端口" />
      <button class="btn btn-sm" @click="savePort">保存端口</button>
      <button v-if="server?.running" class="btn btn-sm btn-danger" @click="stopServer">停止</button>
      <button v-else class="btn btn-sm btn-primary" @click="startServer">启动</button>
    </div>
    <div v-if="server?.token" style="margin-top: 10px">
      <div class="muted" style="margin-bottom: 4px">访问令牌（请求头 Authorization: Bearer {{ server.token.slice(0, 6) }}…，点击下方复制完整令牌）：</div>
      <div class="actions-row">
        <code class="mono" style="user-select: all">{{ server.token }}</code>
        <button class="btn btn-sm" @click="copyToken">
          复制
        </button>
      </div>
      <div class="muted" style="margin-top: 10px; line-height: 1.7">
        接口示例：<br />
        <code class="mono">GET {base_url}/balances</code> —— 全部余额（平台账号 + AI 工具条目）<br />
        <code class="mono">POST {base_url}/entries</code> —— 新建手动条目 {"{"}name, currency, initial_balance{"}"}<br />
        <code class="mono">POST {base_url}/entries/{"{id}"}/transactions</code> —— 记录流水 {"{"}tx_type, amount, remark{"}"}<br />
        <code class="mono">GET {base_url}/entries/{"{id}"}/records</code> —— 余额历史
      </div>
    </div>
    <div class="muted" style="margin-top: 10px">供其他 AI 工具 / 脚本查询余额、推送流水，仅绑定 127.0.0.1。</div>
  </Modal>

  <!-- 添加条目 -->
  <Modal v-if="showAdd" title="添加 AI 工具条目" @close="showAdd = false">
    <div class="field">
      <label>条目类型</label>
      <div class="actions-row">
        <button class="btn btn-sm" :class="addKind === 'api' ? 'btn-primary' : ''" @click="addKind = 'api'">
          内置平台（API Key 自动查询）
        </button>
        <button class="btn btn-sm" :class="addKind === 'manual' ? 'btn-primary' : ''" @click="addKind = 'manual'">
          手动记账
        </button>
      </div>
    </div>
    <template v-if="addKind === 'api'">
      <div class="field">
        <label>平台</label>
        <select v-model="addForm.provider_id" class="input">
          <option v-for="p in providers" :key="p.id" :value="p.id">{{ p.name }}</option>
        </select>
      </div>
      <div v-if="selectedProvider?.id === 'custom'" class="field">
        <label>兼容接口地址 *</label>
        <input v-model="addForm.base_url" class="input mono" placeholder="例如 https://api.example.com" />
        <div class="muted" style="margin-top: 4px">将请求 {地址}/user/balance 查询余额（DeepSeek 兼容格式，常见中转站均支持）。</div>
      </div>
      <div v-if="selectedProvider && selectedProvider.api_query" class="field">
        <label>API Key *</label>
        <input v-model="addForm.api_key" class="input mono" type="password" :placeholder="selectedProvider.key_hint" />
        <div class="muted" style="margin-top: 4px">保存后立即校验；Key 仅存于系统凭证库。仅做余额只读查询。</div>
      </div>
      <div v-else-if="selectedProvider" class="field">
        <div class="muted" style="padding: 6px 0">
          {{ selectedProvider.name }} 暂无公开的余额查询接口，将创建为手动记账条目（可记账跟踪花费）。
        </div>
      </div>
    </template>
    <template v-else>
      <div class="field">
        <label>币种</label>
        <select v-model="addForm.currency" class="input">
          <option value="CNY">CNY</option>
          <option value="USD">USD</option>
          <option value="credits">credits</option>
        </select>
      </div>
      <div class="field">
        <label>初始余额（选填）</label>
        <input v-model="addForm.api_key" class="input mono" placeholder="例如 100.00" />
      </div>
    </template>
    <div class="field">
      <label>名称 *</label>
      <input v-model="addForm.name" class="input" placeholder="例如：DeepSeek 主力号 / ChatGPT Plus" />
    </div>
    <div class="field">
      <label>备注</label>
      <input v-model="addForm.note" class="input" placeholder="选填" />
    </div>
    <div class="modal-actions">
      <button class="btn" @click="showAdd = false">取消</button>
      <button class="btn btn-primary" :disabled="adding || !addForm.name" @click="submitAdd">
        {{ adding ? "校验中…" : "添加" }}
      </button>
    </div>
  </Modal>

  <!-- 记账 -->
  <Modal v-if="txEntry" :title="`记账：${txEntry.name}`" @close="txEntry = null">
    <div class="field">
      <label>类型</label>
      <select v-model="txForm.tx_type" class="input">
        <option value="recharge">充值（+）</option>
        <option value="consume">消耗（−）</option>
        <option value="adjust">调整（直接加减）</option>
      </select>
    </div>
    <div class="field">
      <label>金额 *</label>
      <input v-model="txForm.amount" class="input mono" :placeholder="`单位：${txEntry.currency}`" />
    </div>
    <div class="field">
      <label>备注</label>
      <input v-model="txForm.remark" class="input" placeholder="选填" />
    </div>
    <div class="modal-actions">
      <button class="btn" @click="txEntry = null">取消</button>
      <button class="btn btn-primary" @click="submitTx">记录</button>
    </div>
  </Modal>

  <!-- 历史 -->
  <Modal v-if="historyEntry" :title="`历史：${historyEntry.name}`" @close="historyEntry = null">
    <div class="actions-row" style="margin-bottom: 10px">
      <button class="btn btn-sm" :class="historyTab === 'records' ? 'btn-primary' : ''" @click="historyTab = 'records'">
        余额记录
      </button>
      <button class="btn btn-sm" :class="historyTab === 'transactions' ? 'btn-primary' : ''" @click="historyTab = 'transactions'">
        记账流水
      </button>
    </div>
    <table v-if="historyTab === 'records'" class="table">
      <thead>
        <tr><th>余额</th><th>来源</th><th>备注</th><th>时间</th></tr>
      </thead>
      <tbody>
        <tr v-for="r in records" :key="r.id">
          <td>{{ fmtNum(r.balance) }} {{ r.currency }}</td>
          <td class="muted">{{ sourceLabel(r.source) }}</td>
          <td class="muted">{{ r.remark ?? "-" }}</td>
          <td class="muted">{{ fmtTime(r.recorded_at) }}</td>
        </tr>
        <tr v-if="records.length === 0"><td colspan="4" class="muted">暂无记录</td></tr>
      </tbody>
    </table>
    <table v-else class="table">
      <thead>
        <tr><th>类型</th><th>金额</th><th>变动后</th><th>备注</th><th>时间</th></tr>
      </thead>
      <tbody>
        <tr v-for="t in transactions" :key="t.id">
          <td>{{ txLabel(t.tx_type) }}</td>
          <td :style="t.amount < 0 ? 'color:#e5484d' : 'color:#2e7d32'">{{ fmtNum(t.amount) }} {{ t.currency }}</td>
          <td>{{ fmtNum(t.balance_after) }}</td>
          <td class="muted">{{ t.remark ?? "-" }}</td>
          <td class="muted">{{ fmtTime(t.created_at) }}</td>
        </tr>
        <tr v-if="transactions.length === 0"><td colspan="5" class="muted">暂无流水</td></tr>
      </tbody>
    </table>
  </Modal>

  <!-- 编辑 -->
  <Modal v-if="editing" title="编辑条目" @close="editing = null">
    <div class="field">
      <label>头像（列表与悬浮组件展示）</label>
      <div class="actions-row" style="align-items: center">
        <img v-if="avatarDraft" :src="avatarDraft" class="entry-avatar" style="width: 48px; height: 48px" draggable="false" alt="" />
        <span v-else class="entry-avatar entry-avatar-fallback" style="width: 48px; height: 48px">{{ editing.name.charAt(0) }}</span>
        <button class="btn btn-sm" @click="avatarFileInput?.click()">选择图片…</button>
        <button v-if="avatarDraft" class="btn btn-sm" @click="avatarDraft = ''">移除</button>
        <input ref="avatarFileInput" type="file" accept="image/*" style="display: none" @change="onAvatarFile" />
      </div>
    </div>
    <div class="field">
      <label>名称</label>
      <input v-model="editing.name" class="input" />
    </div>
    <div class="field">
      <label>备注</label>
      <input v-model="editing.note" class="input" />
    </div>
    <div class="field">
      <label>启用</label>
      <select v-model="editing.enabled" class="input">
        <option :value="true">启用</option>
        <option :value="false">停用</option>
      </select>
    </div>
    <div class="modal-actions">
      <button class="btn" @click="editing = null">取消</button>
      <button class="btn btn-primary" @click="saveEdit">保存</button>
    </div>
  </Modal>

  <!-- 密钥 -->
  <Modal v-if="keyEntry" :title="`API Key：${keyEntry.name}`" @close="keyEntry = null">
    <div class="field">
      <label>新 API Key</label>
      <input v-model="keyValue" class="input mono" type="password" :placeholder="providers.find((p) => p.id === keyEntry?.provider_id)?.key_hint" />
    </div>
    <div class="modal-actions">
      <button class="btn" @click="keyEntry = null">取消</button>
      <button class="btn btn-primary" :disabled="!keyValue.trim()" @click="saveKey">保存</button>
    </div>
  </Modal>

  <!-- 手动余额 -->
  <Modal v-if="manualEntry" :title="`设置余额：${manualEntry.name}`" @close="manualEntry = null">
    <div class="field">
      <label>当前余额（{{ manualEntry.currency }}）</label>
      <input v-model="manualBalance" class="input mono" />
    </div>
    <div class="modal-actions">
      <button class="btn" @click="manualEntry = null">取消</button>
      <button class="btn btn-primary" @click="saveManualBalance">保存</button>
    </div>
  </Modal>
</template>
