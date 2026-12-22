import type { RunStatus, ScheduleKind, Task } from "@/lib/types";

/** 后端任务数据集命名规范（typed projection 按这些前缀匹配）。 */
export const TASK_DATASETS: { value: string; label: string }[] = [
  { value: "kline.daily", label: "日 K 线" },
  { value: "quote.snapshot", label: "实时快照" },
  { value: "minute.bars", label: "分时" },
  { value: "tick.trade", label: "逐笔成交" },
  { value: "f10.company", label: "公司资料 F10" },
  { value: "finance.snapshot", label: "财务快照" },
  { value: "finance.reports", label: "专业财报" },
  { value: "capital_changes", label: "股本变迁" },
  { value: "news.market", label: "市场快讯" },
  { value: "news.announcement", label: "公司公告" },
  { value: "news.roadshow", label: "路演" },
  { value: "news.company", label: "公司新闻" },
];

/** 只登记已核对过 gateway 签名的参数形态，不猜参数名。 */
export const PARAM_SKELETONS: Record<string, string> = {
  kline: '{\n  "code": ["sz000001"],\n  "period": "day",\n  "count": 200\n}',
  "kline.daily": '{\n  "code": ["sz000001"],\n  "period": "day",\n  "count": 200\n}',
};

export const PARAM_HINTS: Record<string, string> = {
  kline: "数组 code 会被分片；添加 params.page 可启用分页，params.window 声明回补窗口。",
  "kline.daily": "数组 code 会被分片；添加 params.page 可启用分页，params.window 声明回补窗口。",
};

export interface TaskSeed {
  name?: string;
  dataset?: string;
  method?: string;
  params?: Record<string, unknown>;
  port?: number;
  mode?: Task["mode"];
  watermark_type?: string | null;
  overlap_days?: number | null;
  shard_size?: number;
  max_pages?: number | null;
  max_records?: number | null;
  schedule_kind?: ScheduleKind;
  schedule_expr?: string | null;
  timeout_ms?: number;
  retry?: number;
  concurrency?: number;
  retention_days?: number | null;
}

export const TASK_TEMPLATES: {
  id: string;
  name: string;
  description: string;
  seed: TaskSeed;
}[] = [
  {
    id: "blank",
    name: "空白高级任务",
    description: "手填数据集、方法与参数，适合专家",
    seed: {},
  },
  {
    id: "kline",
    name: "日线全市场",
    description: "复用已核对过的 bars.get 参数骨架，可再改代码列表",
    seed: {
      name: "日线全市场",
      dataset: "kline.daily",
      method: "bars.get",
      params: JSON.parse(PARAM_SKELETONS["kline.daily"]) as Record<string, unknown>,
      mode: "incremental",
      watermark_type: "trade_date",
      schedule_kind: "daily",
      schedule_expr: "17:30",
      shard_size: 50,
      concurrency: 1,
    },
  },
  {
    id: "cls-all",
    name: "财联社 7×24（全部分类）",
    description: "公网 HTTPS 直连，默认 5 分钟增量、每轮最多 5 页；内置限流与冷却",
    seed: {
      name: "财联社 7×24 全部分类",
      dataset: "news.market",
      method: "news.cls_telegraph",
      params: { news_scope: { kind: "telegraph", category: "" } },
      port: 443,
      mode: "incremental",
      schedule_kind: "interval",
      schedule_expr: "5m",
      max_pages: 5,
    },
  },
  {
    id: "cls-red",
    name: "财联社 7×24（加红）",
    description: "只采集财联社加红电报，默认 5 分钟增量",
    seed: {
      name: "财联社 7×24 加红",
      dataset: "news.market",
      method: "news.cls_telegraph",
      params: { news_scope: { kind: "telegraph", category: "red" } },
      port: 443,
      mode: "incremental",
      schedule_kind: "interval",
      schedule_expr: "5m",
      max_pages: 5,
    },
  },
  {
    id: "cls-announcement",
    name: "财联社 7×24（公司）",
    description: "只采集财联社公司类电报，默认 5 分钟增量",
    seed: {
      name: "财联社 7×24 公司",
      dataset: "news.market",
      method: "news.cls_telegraph",
      params: { news_scope: { kind: "telegraph", category: "announcement" } },
      port: 443,
      mode: "incremental",
      schedule_kind: "interval",
      schedule_expr: "5m",
      max_pages: 5,
    },
  },
  {
    id: "cls-watch",
    name: "财联社 7×24（看盘）",
    description: "只采集财联社看盘类电报，默认 5 分钟增量",
    seed: {
      name: "财联社 7×24 看盘",
      dataset: "news.market",
      method: "news.cls_telegraph",
      params: { news_scope: { kind: "telegraph", category: "watch" } },
      port: 443,
      mode: "incremental",
      schedule_kind: "interval",
      schedule_expr: "5m",
      max_pages: 5,
    },
  },
  {
    id: "sina-live",
    name: "新浪财经 7×24 直播",
    description: "公网 HTTPS 直连新浪财经 7×24，默认 5 分钟增量、每轮最多 5 页；共用限流与冷却",
    seed: {
      name: "新浪财经 7×24 直播",
      dataset: "news.market",
      method: "news.sina_7x24",
      params: { news_scope: { kind: "sina" } },
      port: 443,
      mode: "incremental",
      schedule_kind: "interval",
      schedule_expr: "5m",
      max_pages: 5,
    },
  },
];

/** 从现有任务复制出一个不立即运行的草稿。 */
export function cloneSeed(task: Task): TaskSeed {
  return {
    name: `${task.name} 副本`,
    dataset: task.dataset,
    method: task.method,
    params: task.params,
    port: task.port,
    mode: task.mode,
    watermark_type: task.watermark_type,
    overlap_days: task.overlap_days,
    shard_size: task.shard_size,
    max_pages: task.max_pages,
    max_records: task.max_records,
    schedule_kind: task.schedule_kind,
    schedule_expr: task.schedule_expr,
    timeout_ms: task.timeout_ms,
    retry: task.retry,
    concurrency: task.concurrency,
    retention_days: task.retention_days,
  };
}

/** 与后端 api_presets.rs 一致的家族归类，用于任务筛选。 */
export function familyOf(dataset: string): "market" | "financial" | "news" | "other" {
  const value = dataset.trim().toLowerCase();
  if (value.startsWith("news")) return "news";
  if (value.startsWith("f10") || value.includes("financ") || value.includes("capital")) {
    return "financial";
  }
  if (
    value.startsWith("kline") ||
    value.startsWith("quote") ||
    value.startsWith("minute") ||
    value.startsWith("tick") ||
    value.startsWith("trade")
  ) {
    return "market";
  }
  return "other";
}

export function freshKlineSeed(): TaskSeed {
  return {
    dataset: "kline.daily",
    method: "bars.get",
    params: JSON.parse(PARAM_SKELETONS["kline.daily"]) as Record<string, unknown>,
  };
}

export function presetCreateSeed(presetId: string): TaskSeed {
  switch (presetId) {
    case "market":
      return freshKlineSeed();
    case "news":
      return { dataset: "news.market", method: "", params: {} };
    case "financial":
      return { dataset: "f10.company", method: "", params: {} };
    default:
      return {};
  }
}

export function triggerLabel(trigger: string): string {
  switch (trigger) {
    case "console":
      return "手动";
    case "schedule":
      return "调度";
    case "resume":
      return "续跑";
    case "manual":
      return "手动";
    default:
      return trigger || "—";
  }
}

export function scheduleLabel(task: Pick<Task, "schedule_kind" | "schedule_expr">): string {
  if (task.schedule_kind === "manual") return "手动";
  if (task.schedule_kind === "daily") return `每日 ${task.schedule_expr ?? "—"}`;
  if (task.schedule_kind === "interval") return `间隔 ${task.schedule_expr ?? "—"}`;
  return `${task.schedule_kind} ${task.schedule_expr ?? ""}`.trim();
}

export function isActiveRun(status: RunStatus): boolean {
  return status === "running";
}

export function canResume(status: RunStatus): boolean {
  return status === "paused" || status === "failed" || status === "cancelled";
}
