import { cloneElement, isValidElement, useEffect, useId, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input, Label, Select, Textarea } from "@/components/ui/input";
import { ErrorLine } from "@/components/panel";
import {
  PARAM_HINTS,
  PARAM_SKELETONS,
  TASK_DATASETS,
  TASK_TEMPLATES,
  type TaskSeed,
} from "@/lib/collect";
import { errorText } from "@/lib/errors";
import { useMethods, validateTask, type TaskInput } from "@/api/collect";
import type { Task, TaskValidationError } from "@/lib/types";

// 采集任务抽屉：新建（三步向导）与编辑（单页）共用，从右侧滑出，左侧任务表保持可见。
// 校验全部前置到提交前——数字越界、调度表达式、params 语法都在行内报错。
// 不用 `Number(x) || 默认值`：0 和非法输入必须显式拒绝，而不是被静默改写。

type IntervalUnit = "s" | "m" | "h" | "d";

const SPAN = { full: "col-span-4", half: "col-span-2", quarter: "col-span-1" } as const;

/** 分片数复刻 `collect.rs` 的 build_shards：数组才切，字符串或无 code 都是 1 片。 */
function estimateShards(
  params: string,
  shardSize: string,
): { count: number; codes: number; perShard: number } | null {
  let parsed: unknown;
  try {
    parsed = params.trim() ? JSON.parse(params) : {};
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== "object") return { count: 1, codes: 0, perShard: 0 };
  const record = parsed as Record<string, unknown>;
  const list = Array.isArray(record.code)
    ? record.code
    : Array.isArray(record.codes)
      ? record.codes
      : null;
  if (!list || list.length === 0) return { count: 1, codes: 0, perShard: 0 };
  const size = Number(shardSize);
  if (!Number.isInteger(size) || size < 1) return null;
  return {
    count: Math.ceil(list.length / size),
    codes: list.length,
    perShard: Math.min(list.length, size),
  };
}

/// Measured on the live gateway: `bars.get` takes ~59 ms per symbol and the
/// client gives up after 8 s, so a shard much above ~130 symbols cannot finish.
/// The figure is per response, so it is the floor for any dataset of that size.
const MS_PER_CODE = 59;
const GATEWAY_DEADLINE_MS = 8_000;

/** 整数读入：空、非整数、越界都返回错误消息，绝不返回默认值。 */
function readInt(raw: string, min: number, max: number): number | string {
  const text = raw.trim();
  if (text === "") return "不能为空";
  if (!/^\d+$/.test(text)) return "必须是整数";
  const value = Number(text);
  if (value < min || value > max) return `取值 ${min}–${max}`;
  return value;
}

function readOptionalInt(raw: string, min: number, max: number): number | null | string {
  if (raw.trim() === "") return null;
  return readInt(raw, min, max);
}

function parseIntervalExpr(expr: string, kind: string): { value: string; unit: IntervalUnit } {
  if (kind !== "interval") return { value: "600", unit: "s" };
  const match = /^(\d+)([smhd]?)$/.exec(expr.trim().toLowerCase());
  if (!match) return { value: "600", unit: "s" };
  return { value: match[1], unit: (match[2] || "s") as IntervalUnit };
}

function describeInterval(value: string, unit: IntervalUnit): string {
  const amount = Number(value);
  if (!Number.isInteger(amount) || amount < 1) return "间隔需要一个正整数";
  const label: Record<IntervalUnit, string> = { s: "秒", m: "分钟", h: "小时", d: "天" };
  return `每 ${amount} ${label[unit]}运行一次`;
}

const SERVER_FIELD_MAP: Record<string, string> = {
  name: "name",
  dataset: "dataset",
  method: "method",
  params: "params",
  mode: "mode",
  port: "port",
  schedule_kind: "schedule",
  schedule_expr: "schedule",
  shard_size: "shardSize",
  concurrency: "concurrency",
  timeout_ms: "timeout",
  retry: "retry",
  overlap_days: "overlap",
  max_pages: "maxPages",
  max_records: "maxRecords",
  retention_days: "retention",
};

function applyServerErrors(
  issues: TaskValidationError[],
): { errors: Record<string, string>; formError: string | null } {
  const errors: Record<string, string> = {};
  const form: string[] = [];
  for (const issue of issues) {
    const text = issue.hint ? `${issue.message}（${issue.hint}）` : issue.message;
    const key = SERVER_FIELD_MAP[issue.field];
    if (key) errors[key] = text;
    else form.push(text);
  }
  return {
    errors,
    formError: form.length > 0 ? form.join("；") : Object.keys(errors).length > 0 ? "有字段不合法，按提示改完再提交。" : null,
  };
}

function messageField(message: string): string | null {
  if (/^schedule/i.test(message) || /调度/.test(message)) return "schedule";
  if (/params|news_scope/i.test(message)) return "params";
  if (/method/i.test(message)) return "method";
  if (/mode/i.test(message)) return "mode";
  if (/port|端口/i.test(message)) return "port";
  if (/shard_size/i.test(message)) return "shardSize";
  if (/concurrency/i.test(message)) return "concurrency";
  if (/timeout/i.test(message)) return "timeout";
  if (/retry/i.test(message)) return "retry";
  if (/overlap/i.test(message)) return "overlap";
  if (/max_pages/i.test(message)) return "maxPages";
  if (/max_records/i.test(message)) return "maxRecords";
  if (/retention/i.test(message)) return "retention";
  if (/name|任务名/i.test(message)) return "name";
  if (/dataset|数据集/i.test(message)) return "dataset";
  return null;
}

export function TaskDrawer({
  task,
  seed,
  pending,
  onClose,
  onSubmit,
}: {
  task: Task | null;
  seed?: TaskSeed | null;
  pending: boolean;
  onClose: () => void;
  onSubmit: (input: TaskInput, runAfter: boolean) => Promise<void> | void;
}) {
  const methods = useMethods();
  const source: TaskSeed = task ?? seed ?? {};
  const initialName = source.name ?? "";
  const initialDataset = source.dataset ?? "kline.daily";
  const initialMethod = source.method ?? "bars.get";
  const initialParamsText =
    source.params !== undefined
      ? JSON.stringify(source.params ?? {}, null, 2)
      : (PARAM_SKELETONS[initialDataset] ?? PARAM_SKELETONS.klines ?? "{\n  \n}");
  const initialPort = String(source.port ?? 7709);
  const initialMode = source.mode ?? "incremental";
  const initialWatermark = source.watermark_type ?? "";
  const initialScheduleKind = source.schedule_kind ?? "manual";
  const initialDailyTime =
    initialScheduleKind === "daily" ? (source.schedule_expr ?? "09:30") : "09:30";
  const initialInterval = parseIntervalExpr(source.schedule_expr ?? "", initialScheduleKind);
  const initialShardSize = String(source.shard_size ?? 50);
  const initialConcurrency = String(source.concurrency ?? 1);
  const initialTimeoutMs = String(source.timeout_ms ?? 10000);
  const initialRetry = String(source.retry ?? 2);
  const initialMaxPages = source.max_pages != null ? String(source.max_pages) : "";
  const initialMaxRecords = source.max_records != null ? String(source.max_records) : "";
  const initialOverlapDays = String(source.overlap_days ?? 0);
  const initialRetentionDays = source.retention_days != null ? String(source.retention_days) : "";

  const [step, setStep] = useState<1 | 2 | 3>(task || seed ? 2 : 1);
  const [selectedTemplate, setSelectedTemplate] = useState("blank");
  const [name, setName] = useState(initialName);
  const [dataset, setDataset] = useState(initialDataset);
  const [method, setMethod] = useState(initialMethod);
  const [params, setParams] = useState(initialParamsText);
  const [port, setPort] = useState(initialPort);
  const [mode, setMode] = useState<string>(initialMode);
  const [watermarkType, setWatermarkType] = useState(initialWatermark);
  const [scheduleKind, setScheduleKind] = useState<string>(initialScheduleKind);
  const [dailyTime, setDailyTime] = useState(initialDailyTime);
  const [intervalValue, setIntervalValue] = useState(initialInterval.value);
  const [intervalUnit, setIntervalUnit] = useState<IntervalUnit>(initialInterval.unit);
  const [shardSize, setShardSize] = useState(initialShardSize);
  const [concurrency, setConcurrency] = useState(initialConcurrency);
  const [timeoutMs, setTimeoutMs] = useState(initialTimeoutMs);
  const [retry, setRetry] = useState(initialRetry);
  const [maxPages, setMaxPages] = useState(initialMaxPages);
  const [maxRecords, setMaxRecords] = useState(initialMaxRecords);
  const [overlapDays, setOverlapDays] = useState(initialOverlapDays);
  const [retentionDays, setRetentionDays] = useState(initialRetentionDays);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const shards = useMemo(() => estimateShards(params, shardSize), [params, shardSize]);
  const knownMethods = methods.data?.methods;
  const methodSuggestions = knownMethods ?? [];
  const isNews = dataset.trim().startsWith("news");
  const seeded = Boolean(seed && !task);
  const skeleton = PARAM_SKELETONS[dataset.trim()] ?? PARAM_SKELETONS.klines;
  const paramHint = PARAM_HINTS[dataset.trim()] ?? "数组 code 会被分片；params.page 启用分页，params.window 声明回补窗口。";

  const dirty =
    name !== initialName ||
    dataset !== initialDataset ||
    method !== initialMethod ||
    params !== initialParamsText ||
    port !== initialPort ||
    mode !== initialMode ||
    watermarkType !== initialWatermark ||
    scheduleKind !== initialScheduleKind ||
    dailyTime !== initialDailyTime ||
    intervalValue !== initialInterval.value ||
    intervalUnit !== initialInterval.unit ||
    shardSize !== initialShardSize ||
    concurrency !== initialConcurrency ||
    timeoutMs !== initialTimeoutMs ||
    retry !== initialRetry ||
    maxPages !== initialMaxPages ||
    maxRecords !== initialMaxRecords ||
    overlapDays !== initialOverlapDays ||
    retentionDays !== initialRetentionDays;

  const requestClose = () => {
    if (dirty && !window.confirm("放弃未保存的修改？")) return;
    onClose();
  };

  const closeRef = useRef(requestClose);
  closeRef.current = requestClose;
  const dialogRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const dialog = dialogRef.current;
    const focusables = () =>
      Array.from(
        dialog?.querySelectorAll<HTMLElement>(
          'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
        ) ?? [],
      ).filter((node) => node.getAttribute("aria-hidden") !== "true");
    const firstInput = dialog?.querySelector<HTMLElement>(
      "input:not([disabled]), select:not([disabled]), textarea:not([disabled])",
    );
    (firstInput ?? focusables()[0] ?? dialog)?.focus();

    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        closeRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = focusables();
      if (items.length === 0) {
        event.preventDefault();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement;
      if (event.shiftKey) {
        if (active === first || !dialog?.contains(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (active === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      if (previous && typeof previous.focus === "function") previous.focus();
    };
  }, []);

  const applySeed = (nextSeed: TaskSeed) => {
    const nextDataset = nextSeed.dataset ?? "kline.daily";
    setName(nextSeed.name ?? "");
    setDataset(nextDataset);
    setMethod(nextSeed.method ?? "bars.get");
    setParams(
      nextSeed.params !== undefined
        ? JSON.stringify(nextSeed.params ?? {}, null, 2)
        : (PARAM_SKELETONS[nextDataset] ?? PARAM_SKELETONS.klines ?? "{\n  \n}"),
    );
    setPort(String(nextSeed.port ?? 7709));
    setMode(nextSeed.mode ?? "incremental");
    setWatermarkType(nextSeed.watermark_type ?? "");
    const kind = nextSeed.schedule_kind ?? "manual";
    setScheduleKind(kind);
    setDailyTime(kind === "daily" ? (nextSeed.schedule_expr ?? "09:30") : "09:30");
    const interval = parseIntervalExpr(nextSeed.schedule_expr ?? "", kind);
    setIntervalValue(interval.value);
    setIntervalUnit(interval.unit);
    setShardSize(String(nextSeed.shard_size ?? 50));
    setConcurrency(String(nextSeed.concurrency ?? 1));
    setTimeoutMs(String(nextSeed.timeout_ms ?? 10000));
    setRetry(String(nextSeed.retry ?? 2));
    setMaxPages(nextSeed.max_pages != null ? String(nextSeed.max_pages) : "");
    setMaxRecords(nextSeed.max_records != null ? String(nextSeed.max_records) : "");
    setOverlapDays(String(nextSeed.overlap_days ?? 0));
    setRetentionDays(nextSeed.retention_days != null ? String(nextSeed.retention_days) : "");
    setErrors({});
    setFormError(null);
  };

  const validateFields = (): TaskInput | null => {
    const next: Record<string, string> = {};

    let parsedParams: unknown;
    try {
      parsedParams = params.trim() ? JSON.parse(params) : {};
    } catch (error) {
      next.params = `不是合法 JSON：${(error as Error).message}`;
    }
    if (parsedParams !== undefined && (!parsedParams || typeof parsedParams !== "object" || Array.isArray(parsedParams))) {
      next.params = "params 必须是 JSON 对象";
      parsedParams = undefined;
    }

    if (!name.trim()) next.name = "任务名必填";
    if (!dataset.trim()) next.dataset = "数据集必填";
    if (!method.trim()) next.method = "方法必填";
    else if (knownMethods && knownMethods.length > 0 && !knownMethods.includes(method.trim())) {
      next.method = "不在网关白名单里，运行时会 unknown method";
    }

    const portValue = readInt(port, 1, 65_535);
    if (typeof portValue === "string") next.port = portValue;
    const shard = readInt(shardSize, 1, 100_000);
    if (typeof shard === "string") next.shardSize = shard;
    const concurrencyValue = readInt(concurrency, 1, 8);
    if (typeof concurrencyValue === "string") next.concurrency = concurrencyValue;
    const timeout = readInt(timeoutMs, 100, 60_000);
    if (typeof timeout === "string") next.timeout = timeout;
    const retryValue = readInt(retry, 0, 10);
    if (typeof retryValue === "string") next.retry = retryValue;
    const overlap = readInt(overlapDays, 0, 365);
    if (typeof overlap === "string") next.overlap = overlap;

    const pages = readOptionalInt(maxPages, 1, 1_000_000);
    if (typeof pages === "string") next.maxPages = pages;
    const records = readOptionalInt(maxRecords, 1, 100_000_000);
    if (typeof records === "string") next.maxRecords = records;
    const retention = readOptionalInt(retentionDays, 1, 36_500);
    if (typeof retention === "string") next.retention = retention;

    let scheduleExpr: string | null = null;
    if (scheduleKind === "interval") {
      const interval = readInt(intervalValue, 1, 1_000_000);
      if (typeof interval === "string") next.schedule = `间隔：${interval}`;
      else scheduleExpr = intervalUnit === "s" ? String(interval) : `${interval}${intervalUnit}`;
    } else if (scheduleKind === "daily") {
      if (!/^\d{2}:\d{2}$/.test(dailyTime)) next.schedule = "需要 HH:MM 时间";
      else scheduleExpr = dailyTime;
    }

    setErrors(next);
    if (Object.keys(next).length > 0) {
      setFormError("有字段不合法，按提示改完再提交。");
      return null;
    }
    setFormError(null);
    return {
      name: name.trim(),
      port: portValue as number,
      dataset: dataset.trim(),
      method: method.trim(),
      params: parsedParams as Record<string, unknown>,
      mode,
      schedule_kind: scheduleKind,
      schedule_expr: scheduleExpr,
      shard_size: shard as number,
      concurrency: concurrencyValue as number,
      timeout_ms: timeout as number,
      retry: retryValue as number,
      watermark_type: watermarkType.trim() || null,
      overlap_days: overlap as number,
      max_pages: pages as number | null,
      max_records: records as number | null,
      retention_days: retention as number | null,
    };
  };

  const applyIssues = (issues: TaskValidationError[]): boolean => {
    const mapped = applyServerErrors(issues);
    setErrors(mapped.errors);
    setFormError(mapped.formError);
    return false;
  };

  const checkServer = async (input: TaskInput): Promise<boolean> => {
    try {
      const result = await validateTask(input);
      if (!result.ok) return applyIssues(result.errors);
      return true;
    } catch {
      // 预检端点不可用时，交给真正的新建/编辑请求兜底。
      return true;
    }
  };

  const goNext = async () => {
    if (step === 1) {
      const template = TASK_TEMPLATES.find((item) => item.id === selectedTemplate) ?? TASK_TEMPLATES[0];
      applySeed(template.seed);
      setStep(2);
      return;
    }
    const input = validateFields();
    if (!input) return;
    setBusy(true);
    try {
      if (!(await checkServer(input))) return;
      setStep(3);
    } finally {
      setBusy(false);
    }
  };

  const submit = async (runAfter: boolean) => {
    const input = validateFields();
    if (!input) return;
    setBusy(true);
    try {
      if (!(await checkServer(input))) return;
      await onSubmit(input, runAfter);
    } catch (error) {
      const message = errorText(error);
      const field = messageField(message);
      if (field) {
        const mapped = applyServerErrors([{ field, message }]);
        setErrors(mapped.errors);
        setFormError(mapped.formError);
      } else {
        setFormError(message);
      }
    } finally {
      setBusy(false);
    }
  };

  const shardCount = shards?.count ?? null;
  // The gateway answers one request per shard and gives up after 8 s, so the
  // per-shard cost is a hard failure boundary, not just a speed concern.
  const shardCodes = shards?.perShard ?? 0;
  const perShardMs = shardCodes * MS_PER_CODE;
  const shardOverDeadline = perShardMs > GATEWAY_DEADLINE_MS;
  const lanes = Math.max(1, Number(concurrency) || 1);
  const estimatedTotalMs =
    shardCount === null ? null : (perShardMs * shardCount) / lanes;
  const shardTone =
    shardOverDeadline || (shardCount !== null && shardCount > 500)
      ? "text-up"
      : "text-faint";
  const seconds = (ms: number) =>
    ms >= 10_000 ? `${Math.round(ms / 1000)}s` : `${(ms / 1000).toFixed(1)}s`;
  const unavailable = busy || pending;
  const title = task ? `编辑任务 #${task.id}` : `新建采集任务${step < 3 ? ` · ${step}/3` : " · 3/3 预览"}`;

  return (
    <div
      className="fixed inset-0 z-40 flex justify-end bg-black/50"
      onClick={requestClose}
      role="presentation"
    >
      <div
        ref={dialogRef}
        tabIndex={-1}
        className="flex h-full w-[520px] max-w-[94vw] flex-col border-l border-line bg-panel outline-none"
        onClick={(event) => event.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label={task ? `编辑任务 #${task.id}` : "新建采集任务"}
      >
        <header className="flex items-center gap-2 border-b border-line-soft px-4 py-2.5">
          <h2 className="text-[13px] font-semibold text-fg">{title}</h2>
          <span className="text-[11.5px] text-faint">
            {task ? "运行中的任务不可编辑" : step === 1 ? "选择起点" : step === 2 ? "填写并校验参数" : "确认后保存"}
          </span>
          <Button variant="ghost" size="sm" className="ml-auto" onClick={requestClose}>
            关闭
          </Button>
        </header>

        <div className="min-h-0 flex-1 space-y-4 overflow-auto px-4 py-3">
          <ErrorLine error={formError} />

          {!task && step === 1 && (
            <Section title="模板" hint="只提供已验证来源，不猜参数名">
              <div className="space-y-2">
                {TASK_TEMPLATES.map((template) => (
                  <button
                    key={template.id}
                    type="button"
                    aria-pressed={selectedTemplate === template.id}
                    onClick={() => setSelectedTemplate(template.id)}
                    className={`w-full rounded-[3px] border px-3 py-2 text-left transition-colors ${
                      selectedTemplate === template.id
                        ? "border-primary bg-primary/10"
                        : "border-line-soft hover:border-line"
                    }`}
                  >
                    <span className="block text-[12.5px] text-fg">{template.name}</span>
                    <span className="mt-0.5 block text-[11px] text-faint">{template.description}</span>
                  </button>
                ))}
                <p className="text-[11px] text-faint">
                  新闻任务可在任务页用「播种新闻任务」批量创建；从现有任务复制请用任务行的「复制」。
                </p>
              </div>
            </Section>
          )}

          {step === 2 && (
            <>
              <Section title="基本" hint="任务怎么被认出来、抓什么">
                <div className="grid grid-cols-4 gap-3">
                  <Field label="任务名" span="half" error={errors.name}>
                    <Input
                      value={name}
                      onChange={(event) => setName(event.target.value)}
                      placeholder="日线全市场"
                    />
                  </Field>
                  <Field label="数据集" span="quarter" error={errors.dataset} hint="写入哪张表">
                    <Input
                      list="collect-datasets"
                      value={dataset}
                      onChange={(event) => setDataset(event.target.value)}
                      placeholder="kline.daily"
                    />
                    <datalist id="collect-datasets">
                      {TASK_DATASETS.map((item) => (
                        <option key={item.value} value={item.value}>
                          {item.label}
                        </option>
                      ))}
                    </datalist>
                  </Field>
                  <Field
                    label="方法"
                    span="quarter"
                    error={errors.method}
                    hint={
                      knownMethods
                        ? `白名单 ${knownMethods.length} 个，输入可过滤`
                        : "读取白名单中…"
                    }
                  >
                    <Input
                      list="collect-methods"
                      value={method}
                      onChange={(event) => setMethod(event.target.value)}
                      placeholder="bars.get"
                    />
                    <datalist id="collect-methods">
                      {methodSuggestions.map((item) => (
                        <option key={item} value={item} />
                      ))}
                    </datalist>
                  </Field>
                </div>
              </Section>

              <Section title="请求参数" hint="按方法签名填，数组才会被分片">
                <div className="space-y-2">
                  <div className="flex items-center gap-2">
                    <Label className="mb-0">params（JSON）</Label>
                    {skeleton && (
                      <Button
                        variant="ghost"
                        size="sm"
                        className="ml-auto"
                        onClick={() => setParams(skeleton)}
                      >
                        填充骨架
                      </Button>
                    )}
                  </div>
                  <Textarea
                    rows={5}
                    value={params}
                    onChange={(event) => setParams(event.target.value)}
                    className="w-full"
                    spellCheck={false}
                    aria-label="params JSON"
                    aria-invalid={Boolean(errors.params)}
                  />
                  {errors.params && <p className="text-[11px] text-up">{errors.params}</p>}
                  <p className="text-[11px] text-faint">{paramHint}</p>
                  {shards && (
                    <div className="space-y-0.5">
                      <p className={`font-mono text-[11.5px] ${shardTone}`}>
                        {shards.codes === 0
                          ? "1 个分片（整体请求）"
                          : `${shards.codes} 个代码 ÷ 分片 ${shardSize || "?"} → ${shards.count} 个分片`}
                        {shardCount !== null && shardCount > 500 && "，请求数偏多"}
                      </p>
                      {shards.codes > 0 && (
                        <p className={`font-mono text-[11.5px] ${shardTone}`}>
                          每片约 {seconds(perShardMs)}（网关上限 8s）
                          {estimatedTotalMs !== null &&
                            `，并发 ${lanes} → 全程约 ${seconds(estimatedTotalMs)}`}
                        </p>
                      )}
                      {shardOverDeadline && (
                        <p className="text-[11px] text-up">
                          每片预计超过网关 8 秒期限，分片会被判超时；请把分片大小降到{" "}
                          {Math.floor(GATEWAY_DEADLINE_MS / MS_PER_CODE)} 以内
                        </p>
                      )}
                    </div>
                  )}
                </div>
              </Section>

              <Section title="调度" hint="手动/间隔/每日三态">
                <div className="grid grid-cols-4 gap-3">
                  <Field label="调度方式" span="quarter" error={errors.schedule}>
                    <Select
                      value={scheduleKind}
                      onChange={(event) => setScheduleKind(event.target.value)}
                      className="w-full"
                    >
                      <option value="manual">手动</option>
                      <option value="interval">间隔</option>
                      <option value="daily">每日</option>
                    </Select>
                  </Field>
                  {scheduleKind === "interval" ? (
                    <>
                      <Field label="间隔" span="quarter" error={errors.schedule}>
                        <div className="flex gap-1.5">
                          <Input
                            value={intervalValue}
                            onChange={(event) => setIntervalValue(event.target.value)}
                            className="min-w-0 flex-1"
                            inputMode="numeric"
                          />
                          <Select
                            value={intervalUnit}
                            onChange={(event) => setIntervalUnit(event.target.value as IntervalUnit)}
                            className="w-16 shrink-0"
                            aria-label="间隔单位"
                          >
                            <option value="s">秒</option>
                            <option value="m">分</option>
                            <option value="h">时</option>
                            <option value="d">天</option>
                          </Select>
                        </div>
                      </Field>
                      <Field label="含义" span="half">
                        <p className="pt-2 text-[12px] text-muted">
                          {describeInterval(intervalValue, intervalUnit)}
                        </p>
                      </Field>
                    </>
                  ) : scheduleKind === "daily" ? (
                    <>
                      <Field label="每天时刻" span="quarter" error={errors.schedule} hint="Asia/Shanghai">
                        <Input
                          type="time"
                          value={dailyTime}
                          onChange={(event) => setDailyTime(event.target.value)}
                        />
                      </Field>
                      <Field label="含义" span="half">
                        <p className="pt-2 text-[12px] text-muted">每天 {dailyTime || "—"} 运行一次</p>
                      </Field>
                    </>
                  ) : (
                    <Field label="含义" span="half">
                      <p className="pt-2 text-[12px] text-muted">不自动运行，只能手动触发</p>
                    </Field>
                  )}
                </div>
              </Section>

              <Section title="执行" hint="分片与并发决定请求量">
                <div className="grid grid-cols-4 gap-3">
                  <Field label="端口" span="quarter" error={errors.port} hint="7709 为主站行情端口">
                    <Input
                      value={port}
                      onChange={(event) => setPort(event.target.value)}
                      inputMode="numeric"
                    />
                  </Field>
                  <Field label="模式" span="quarter" error={errors.mode}>
                    <Select
                      value={mode}
                      onChange={(event) => setMode(event.target.value)}
                      className="w-full"
                    >
                      <option value="incremental">增量</option>
                      <option value="full">全量</option>
                      <option value="backfill">回补</option>
                      <option value="refresh">刷新</option>
                    </Select>
                  </Field>
                  <Field label="水位字段" span="quarter" hint="设置后才会推进水位">
                    <Input
                      value={watermarkType}
                      onChange={(event) => setWatermarkType(event.target.value)}
                      placeholder="trade_date"
                    />
                  </Field>
                  <Field
                    label="分片大小"
                    span="quarter"
                    error={errors.shardSize}
                    hint="每个分片的代码数"
                  >
                    <Input
                      value={shardSize}
                      onChange={(event) => setShardSize(event.target.value)}
                      inputMode="numeric"
                    />
                  </Field>
                  <Field
                    label="并发"
                    span="quarter"
                    error={errors.concurrency}
                    hint="1–8，不可超过控制台连接数"
                  >
                    <Input
                      value={concurrency}
                      onChange={(event) => setConcurrency(event.target.value)}
                      inputMode="numeric"
                    />
                  </Field>
                  <Field label="超时 ms" span="quarter" error={errors.timeout} hint="100–60000">
                    <Input
                      value={timeoutMs}
                      onChange={(event) => setTimeoutMs(event.target.value)}
                      inputMode="numeric"
                    />
                  </Field>
                  <Field label="重试" span="quarter" error={errors.retry} hint="0–10">
                    <Input
                      value={retry}
                      onChange={(event) => setRetry(event.target.value)}
                      inputMode="numeric"
                    />
                  </Field>
                  <Field
                    label="最大页数"
                    span="quarter"
                    error={errors.maxPages}
                    hint={isNews ? "空 = 默认 20 页" : "空 = 单页；仅 params.page 分页时生效"}
                  >
                    <Input
                      value={maxPages}
                      onChange={(event) => setMaxPages(event.target.value)}
                      placeholder={isNews ? "默认" : "单页"}
                      inputMode="numeric"
                    />
                  </Field>
                  <Field label="最大记录" span="quarter" error={errors.maxRecords} hint="空 = 不限">
                    <Input
                      value={maxRecords}
                      onChange={(event) => setMaxRecords(event.target.value)}
                      placeholder="不限"
                      inputMode="numeric"
                    />
                  </Field>
                </div>
              </Section>

              <Section title="水位与保留" hint="不影响单次运行，影响下一次和清理">
                <div className="grid grid-cols-4 gap-3">
                  <Field label="重叠天数" span="quarter" error={errors.overlap} hint="0–365">
                    <Input
                      value={overlapDays}
                      onChange={(event) => setOverlapDays(event.target.value)}
                      inputMode="numeric"
                    />
                  </Field>
                  <Field
                    label="保留天数"
                    span="half"
                    error={errors.retention}
                    hint="空 = 沿用全局策略；填写后清理该任务写入且超期的数据（自选逐笔仍受保护）"
                  >
                    <Input
                      value={retentionDays}
                      onChange={(event) => setRetentionDays(event.target.value)}
                      inputMode="numeric"
                    />
                  </Field>
                </div>
              </Section>
            </>
          )}

          {!task && step === 3 && (
            <>
              <Section title="确认任务" hint="保存前最后检查一次">
                <div className="space-y-1.5 rounded-[3px] border border-line-soft bg-raised/40 px-3 py-2 text-[12px]">
                  <PreviewRow label="名称" value={name.trim() || "—"} />
                  <PreviewRow label="数据集 / 方法" value={`${dataset.trim() || "—"} / ${method.trim() || "—"}`} />
                  <PreviewRow label="端口" value={port} />
                  <PreviewRow
                    label="调度"
                    value={
                      scheduleKind === "manual"
                        ? "手动"
                        : scheduleKind === "daily"
                          ? `每日 ${dailyTime}（Asia/Shanghai）`
                          : `间隔 ${intervalValue}${intervalUnit}`
                    }
                  />
                  <PreviewRow label="模式" value={mode} />
                  <PreviewRow
                    label="分片"
                    value={shards ? (shards.codes === 0 ? "1 个分片（整体请求）" : `${shards.codes} 个代码 → ${shards.count} 个分片，并发 ${lanes}`) : "params 解析失败"}
                  />
                  <PreviewRow
                    label="预计耗时"
                    value={
                      shardCount === null
                        ? "—"
                        : `每片约 ${seconds(perShardMs)}${estimatedTotalMs !== null ? `，全程约 ${seconds(estimatedTotalMs)}` : ""}`
                    }
                  />
                  <PreviewRow label="水位字段" value={watermarkType.trim() || "不推进"} />
                </div>
                {shardOverDeadline && (
                  <p className="text-[11px] text-up">
                    每片预计超过网关 8 秒期限；建议把分片大小降到{" "}
                    {Math.floor(GATEWAY_DEADLINE_MS / MS_PER_CODE)} 以内。
                  </p>
                )}
                <p className="text-[11px] text-faint">
                  保存后默认启用；也可以选“保存并运行”立即试跑一次。
                </p>
              </Section>
            </>
          )}
        </div>

        <footer className="flex items-center gap-2 border-t border-line-soft px-4 py-2.5">
          <span className="text-[11px] text-faint">
            {shardCount !== null && shardCount > 1 ? `${shardCount} 个分片` : "单分片"}
          </span>
          {task ? (
            <>
              <Button variant="ghost" size="sm" className="ml-auto" onClick={requestClose}>
                取消
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={unavailable}
                onClick={() => void submit(false)}
              >
                保存修改
              </Button>
            </>
          ) : step === 1 ? (
            <>
              <Button variant="ghost" size="sm" className="ml-auto" onClick={requestClose}>
                取消
              </Button>
              <Button size="sm" disabled={unavailable} onClick={() => void goNext()}>
                下一步
              </Button>
            </>
          ) : step === 2 ? (
            <>
              {seeded ? (
                <span className="ml-auto" />
              ) : (
                <Button
                  variant="ghost"
                  size="sm"
                  className="ml-auto"
                  onClick={() => setStep(1)}
                >
                  上一步
                </Button>
              )}
              <Button size="sm" disabled={unavailable} onClick={() => void goNext()}>
                下一步
              </Button>
            </>
          ) : (
            <>
              <Button
                variant="ghost"
                size="sm"
                className="ml-auto"
                onClick={() => setStep(2)}
              >
                上一步
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={unavailable}
                onClick={() => void submit(false)}
              >
                仅创建
              </Button>
              <Button size="sm" disabled={unavailable} onClick={() => void submit(true)}>
                创建并运行
              </Button>
            </>
          )}
        </footer>
      </div>
    </div>
  );
}

function PreviewRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-baseline justify-between gap-3">
      <span className="shrink-0 text-[11px] text-faint">{label}</span>
      <span className="text-right font-mono text-[11.5px] break-all text-fg">{value}</span>
    </div>
  );
}

function Section({
  title,
  hint,
  children,
}: {
  title: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <section className="space-y-2 border-t border-line-soft pt-3 first:border-t-0 first:pt-0">
      <div className="flex items-baseline gap-2">
        <h3 className="text-[12px] font-medium text-fg">{title}</h3>
        {hint && <span className="text-[11px] text-faint">{hint}</span>}
      </div>
      {children}
    </section>
  );
}

function Field({
  label,
  span = "quarter",
  error,
  hint,
  children,
}: {
  label: string;
  span?: keyof typeof SPAN;
  error?: string;
  hint?: React.ReactNode;
  children: React.ReactNode;
}) {
  const id = useId();
  const errorId = `${id}-error`;
  const hintId = `${id}-hint`;
  const bound =
    isValidElement(children) && typeof children.type !== "string"
      ? cloneElement(children as React.ReactElement<Record<string, unknown>>, {
          id,
          "aria-invalid": error ? true : undefined,
          "aria-describedby": error ? errorId : hint ? hintId : undefined,
        })
      : children;
  return (
    <div className={SPAN[span]}>
      <Label htmlFor={id}>{label}</Label>
      {bound}
      {error ? (
        <p id={errorId} className="mt-1 text-[11px] text-up">
          {error}
        </p>
      ) : hint ? (
        <p id={hintId} className="mt-1 text-[11px] text-faint">
          {hint}
        </p>
      ) : null}
    </div>
  );
}
