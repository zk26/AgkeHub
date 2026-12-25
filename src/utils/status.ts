/// 状态徽章映射工具
export interface StatusMeta {
  text: string;
  cls: string;
}

const AUTH_STATUS: Record<string, StatusMeta> = {
  authorized: { text: "已授权", cls: "badge-ok" },
  pending: { text: "待授权", cls: "badge-warn" },
  expired: { text: "已过期", cls: "badge-err" },
  revoked: { text: "已撤销", cls: "badge-muted" },
  error: { text: "异常", cls: "badge-err" },
};

export function authStatusMeta(s: string): StatusMeta {
  return AUTH_STATUS[s] ?? { text: s, cls: "badge-muted" };
}

const CHECKIN_STATUS: Record<string, StatusMeta> = {
  checked_in: { text: "已签到", cls: "badge-ok" },
  not_checked_in: { text: "未签到", cls: "badge-warn" },
  manual_required: { text: "需人工签到", cls: "badge-warn" },
  unknown: { text: "未知", cls: "badge-muted" },
  failed: { text: "签到失败", cls: "badge-err" },
  skipped: { text: "已跳过", cls: "badge-muted" },
};

export function checkinStatusMeta(s: string): StatusMeta {
  return CHECKIN_STATUS[s] ?? { text: s, cls: "badge-muted" };
}

const TASK_STATUS: Record<string, StatusMeta> = {
  pending: { text: "等待中", cls: "badge-info" },
  running: { text: "执行中", cls: "badge-info" },
  succeeded: { text: "已完成", cls: "badge-ok" },
  failed: { text: "失败", cls: "badge-err" },
  cancelled: { text: "已取消", cls: "badge-muted" },
};

export function taskStatusMeta(s: string): StatusMeta {
  return TASK_STATUS[s] ?? { text: s, cls: "badge-muted" };
}

export function platformAvatarClass(platformId: string): string {
  const known = ["workbuddy", "trae", "trae_enterprise", "qoder"];
  return known.includes(platformId)
    ? `platform-avatar avatar-${platformId}`
    : "platform-avatar avatar-default";
}

export function fmtTime(iso: string | null | undefined): string {
  if (!iso) return "-";
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso;
  return d.toLocaleString("zh-CN", { hour12: false });
}

export function fmtNum(v: number | null | undefined, digits = 2): string {
  if (v === null || v === undefined) return "-";
  return Number(v).toFixed(digits).replace(/\.?0+$/, "");
}

/** 可用额度展示：无数据也显示 0（不显示 “–”） */
export function fmtAvail(v: number | null | undefined): string {
  return fmtNum(v ?? 0);
}
