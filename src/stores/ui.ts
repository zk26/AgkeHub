/// 全局 UI 状态：Toast 通知（相同内容自动去重，最多同时显示 5 条）+ 主题化确认/信息弹窗
import { reactive, ref } from "vue";

export interface Toast {
  id: number;
  type: "success" | "error" | "info";
  message: string;
}

const state = reactive({
  toasts: [] as Toast[],
});

let nextId = 1;

export function useToasts() {
  return state;
}

export function pushToast(type: Toast["type"], message: string, ttl = 4000) {
  // 相同类型 + 相同内容：只刷新已有那条的剩余时间，避免连续操作时堆叠刷屏
  const existing = state.toasts.find((t) => t.type === type && t.message === message);
  if (existing) {
    removeToast(existing.id);
  }
  // 上限保护：超过 5 条时移除最早的
  while (state.toasts.length >= 5) {
    removeToast(state.toasts[0].id);
  }
  const id = nextId++;
  state.toasts.push({ id, type, message });
  if (ttl > 0) {
    setTimeout(() => removeToast(id), ttl);
  }
}

export function removeToast(id: number) {
  const idx = state.toasts.findIndex((t) => t.id === id);
  if (idx >= 0) state.toasts.splice(idx, 1);
}

/** 展示后端统一错误的用户可读信息 */
export function showError(err: unknown, fallback = "操作失败") {
  const e = err as { message?: string; code?: string };
  pushToast("error", e?.message ? `[${e.code ?? "ERROR"}] ${e.message}` : fallback, 6000);
}

// ============ 主题化确认弹窗（替代原生 confirm） ============
export interface ConfirmOptions {
  title: string;
  message: string;
  confirmText?: string;
  danger?: boolean;
}

export const confirmState = ref<ConfirmOptions | null>(null);
let confirmResolver: ((v: boolean) => void) | null = null;

/** 弹出确认框，resolve(true)=确认，resolve(false)=取消 */
export function appConfirm(opts: ConfirmOptions): Promise<boolean> {
  // 已有弹窗未处理时先拒绝旧的，避免 resolver 丢失
  if (confirmResolver) confirmResolver(false);
  confirmState.value = opts;
  return new Promise((resolve) => {
    confirmResolver = resolve;
  });
}

export function resolveConfirm(v: boolean) {
  confirmState.value = null;
  confirmResolver?.(v);
  confirmResolver = null;
}

// ============ 主题化信息弹窗（替代原生 alert） ============
export interface InfoOptions {
  title: string;
  content: string;
  /** 是否等宽字体展示（JSON 等） */
  mono?: boolean;
}

export const infoState = ref<InfoOptions | null>(null);

export function appInfo(opts: InfoOptions) {
  infoState.value = opts;
}

// ============ 签到数据变更信号（后端 checkin://updated 事件驱动） ============
export const checkinTick = ref(0);

export function bumpCheckin() {
  checkinTick.value += 1;
}

// ============ 应用更新状态（启动静默检查 + 版本号红点） ============
export const updateAvailable = ref(false);
export const updateLatestVersion = ref("");
/** 已检查到的更新详情（红点已亮时点击版本号直接开弹窗，不再重复请求） */
export interface UpdateDetails {
  latest_version: string;
  release_url: string;
  release_notes: string | null;
  source: string;
  asset_url: string | null;
}
export const updateDetails = ref<UpdateDetails | null>(null);

/** 当前应用版本（从 tauri.conf.json 读取，避免硬编码过期） */
export const appVersion = ref("2.0.16");

export async function loadAppVersion() {
  try {
    const { getVersion } = await import("@tauri-apps/api/app");
    appVersion.value = await getVersion();
  } catch {
    /* 读取失败保留默认值 */
  }
}
// 模块加载即读取真实版本号（侧栏/关于页共用，避免硬编码过期）
void loadAppVersion();

export function setUpdateState(latest: string | null, details?: UpdateDetails | null) {
  updateLatestVersion.value = latest ?? "";
  updateAvailable.value = !!latest;
  if (latest && details) {
    updateDetails.value = details;
  } else if (!latest) {
    updateDetails.value = null;
  }
}
