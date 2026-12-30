<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  accountAdd,
  accountApplyToken,
  accountAuthorize,
  accountDelete,
  accountDisconnect,
  accountImportDesktop,
  accountList,
  accountRefreshToken,
  accountReorder,
  accountRevokeToken,
  accountSetWidgetVisible,
  accountUpdate,
  accountValidate,
  checkinExecute,
  creditQueryConfigGet,
  creditQueryConfigSet,
  groupCreate,
  groupList,
  onAuthCompleted,
  platformAdapterAction,
  platformList,
} from "../api";
import type {
  Account,
  AuthOutcome,
  DesktopImportResult,
  PlatformSummary,
} from "../api/types";
import { authStatusMeta, fmtTime } from "../utils/status";
import { appConfirm, appInfo, pushToast, showError } from "../stores/ui";
import Modal from "../components/Modal.vue";
import PlatformLogo from "../components/PlatformLogo.vue";

const platforms = ref<PlatformSummary[]>([]);
const accounts = ref<Account[]>([]);
const groups = ref<[string, string][]>([]);
const keyword = ref("");
const platformFilter = ref("");
const groupFilter = ref("");
const loading = ref(true);

// 弹窗状态
const showAdd = ref(false);
const editing = ref<Account | null>(null);
const authorizing = ref<Account | null>(null);
const authStart = ref<{ auth_url: string; redirect_uri: string; state: string } | null>(null);
const authOutcome = ref<AuthOutcome | null>(null);
let unlistenAuth: (() => void) | null = null;

// 添加账号（登录方式）
const method = ref<"desktop_import" | "token_paste" | "qr" | "plain">("plain");
const importing = ref(false);
const importResult = ref<DesktopImportResult | null>(null);
const applying = ref(false);
const qrWaiting = ref(false);
const importError = ref<string | null>(null);
const scanError = ref<string | null>(null);
const showGroupModal = ref(false);
const groupName = ref("");
const deleteTarget = ref<Account | null>(null);
const deleteKeepHistory = ref(true);
const groupNameInput = ref<HTMLInputElement | null>(null);
watch(showGroupModal, (v) => {
  if (v) nextTick(() => groupNameInput.value?.focus());
});

// ============ 行内操作「⋯」溢出菜单 ============
const moreId = ref<string | null>(null);
function toggleMore(id: string) {
  moreId.value = moreId.value === id ? null : id;
}
function closeMore() {
  moreId.value = null;
}
onMounted(() => document.addEventListener("click", closeMore));
onUnmounted(() => document.removeEventListener("click", closeMore));

// ============ 指针拖拽排序 ============
// HTML5 DnD 在 WebView2 里 dragover 重排会销毁拖拽元素导致拖拽中断，
// 因此改用 pointerdown/pointermove/pointerup 自实现：重排只改数据，不依赖拖拽会话。
const dragFromId = ref<string | null>(null);
const dragOverId = ref<string | null>(null);
let dragStartOrder: string[] = [];

/** 有筛选条件时不允许拖拽（顺序持久化基于全列表） */
function canDrag(): boolean {
  return filtered.value.length === accounts.value.length && accounts.value.length > 1;
}

function rowIdAt(x: number, y: number): string | null {
  const el = document.elementFromPoint(x, y) as HTMLElement | null;
  return el?.closest("tr[data-acc-id]")?.getAttribute("data-acc-id") ?? null;
}

function onHandlePointerDown(e: PointerEvent, id: string) {
  if (!canDrag() || e.button !== 0) return;
  e.preventDefault();
  dragFromId.value = id;
  dragOverId.value = id;
  dragStartOrder = accounts.value.map((a) => a.id);
  window.addEventListener("pointermove", onHandlePointerMove);
  window.addEventListener("pointerup", onHandlePointerUp);
  window.addEventListener("pointercancel", onHandlePointerUp);
}

function onHandlePointerMove(e: PointerEvent) {
  if (!dragFromId.value) return;
  const overId = rowIdAt(e.clientX, e.clientY);
  if (!overId || overId === dragFromId.value) return;
  const ids = accounts.value.map((a) => a.id);
  const from = ids.indexOf(dragFromId.value);
  const to = ids.indexOf(overId);
  if (from >= 0 && to >= 0 && from !== to) {
    const [moved] = accounts.value.splice(from, 1);
    accounts.value.splice(to, 0, moved);
    dragOverId.value = overId;
  }
}

async function onHandlePointerUp() {
  window.removeEventListener("pointermove", onHandlePointerMove);
  window.removeEventListener("pointerup", onHandlePointerUp);
  window.removeEventListener("pointercancel", onHandlePointerUp);
  const fromId = dragFromId.value;
  dragFromId.value = null;
  dragOverId.value = null;
  if (!fromId) return;
  // 点一下没拖动则不写库
  const now = accounts.value.map((a) => a.id);
  if (now.join("\n") === dragStartOrder.join("\n")) return;
  await saveOrder();
}

async function saveOrder() {
  try {
    await accountReorder(accounts.value.map((a) => a.id));
    pushToast("success", "账号顺序已保存");
  } catch (err) {
    showError(err, "保存排序失败");
  } finally {
    await load();
  }
}

// ============ 账号查询频率设置（优先级高于全局刷新） ============
const freqModal = ref(false);
const freqTarget = ref<Account | null>(null);
const freqForm = ref<{ mode: "global" | "never" | "monthly"; reset_day: number; force: boolean }>({
  mode: "global",
  reset_day: 1,
  force: false,
});

async function openFreq(a: Account) {
  freqTarget.value = a;
  try {
    const cfg = await creditQueryConfigGet(a.id);
    freqForm.value = {
      mode: (cfg.mode as "global" | "never" | "monthly") ?? "global",
      reset_day: cfg.reset_day ?? 1,
      force: !!cfg.force,
    };
  } catch {
    freqForm.value = { mode: "global", reset_day: 1, force: false };
  }
  freqModal.value = true;
}

async function submitFreq() {
  if (!freqTarget.value) return;
  try {
    await creditQueryConfigSet(freqTarget.value.id, {
      mode: freqForm.value.mode,
      reset_day: freqForm.value.reset_day,
      force: freqForm.value.force,
    });
    pushToast("success", `「${freqTarget.value.account_name}」查询频率已保存`);
    freqModal.value = false;
  } catch (err) {
    showError(err, "保存查询频率失败");
  }
}
// 粘贴凭据表单（按平台字段共用）
const tokenForm = ref({
  token: "",
  refresh_token: "",
  user_id: "",
  device_id: "",
  access_token: "",
  uid: "",
  enterprise_id: "",
  pat: "",
  region: "cn",
});

// 表单
const form = ref({
  platform_id: "",
  account_name: "",
  group_id: "",
  platform_account_id: "",
  account_type: "personal",
  note: "",
});

const filtered = computed(() =>
  accounts.value.filter(
    (a) =>
      (!platformFilter.value || a.platform_id === platformFilter.value) &&
      (!groupFilter.value || (a.group_id ?? "") === groupFilter.value) &&
      (!keyword.value ||
        (a.account_name + (a.nickname ?? "") + (a.platform_account_id ?? ""))
          .toLowerCase()
          .includes(keyword.value.toLowerCase())),
  ),
);

const selectedPlatform = computed(() =>
  platforms.value.find((p) => p.platform_id === form.value.platform_id),
);

function hasMethod(m: string): boolean {
  return selectedPlatform.value?.login_methods?.includes(m) ?? false;
}

// 登录方式按钮文案：TRAE 走官网网页授权（非扫码），WorkBuddy 是扫码
function qrMethodLabel(): string {
  return form.value.platform_id === "trae" ? "网页登录" : "扫码登录";
}

function platformName(id: string): string {
  return platforms.value.find((p) => p.platform_id === id)?.platform_name ?? id;
}

async function load() {
  loading.value = true;
  try {
    const [p, a, g] = await Promise.all([platformList(), accountList(), groupList()]);
    platforms.value = p;
    accounts.value = a;
    groups.value = g;
  } catch (err) {
    showError(err, "加载账号失败");
  } finally {
    loading.value = false;
  }
}

onMounted(async () => {
  await load();
  // 授权完成事件：无论从「添加向导」还是「列表授权按钮」发起，都要刷新并关窗
  unlistenAuth = await onAuthCompleted((payload) => {
    if (!payload.account_id) return;
    const name = payload.nickname ?? platformName(payload.platform_id);
    if (qrWaiting.value) {
      qrWaiting.value = false;
      showAdd.value = false;
    }
    if (authorizing.value?.id === payload.account_id) {
      authorizing.value = null;
    }
    if (payload.ok) {
      pushToast("success", `授权登录成功：${name}`);
    } else {
      pushToast("error", `授权失败：${name}`);
    }
    load();
  });
});
onUnmounted(() => unlistenAuth?.());

function resetForm() {
  form.value = {
    platform_id: platforms.value[0]?.platform_id ?? "",
    account_name: "",
    group_id: "",
    platform_account_id: "",
    account_type: "personal",
    note: "",
  };
  importResult.value = null;
  qrWaiting.value = false;
  tokenForm.value = {
    token: "",
    refresh_token: "",
    user_id: "",
    device_id: "",
    access_token: "",
    uid: "",
    enterprise_id: "",
    pat: "",
    region: "cn",
  };
  const methods = platforms.value.find(
    (p) => p.platform_id === form.value.platform_id,
  )?.login_methods;
  method.value = (methods?.[0] as typeof method.value) || "plain";
}

function onPlatformChange() {
  const methods = selectedPlatform.value?.login_methods ?? [];
  method.value = (methods[0] as typeof method.value) || "plain";
  importResult.value = null;
  qrWaiting.value = false;
}

async function closeAdd() {
  if (qrWaiting.value) {
    const ok = await appConfirm({
      title: "登录未完成",
      message: "网页授权尚未完成，确认关闭？关闭后请删除该账号再重新添加。",
      danger: true,
      confirmText: "关闭",
    });
    if (!ok) return;
  }
  showAdd.value = false;
  qrWaiting.value = false;
  importResult.value = null;
  importError.value = null;
  scanError.value = null;
}

async function submitImport() {
  importing.value = true;
  importError.value = null;
  try {
    importResult.value = await accountImportDesktop(
      form.value.platform_id,
      form.value.group_id || null,
    );
    const ok = importResult.value.imported.length;
    const fail = importResult.value.failed.length;
    pushToast(ok ? "success" : "error", `导入完成：成功 ${ok} 个，失败 ${fail} 个`);
    await load();
  } catch (err) {
    const e = err as { message?: string; code?: string };
    // 失败原因直接显示在弹窗内（常见：未检测到官方客户端凭据文件）
    importError.value =
      e?.message ?? "桌面端导入失败：未检测到官方客户端的登录凭据，请确认已安装并登录官方客户端，或改用「粘贴 Token」方式";
    showError(err, "桌面端导入失败");
  } finally {
    importing.value = false;
  }
}

function buildCredentials(): Record<string, unknown> {
  const t = tokenForm.value;
  switch (form.value.platform_id) {
    case "trae":
      return {
        token: t.token.trim(),
        refresh_token: t.refresh_token.trim() || null,
        user_id: t.user_id.trim() || null,
        device_id: t.device_id.trim() || null,
      };
    case "workbuddy":
      return {
        access_token: t.access_token.trim(),
        refresh_token: t.refresh_token.trim() || null,
        uid: t.uid.trim() || null,
        enterprise_id: t.enterprise_id.trim() || null,
        region: t.region,
      };
    case "qoder":
      return t.pat.trim()
        ? { pat: t.pat.trim(), region: t.region }
        : { access_token: t.access_token.trim(), region: t.region };
    default:
      return {};
  }
}

async function submitTokenPaste() {
  if (!form.value.account_name.trim()) {
    pushToast("info", "请填写账号名称");
    return;
  }
  applying.value = true;
  let createdId = "";
  try {
    const account = await accountAdd({
      platform_id: form.value.platform_id,
      account_name: form.value.account_name.trim(),
      group_id: form.value.group_id || null,
      note: "手动粘贴凭据",
    });
    createdId = account.id;
    const outcome = await accountApplyToken(account.id, buildCredentials());
    if (outcome.auth_status === "authorized") {
      pushToast(
        "success",
        `登录成功：${outcome.nickname ?? outcome.platform_account_id ?? account.account_name}`,
      );
    } else {
      // 宽松模式：凭据已保存，校验未通过不删号，可稍后重新验证
      pushToast(
        "info",
        "账号已保存，凭据在线校验未通过（已标记为待验证）。请核对 Token/设备号后可在账号列表重新验证。",
      );
    }
    showAdd.value = false;
    await load();
  } catch (err) {
    // 应用凭据失败时清理刚创建的账号，避免残留
    if (createdId) {
      await accountDelete(createdId, true).catch(() => {});
    }
    showError(err, "凭据校验未通过，已清理新建账号");
  } finally {
    applying.value = false;
  }
}

async function submitQr() {
  if (!form.value.account_name.trim()) {
    pushToast("info", "请填写账号名称");
    return;
  }
  applying.value = true;
  try {
    const account = await accountAdd({
      platform_id: form.value.platform_id,
      account_name: form.value.account_name.trim(),
      group_id: form.value.group_id || null,
      note: qrMethodLabel(),
    });
    const start = await accountAuthorize(account.id);
    qrWaiting.value = true;
    await openUrl(start.auth_url);
    pushToast("info", "已打开授权页，请在浏览器完成登录并确认");
    await load();
  } catch (err) {
    qrWaiting.value = false;
    const e = err as { message?: string };
    scanError.value = e?.message ?? "发起网页登录失败";
    showError(err, "发起网页登录失败");
  } finally {
    applying.value = false;
  }
}

async function submitPlain() {
  try {
    await accountAdd({
      platform_id: form.value.platform_id,
      account_name: form.value.account_name,
      group_id: form.value.group_id || null,
      platform_account_id: form.value.platform_account_id || null,
      account_type: form.value.account_type || null,
      note: form.value.note || null,
    });
    pushToast("success", "账号已添加（待授权）");
    showAdd.value = false;
    await load();
  } catch (err) {
    showError(err, "添加账号失败");
  }
}

function submitAdd() {
  if (!form.value.platform_id) return;
  switch (method.value) {
    case "desktop_import":
      submitImport();
      break;
    case "token_paste":
      submitTokenPaste();
      break;
    case "qr":
      submitQr();
      break;
    default:
      submitPlain();
  }
}

async function submitEdit() {
  if (!editing.value) return;
  try {
    await accountUpdate({
      account_id: editing.value.id,
      account_name: editing.value.account_name,
      group_id: editing.value.group_id ?? "",
      note: editing.value.note ?? "",
      enabled: editing.value.enabled,
      platform_account_id: editing.value.platform_account_id ?? "",
    });
    pushToast("success", "账号已更新");
    editing.value = null;
    await load();
  } catch (err) {
    showError(err, "更新账号失败");
  }
}

// ============ 授权 ============
async function startAuthorize(account: Account) {
  try {
    const start = await accountAuthorize(account.id);
    if (!start.auth_url) {
      // 服务端鉴权类平台（如 TRAE 企业版）直接完成
      pushToast("success", "授权完成（服务端鉴权）");
      await load();
      return;
    }
    authStart.value = start;
    authorizing.value = account;
    authOutcome.value = null;
    // 打开系统浏览器完成授权
    await openUrl(start.auth_url);
  } catch (err) {
    showError(err, "启动授权失败");
  }
}

async function openAuthorizeUrl() {
  if (authStart.value) {
    await openUrl(authStart.value.auth_url);
  }
}

// ============ 操作 ============
async function doValidate(account: Account) {
  try {
    const status = await accountValidate(account.id);
    pushToast("info", `授权状态：${authStatusMeta(status).text}`);
    await load();
  } catch (err) {
    showError(err, "校验失败");
  }
}

async function doRefreshToken(account: Account) {
  try {
    await accountRefreshToken(account.id);
    pushToast("success", "Token 已刷新");
    await load();
  } catch (err) {
    showError(err, "Token 刷新失败");
  }
}

async function doDisconnect(account: Account) {
  if (
    !(await appConfirm({
      title: "断开授权",
      message: `确认断开账号「${account.account_name}」的授权连接？`,
      danger: true,
      confirmText: "断开",
    }))
  )
    return;
  try {
    const msg = await accountDisconnect(account.id);
    pushToast("info", msg);
    await load();
  } catch (err) {
    showError(err, "断开连接失败");
  }
}

async function doRevoke(account: Account) {
  try {
    const msg = await accountRevokeToken(account.id);
    pushToast("info", msg);
    await load();
  } catch (err) {
    showError(err, "撤销凭证失败");
  }
}

async function doDelete(account: Account) {
  deleteTarget.value = account;
  deleteKeepHistory.value = true;
}

async function submitDelete() {
  const account = deleteTarget.value;
  if (!account) return;
  try {
    const msg = await accountDelete(account.id, deleteKeepHistory.value);
    pushToast("success", msg);
    deleteTarget.value = null;
    await load();
  } catch (err) {
    showError(err, "删除账号失败");
  }
}

async function doToggleEnabled(account: Account) {
  try {
    await accountUpdate({
      account_id: account.id,
      enabled: !account.enabled,
    });
    await load();
  } catch (err) {
    showError(err, "操作失败");
  }
}

async function traeListUsers(account: Account) {
  try {
    const data = await platformAdapterAction("trae_enterprise", "list_users", account.id, {
      account_id: account.id,
    });
    appInfo({
      title: "企业成员列表",
      content: JSON.stringify(data, null, 2).slice(0, 4000),
      mono: true,
    });
  } catch (err) {
    showError(err, "查询企业成员失败");
  }
}

async function createGroup() {
  groupName.value = "";
  showGroupModal.value = true;
}

async function submitGroup() {
  const name = groupName.value.trim();
  if (!name) return;
  try {
    await groupCreate(name);
    showGroupModal.value = false;
    await load();
    pushToast("success", "分组已创建");
  } catch (err) {
    showError(err, "创建分组失败");
  }
}

// ============ 批量操作 ============
const selectedIds = ref<string[]>([]);
const batchMenuOpen = ref(false);
const batchBusy = ref(false);

function toggleSelect(id: string) {
  const i = selectedIds.value.indexOf(id);
  if (i >= 0) selectedIds.value.splice(i, 1);
  else selectedIds.value.push(id);
}

function isSelected(id: string): boolean {
  return selectedIds.value.includes(id);
}

function toggleSelectAll() {
  const ids = filtered.value.map((a) => a.id);
  selectedIds.value =
    ids.length > 0 && selectedIds.value.length === ids.length ? [] : ids;
}

function selectedAccounts(): Account[] {
  return accounts.value.filter((a) => selectedIds.value.includes(a.id));
}

async function runBatch(label: string, fn: (a: Account) => Promise<unknown>) {
  const list = selectedAccounts();
  if (!list.length) {
    pushToast("error", "请先勾选要操作的账号");
    return;
  }
  batchBusy.value = true;
  batchMenuOpen.value = false;
  let ok = 0;
  let fail = 0;
  for (const a of list) {
    try {
      await fn(a);
      ok++;
    } catch {
      fail++;
    }
  }
  batchBusy.value = false;
  pushToast(
    fail ? "error" : "success",
    `${label}完成：成功 ${ok} 个${fail ? `，失败 ${fail} 个` : ""}`,
  );
  await load();
}

const batchActions = [
  { key: "validate", label: "批量校验授权" },
  { key: "enable", label: "批量启用" },
  { key: "disable", label: "批量停用" },
  { key: "checkin", label: "批量签到" },
  { key: "widget_show", label: "小组件中显示" },
  { key: "widget_hide", label: "小组件中隐藏" },
  { key: "delete", label: "批量删除" },
];

async function onBatchAction(key: string) {
  switch (key) {
    case "validate":
      await runBatch("批量校验", (a) => accountValidate(a.id));
      break;
    case "enable":
      await runBatch("批量启用", (a) =>
        accountUpdate({ account_id: a.id, enabled: true }),
      );
      break;
    case "disable":
      await runBatch("批量停用", (a) =>
        accountUpdate({ account_id: a.id, enabled: false }),
      );
      break;
    case "checkin":
      await runBatch("批量签到", (a) => checkinExecute(a.id));
      break;
    case "widget_show":
      await runBatch("批量显示", (a) => accountSetWidgetVisible(a.id, true));
      break;
    case "widget_hide":
      await runBatch("批量隐藏", (a) => accountSetWidgetVisible(a.id, false));
      break;
    case "delete": {
      batchMenuOpen.value = false;
      const ok = await appConfirm({
        title: "批量删除",
        message: `确定删除选中的 ${selectedIds.value.length} 个账号吗？删除后可在历史记录中查看（如开启保留）。`,
        confirmText: "删除",
        danger: true,
      });
      if (ok) await runBatch("批量删除", (a) => accountDelete(a.id, true));
      break;
    }
    default:
      batchMenuOpen.value = false;
  }
}
</script>

<template>
  <!-- z-index 抬升：后面表格面板的 backdrop-filter 形成层叠上下文，会把本面板里的批量操作下拉盖住 -->
  <div class="panel" style="margin-bottom: 16px; position: relative; z-index: 10">
    <div class="actions-row" style="align-items: center">
      <button class="btn btn-primary" @click="resetForm(); showAdd = true">＋ 添加账号</button>
      <button class="btn" @click="createGroup">📁 新建分组</button>
      <select v-model="platformFilter" class="input" style="width: 180px">
        <option value="">全部平台</option>
        <option v-for="p in platforms" :key="p.platform_id" :value="p.platform_id">
          {{ p.platform_name }}
        </option>
      </select>
      <select v-model="groupFilter" class="input" style="width: 160px">
        <option value="">全部分组</option>
        <option v-for="[id, name] in groups" :key="id" :value="id">{{ name }}</option>
      </select>
      <input
        v-model="keyword"
        class="input"
        placeholder="搜索账号名称 / 昵称 / 平台 ID"
        style="width: 260px"
      />
      <div style="position: relative; margin-left: auto">
        <button class="btn" :disabled="batchBusy" @click="batchMenuOpen = !batchMenuOpen">
          {{
            batchBusy
              ? "处理中…"
              : `批量操作${selectedIds.length ? `（${selectedIds.length}）` : ""}`
          }}
        </button>
        <div
          v-if="batchMenuOpen"
          class="act-menu"
          style="right: 0; top: calc(100% + 4px)"
          @click.stop
        >
          <button
            v-for="b in batchActions"
            :key="b.key"
            :class="{ danger: b.key === 'delete' }"
            :disabled="batchBusy"
            @click="onBatchAction(b.key)"
          >
            {{ b.label }}
          </button>
        </div>
      </div>
    </div>
  </div>

  <div v-if="loading" class="muted">加载中…</div>
  <div v-else-if="filtered.length === 0" class="empty">
    <div class="empty-icon">◉</div>
    暂无账号，点击「添加账号」开始
  </div>
  <div v-else class="panel" style="padding: 6px">
    <table class="table">
      <thead>
        <tr>
          <th style="width: 46px">
            <input
              type="checkbox"
              style="margin-right: 6px; vertical-align: middle"
              title="全选/取消当前筛选结果"
              :checked="filtered.length > 0 && selectedIds.length === filtered.length"
              @change="toggleSelectAll"
            />
            <span title="拖动调整账号顺序">⠿</span>
          </th>
          <th>账号</th>
          <th>平台</th>
          <th>授权状态</th>
          <th>平台账号 ID</th>
          <th>启用</th>
          <th style="width: 190px">操作</th>
        </tr>
      </thead>
      <tbody>
        <tr
          v-for="a in filtered"
          :key="a.id"
          :data-acc-id="a.id"
          :class="{ 'row-dragging': dragFromId === a.id, 'row-dragover': dragOverId === a.id && dragFromId && dragFromId !== a.id }"
        >
          <td class="drag-cell" title="勾选后可批量操作；拖动 ⠿ 调整顺序（需清空筛选）">
            <input
              type="checkbox"
              style="margin-right: 4px; vertical-align: middle"
              :checked="isSelected(a.id)"
              @change="toggleSelect(a.id)"
            />
            <span style="cursor: grab" @pointerdown="onHandlePointerDown($event, a.id)">⠿</span>
          </td>
          <td>
            <div style="display: flex; align-items: center; gap: 10px">
              <PlatformLogo :platform-id="a.platform_id" :name="platformName(a.platform_id)" :size="34" />
              <div style="min-width: 0">
                <div class="acc-name">{{ a.account_name }}</div>
                <div v-if="a.nickname" class="muted acc-sub">{{ a.nickname }}</div>
              </div>
            </div>
          </td>
          <td class="acc-nowrap">{{ platformName(a.platform_id) }}</td>
          <td>
            <span :class="'badge ' + authStatusMeta(a.auth_status).cls">
              <span class="dot" />{{ authStatusMeta(a.auth_status).text }}
            </span>
            <div class="muted acc-sub">校验：{{ fmtTime(a.last_verified_at) }}</div>
          </td>
          <td class="mono acc-id" :title="a.platform_account_id ?? ''">
            {{ a.platform_account_id ?? "-" }}
          </td>
          <td>
            <button class="btn btn-sm" @click="doToggleEnabled(a)">
              {{ a.enabled ? "已启用" : "已禁用" }}
            </button>
          </td>
          <td>
            <div class="act-bar">
              <button class="btn btn-xs" title="校验授权" @click="doValidate(a)">校验</button>
              <button class="btn btn-xs" title="刷新 Token" @click="doRefreshToken(a)">Token</button>
              <button class="btn btn-xs" title="编辑账号" @click="editing = a">编辑</button>
              <div class="act-more">
                <button
                  class="btn btn-xs act-dots"
                  title="更多操作"
                  @click.stop="toggleMore(a.id)"
                >⋯</button>
                <div v-if="moreId === a.id" class="act-menu" @click.stop>
                  <button
                    v-if="a.platform_id !== 'trae_enterprise'"
                    @click="startAuthorize(a); closeMore()"
                  >授权</button>
                  <button @click="doDisconnect(a); closeMore()">断开</button>
                  <button @click="doRevoke(a); closeMore()">撤销</button>
                  <button @click="openFreq(a); closeMore()">频率</button>
                  <button
                    v-if="a.platform_id === 'trae_enterprise'"
                    @click="traeListUsers(a); closeMore()"
                  >成员</button>
                  <button class="danger" @click="doDelete(a); closeMore()">删除</button>
                </div>
              </div>
            </div>
          </td>
        </tr>
      </tbody>
    </table>
  </div>

  <!-- 添加账号（登录向导） -->
  <Modal v-if="showAdd" title="添加账号" @close="closeAdd">
    <div class="field">
      <label>平台</label>
      <select v-model="form.platform_id" class="input" @change="onPlatformChange">
        <option v-for="p in platforms" :key="p.platform_id" :value="p.platform_id">
          {{ p.platform_name }}
        </option>
      </select>
    </div>
    <div class="field">
      <label>账号名称 *</label>
      <input v-model="form.account_name" class="input" placeholder="例如：我的主账号（用于区分多账号）" />
    </div>
    <div class="field">
      <label>分组</label>
      <select v-model="form.group_id" class="input">
        <option value="">未分组</option>
        <option v-for="[id, name] in groups" :key="id" :value="id">{{ name }}</option>
      </select>
    </div>

    <!-- 登录方式选择 -->
    <div
      v-if="hasMethod('desktop_import') || hasMethod('token_paste') || hasMethod('qr')"
      class="field"
    >
      <label>登录方式</label>
      <div class="actions-row">
        <button
          v-if="hasMethod('desktop_import')"
          class="btn btn-sm"
          :class="method === 'desktop_import' ? 'btn-primary' : ''"
          @click="method = 'desktop_import'"
        >
          桌面端导入
        </button>
        <button
          v-if="hasMethod('qr')"
          class="btn btn-sm"
          :class="method === 'qr' ? 'btn-primary' : ''"
          @click="method = 'qr'"
        >
          {{ qrMethodLabel() }}
        </button>
        <button
          v-if="hasMethod('token_paste')"
          class="btn btn-sm"
          :class="method === 'token_paste' ? 'btn-primary' : ''"
          @click="method = 'token_paste'"
        >
          粘贴 Token
        </button>
      </div>
    </div>

    <!-- 桌面端导入 -->
    <template v-if="method === 'desktop_import'">
      <p class="muted" style="margin-bottom: 10px">
        自动读取本机 {{ platformName(form.platform_id) }} 官方客户端已保存的登录态（Token
        只保存到系统凭证库）。请确保已在官方客户端登录。
      </p>
      <div v-if="importError" class="badge badge-err" style="display: block; white-space: normal; line-height: 1.6; padding: 8px 12px; margin-bottom: 10px">
        {{ importError }}
      </div>
      <div class="modal-actions">
        <button class="btn" @click="showAdd = false">取消</button>
        <button class="btn btn-primary" :disabled="importing" @click="submitImport">
          {{ importing ? "扫描中…" : "扫描并导入" }}
        </button>
      </div>
      <div v-if="importResult" style="margin-top: 12px">
        <div v-if="importResult.imported.length" class="badge badge-ok">
          已导入 {{ importResult.imported.length }} 个账号
        </div>
        <div v-for="f in importResult.failed" :key="f.label" class="muted" style="margin-top: 6px">
          ⚠ {{ f.label }}：{{ f.message }}
        </div>
      </div>
    </template>

    <!-- 扫码登录 / 网页登录 -->
    <template v-else-if="method === 'qr'">
      <p class="muted" style="margin-bottom: 10px">
        点击下方按钮后会在浏览器打开平台登录页，完成登录确认（扫码或账号验证）。
        授权完成后本窗口会自动收到结果。
      </p>
      <div v-if="scanError" class="badge badge-err" style="display: block; white-space: normal; line-height: 1.6; padding: 8px 12px; margin-bottom: 10px">
        {{ scanError }}
      </div>
      <div v-if="qrWaiting" class="badge badge-warn">
        等待授权确认中… 请在浏览器完成登录，完成后会自动关闭本窗口。
      </div>
      <div class="modal-actions">
        <button class="btn" @click="closeAdd">取消</button>
        <button class="btn btn-primary" :disabled="applying || qrWaiting" @click="submitQr">
          {{ qrWaiting ? "等待确认…" : "打开登录页并等待" }}
        </button>
      </div>
    </template>

    <!-- 粘贴 Token -->
    <template v-else-if="method === 'token_paste'">
      <template v-if="form.platform_id === 'trae'">
        <p class="muted" style="margin-bottom: 10px">
          从 TRAE 客户端 %APPDATA%\Trae CN\User\globalStorage\storage.json 中获取登录态
          Token（键 iCubeAuthInfo://trae-cn），或使用抓包获得的 Token。
        </p>
        <div class="field">
          <label>Token *</label>
          <input v-model="tokenForm.token" class="input mono" placeholder="eyJ…（TRAE 登录态 Token）" />
        </div>
        <div class="field">
          <label>RefreshToken（选填）</label>
          <input v-model="tokenForm.refresh_token" class="input mono" />
        </div>
        <div class="field">
          <label>User ID（选填）</label>
          <input v-model="tokenForm.user_id" class="input mono" />
        </div>
        <div class="field">
          <label>设备号 device_id（选填，接口要求真实设备号）</label>
          <input v-model="tokenForm.device_id" class="input mono" />
        </div>
      </template>
      <template v-else-if="form.platform_id === 'workbuddy'">
        <p class="muted" style="margin-bottom: 10px">
          粘贴 WorkBuddy / CodeBuddy 客户端会话凭据（抓包或凭据文件获取）。
        </p>
        <div class="field">
          <label>AccessToken *</label>
          <input v-model="tokenForm.access_token" class="input mono" />
        </div>
        <div class="field">
          <label>RefreshToken（选填，用于自动刷新）</label>
          <input v-model="tokenForm.refresh_token" class="input mono" />
        </div>
        <div class="field">
          <label>用户 ID uid（选填）</label>
          <input v-model="tokenForm.uid" class="input mono" />
        </div>
        <div class="field">
          <label>企业 / 租户 ID enterprise_id（选填）</label>
          <input v-model="tokenForm.enterprise_id" class="input mono" />
        </div>
        <div class="field">
          <label>账号区域</label>
          <select v-model="tokenForm.region" class="input">
            <option value="cn">国内版 CodeBuddy</option>
            <option value="intl">国际版 WorkBuddy</option>
          </select>
        </div>
      </template>
      <template v-else-if="form.platform_id === 'qoder'">
        <p class="muted" style="margin-bottom: 10px">
          在 Qoder 客户端 / 官网生成 Personal Access Token（pt- 开头）后粘贴到此处。
        </p>
        <div class="field">
          <label>Personal Access Token（pt-）</label>
          <input v-model="tokenForm.pat" class="input mono" placeholder="pt-…" />
        </div>
        <div class="field">
          <label>或直接粘贴会话 Token（二选一）</label>
          <input v-model="tokenForm.access_token" class="input mono" />
        </div>
        <div class="field">
          <label>账号区域</label>
          <select v-model="tokenForm.region" class="input">
            <option value="cn">国内版 qoder.com.cn</option>
            <option value="intl">国际版 qoder.sh</option>
          </select>
        </div>
      </template>
      <div class="modal-actions">
        <button class="btn" @click="showAdd = false">取消</button>
        <button class="btn btn-primary" :disabled="applying" @click="submitTokenPaste">
          {{ applying ? "校验中…" : "校验并保存" }}
        </button>
      </div>
    </template>

    <!-- 手动填写（无在线登录方式的平台） -->
    <template v-else>
      <div class="field">
        <label>平台账号 ID（选填）</label>
        <input v-model="form.platform_account_id" class="input" placeholder="member_id / open_id" />
      </div>
      <div class="field">
        <label>账号类型</label>
        <select v-model="form.account_type" class="input">
          <option value="personal">个人账号</option>
          <option value="organization">组织账号</option>
          <option value="service">服务账号</option>
        </select>
      </div>
      <div class="field">
        <label>备注</label>
        <textarea v-model="form.note" class="input" placeholder="选填" />
      </div>
      <div class="modal-actions">
        <button class="btn" @click="showAdd = false">取消</button>
        <button class="btn btn-primary" :disabled="!form.account_name" @click="submitAdd">
          添加
        </button>
      </div>
    </template>
  </Modal>

  <!-- 编辑账号 -->
  <Modal v-if="editing" title="编辑账号" @close="editing = null">
    <div class="field">
      <label>账号名称</label>
      <input v-model="editing.account_name" class="input" />
    </div>
    <div class="field">
      <label>分组</label>
      <select v-model="editing.group_id" class="input">
        <option :value="null">未分组</option>
        <option v-for="[id, name] in groups" :key="id" :value="id">{{ name }}</option>
      </select>
    </div>
    <div class="field">
      <label>平台账号 ID</label>
      <input v-model="editing.platform_account_id" class="input" />
    </div>
    <div class="field">
      <label>备注</label>
      <textarea v-model="editing.note" class="input" />
    </div>
    <div class="modal-actions">
      <button class="btn" @click="editing = null">取消</button>
      <button class="btn btn-primary" @click="submitEdit">保存</button>
    </div>
  </Modal>

  <!-- 授权流程（轮询等待） -->
  <Modal v-if="authorizing" :title="`授权：${authorizing.account_name}`" @close="authorizing = null">
    <p class="muted" style="margin-bottom: 12px">
      系统已打开浏览器跳转到平台授权页。完成授权后 Agkehub
      会自动收到结果并更新账号状态；若长时间未响应，请检查浏览器页面是否已确认。
    </p>
    <div class="modal-actions" style="justify-content: space-between">
      <button class="btn" @click="openAuthorizeUrl">重新打开授权页</button>
      <button class="btn btn-primary" @click="authorizing = null">关闭</button>
    </div>
    <p v-if="authOutcome" class="badge badge-ok" style="margin-top: 12px">
      已授权：{{ authOutcome.nickname ?? authOutcome.platform_account_id }}
    </p>
  </Modal>

  <!-- 新建分组（主题化弹窗） -->
  <Modal v-if="showGroupModal" title="新建分组" width="360px" @close="showGroupModal = false">
    <div class="field">
      <label>分组名称</label>
      <input
        id="group-name-input"
        ref="groupNameInput"
        v-model="groupName"
        class="input"
        placeholder="如：工作号、项目 A"
        maxlength="40"
        style="width: 100%"
        @keydown.enter="submitGroup"
      />
    </div>
    <div class="modal-actions">
      <button class="btn" @click="showGroupModal = false">取消</button>
      <button class="btn btn-primary" :disabled="!groupName.trim()" @click="submitGroup">
        创建
      </button>
    </div>
  </Modal>

  <!-- 查询频率设置弹窗 -->
  <Modal v-if="freqModal && freqTarget" :title="'查询频率 · ' + freqTarget.account_name" width="460px" @close="freqModal = false">
    <div class="field">
      <label>查询模式</label>
      <select v-model="freqForm.mode" class="input">
        <option value="global">跟随全局设置</option>
        <option value="never">不查询（完全停用余额刷新）</option>
        <option value="monthly">每月额度模式（用完即停查，重置日恢复）</option>
      </select>
    </div>
    <div v-if="freqForm.mode === 'monthly'" class="field">
      <label>每月重置日（1-31，额度在这一天恢复）</label>
      <input
        v-model.number="freqForm.reset_day"
        class="input"
        type="number"
        min="1"
        max="31"
      />
    </div>
    <div v-if="freqForm.mode === 'monthly'" class="field">
      <label class="check-row">
        <input v-model="freqForm.force" type="checkbox" />
        余量为 0 时仍强制查询（在外部获得额度后勾选）
      </label>
    </div>
    <div class="muted" style="margin: 6px 0 0; line-height: 1.7">
      说明：月度额度账号用完后反复查询没有意义，该配置优先级高于全局自动刷新 ——
      余量耗尽后到重置日前自动跳过查询，重置日当天恢复正常。手动单账号刷新不受影响。
    </div>
    <div class="modal-actions">
      <button class="btn" @click="freqModal = false">取消</button>
      <button class="btn btn-primary" @click="submitFreq">保存</button>
    </div>
  </Modal>

  <!-- 删除账号（主题化确认弹窗） -->
  <Modal
    v-if="deleteTarget"
    :title="'删除账号'"
    width="380px"
    @close="deleteTarget = null"
  >
    <p style="margin: 0 0 10px">
      确认删除「<strong>{{ deleteTarget.account_name }}</strong
      >」（{{ platformName(deleteTarget.platform_id) }}）？
    </p>
    <label style="display: flex; align-items: center; gap: 8px; cursor: pointer">
      <input v-model="deleteKeepHistory" type="checkbox" />
      保留历史记录（积分 / 签到 / 用量）
    </label>
    <div class="modal-actions">
      <button class="btn" @click="deleteTarget = null">取消</button>
      <button class="btn btn-danger" @click="submitDelete">删除</button>
    </div>
  </Modal>
</template>

<style scoped>
/* 长按拖拽排序 */
.drag-cell {
  color: var(--text-2);
  cursor: grab;
  user-select: none;
  touch-action: none;
  font-size: 14px;
  text-align: center;
}
.row-dragging {
  opacity: 0.55;
  background: var(--accent-soft, rgba(0, 0, 0, 0.04));
}
.row-dragging .drag-cell {
  cursor: grabbing;
  color: var(--accent);
}
.row-dragover {
  background: var(--accent-soft, rgba(0, 0, 0, 0.03));
  box-shadow: inset 0 2px 0 var(--accent);
}

.acc-name {
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 160px;
}
.acc-sub {
  font-size: 11px;
  margin-top: 3px;
  white-space: nowrap;
}
.acc-nowrap {
  white-space: nowrap;
}
.acc-id {
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 行内操作：单行紧凑按钮 + ⋯ 溢出菜单 */
.act-bar {
  display: flex;
  align-items: center;
  gap: 4px;
  white-space: nowrap;
}
.btn-xs {
  padding: 2px 8px;
  font-size: 12px;
  line-height: 18px;
  border-radius: 6px;
}
.act-dots {
  min-width: 26px;
  letter-spacing: 1px;
}
.act-more {
  position: relative;
}
.act-menu {
  position: absolute;
  right: 0;
  top: calc(100% + 4px);
  z-index: 40;
  min-width: 96px;
  padding: 4px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  background: var(--panel, #fff);
  border: 1px solid var(--border, #e5e7eb);
  border-radius: 8px;
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.14);
}
.act-menu button {
  border: 0;
  background: transparent;
  text-align: left;
  padding: 5px 10px;
  font-size: 12px;
  border-radius: 6px;
  cursor: pointer;
  color: var(--text, #333);
}
.act-menu button:hover {
  background: var(--hover, rgba(0, 0, 0, 0.05));
}
.act-menu button.danger {
  color: #e5484d;
}
.act-menu button.danger:hover {
  background: rgba(229, 72, 77, 0.1);
}
</style>
