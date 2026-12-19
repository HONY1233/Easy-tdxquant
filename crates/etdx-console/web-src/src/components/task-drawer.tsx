import { useEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input, Label, Select, Textarea } from "@/components/ui/input";
import { ErrorLine } from "@/components/panel";
import { DATASETS } from "@/lib/datasets";
import { useMethods, type TaskInput } from "@/api/collect";
import type { Task } from "@/lib/types";

// 采集任务抽屉：新建与编辑共用，从右侧滑出，左侧任务表保持可见。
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

/** 骨架只登记已核对过 gateway 签名的形态，不猜参数名。 */
const PARAM_SKELETONS: Record<string, string> = {
  klines: '{\n  "code": ["sz000001"],\n  "period": "day",\n  "count": 200\n}',
};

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

export function TaskDrawer({
  task,
  pending,
  onClose,
  onSubmit,
}: {
  task: Task | null;
  pending: boolean;
  onClose: () => void;
  onSubmit: (input: TaskInput, runAfter: boolean) => void;
}) {
  const methods = useMethods();
  const initialParamsText = task
    ? JSON.stringify(task.params ?? {}, null, 2)
    : (PARAM_SKELETONS.klines ?? "{\n  \n}");

  const [name, setName] = useState(task?.name ?? "");
  const [dataset, setDataset] = useState(task?.dataset ?? "klines");
  const [method, setMethod] = useState(task?.method ?? "bars.get");
  const [params, setParams] = useState(initialParamsText);
  const [mode, setMode] = useState<string>(task?.mode ?? "incremental");
  const [watermarkType, setWatermarkType] = useState(task?.watermark_type ?? "");
  const [scheduleKind, setScheduleKind] = useState<string>(task?.schedule_kind ?? "manual");
  const [dailyTime, setDailyTime] = useState(
    task?.schedule_kind === "daily" ? (task.schedule_expr ?? "09:30") : "09:30",
  );
  const initialInterval = parseIntervalExpr(
    task?.schedule_expr ?? "",
    task?.schedule_kind ?? "manual",
  );
  const [intervalValue, setIntervalValue] = useState(initialInterval.value);
  const [intervalUnit, setIntervalUnit] = useState<IntervalUnit>(initialInterval.unit);
  const [shardSize, setShardSize] = useState(String(task?.shard_size ?? 50));
  const [concurrency, setConcurrency] = useState(String(task?.concurrency ?? 1));
  const [timeoutMs, setTimeoutMs] = useState(String(task?.timeout_ms ?? 10000));
  const [retry, setRetry] = useState(String(task?.retry ?? 2));
  const [maxPages, setMaxPages] = useState(task?.max_pages ? String(task.max_pages) : "");
  const [maxRecords, setMaxRecords] = useState(task?.max_records ? String(task.max_records) : "");
  const [overlapDays, setOverlapDays] = useState(String(task?.overlap_days ?? 0));
  const [retentionDays, setRetentionDays] = useState(
    task?.retention_days ? String(task.retention_days) : "",
  );
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [formError, setFormError] = useState<string | null>(null);

  const shards = useMemo(() => estimateShards(params, shardSize), [params, shardSize]);
  const knownMethods = methods.data?.methods;
  const skeleton = PARAM_SKELETONS[dataset.trim()];

  const requestClose = () => {
    const dirty = name.trim() !== (task?.name ?? "") || params !== initialParamsText;
    if (dirty && !window.confirm("放弃未保存的修改？")) return;
    onClose();
  };

  const closeRef = useRef(requestClose);
  closeRef.current = requestClose;
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") closeRef.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const submit = (runAfter: boolean) => {
    const next: Record<string, string> = {};

    let parsedParams: unknown;
    try {
      parsedParams = params.trim() ? JSON.parse(params) : {};
    } catch (error) {
      setErrors({ params: `不是合法 JSON：${(error as Error).message}` });
      setFormError(null);
      return;
    }
    if (!parsedParams || typeof parsedParams !== "object" || Array.isArray(parsedParams)) {
      setErrors({ params: "params 必须是 JSON 对象" });
      return;
    }

    if (!name.trim()) next.name = "任务名必填";
    if (!dataset.trim()) next.dataset = "数据集必填";
    if (!method.trim()) next.method = "方法必填";
    else if (knownMethods && knownMethods.length > 0 && !knownMethods.includes(method.trim())) {
      next.method = "不在网关白名单里，运行时会 unknown method";
    }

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
      return;
    }
    setFormError(null);
    onSubmit(
      {
        name: name.trim(),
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
      },
      runAfter,
    );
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

  return (
    <div
      className="fixed inset-0 z-40 flex justify-end bg-black/50"
      onClick={requestClose}
      role="presentation"
    >
      <div
        className="flex h-full w-[520px] max-w-[94vw] flex-col border-l border-line bg-panel"
        onClick={(event) => event.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label={task ? `编辑任务 #${task.id}` : "新建采集任务"}
      >
        <header className="flex items-center gap-2 border-b border-line-soft px-4 py-2.5">
          <h2 className="text-[13px] font-semibold text-fg">
            {task ? `编辑任务 #${task.id}` : "新建采集任务"}
          </h2>
          <span className="text-[11.5px] text-faint">
            {task ? "运行中的任务不可编辑" : "填完即可创建并试跑"}
          </span>
          <Button variant="ghost" size="sm" className="ml-auto" onClick={requestClose}>
            关闭
          </Button>
        </header>

        <div className="min-h-0 flex-1 space-y-4 overflow-auto px-4 py-3">
          <ErrorLine error={formError} />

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
                  placeholder="klines"
                />
                <datalist id="collect-datasets">
                  {DATASETS.filter((item) => item.kind !== "payloads").map((item) => (
                    <option key={item.kind} value={item.kind}>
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
                  {(knownMethods ?? []).map((item) => (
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
              />
              {errors.params && <p className="text-[11px] text-up">{errors.params}</p>}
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
              <Field label="调度方式" span="quarter">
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
              <Field label="模式" span="quarter">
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
              <Field label="水位字段" span="quarter" hint="增量依据">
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
              <Field label="最大页数" span="quarter" error={errors.maxPages} hint="空 = 不限">
                <Input
                  value={maxPages}
                  onChange={(event) => setMaxPages(event.target.value)}
                  placeholder="不限"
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
              <Field label="保留天数" span="quarter" error={errors.retention} hint="空 = 沿用全局">
                <Input
                  value={retentionDays}
                  onChange={(event) => setRetentionDays(event.target.value)}
                  inputMode="numeric"
                />
              </Field>
            </div>
          </Section>
        </div>

        <footer className="flex items-center gap-2 border-t border-line-soft px-4 py-2.5">
          <span className="text-[11px] text-faint">
            {shardCount !== null && shardCount > 1 ? `${shardCount} 个分片` : "单分片"}
          </span>
          <Button variant="ghost" size="sm" className="ml-auto" onClick={requestClose}>
            取消
          </Button>
          <Button variant="outline" size="sm" disabled={pending} onClick={() => submit(false)}>
            {task ? "保存修改" : "仅创建"}
          </Button>
          {!task && (
            <Button size="sm" disabled={pending} onClick={() => submit(true)}>
              创建并运行
            </Button>
          )}
        </footer>
      </div>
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
  return (
    <div className={SPAN[span]}>
      <Label>{label}</Label>
      {children}
      {error ? (
        <p className="mt-1 text-[11px] text-up">{error}</p>
      ) : hint ? (
        <p className="mt-1 text-[11px] text-faint">{hint}</p>
      ) : null}
    </div>
  );
}
