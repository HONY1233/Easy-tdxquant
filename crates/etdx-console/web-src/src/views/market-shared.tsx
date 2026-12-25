// 市场雷达共享展示工具与限流状态条。
import { Badge } from "@/components/ui/badge";
import { cn } from "@/components/ui/utils";
import { formatCn, formatDateTime } from "@/lib/format";
import type { MarketScalar, MarketStatus } from "@/api/market";

export function scalarText(value: MarketScalar | undefined): string {
  if (value === null || value === undefined || value === "") return "—";
  return String(value);
}

export function scalarNumber(value: MarketScalar | undefined): number | null {
  if (value === null || value === undefined || value === "") return null;
  const parsed = typeof value === "number" ? value : Number(value);
  return Number.isFinite(parsed) ? parsed : null;
}

export function fixed2(value: MarketScalar | undefined): string {
  const number = scalarNumber(value);
  return number === null ? "—" : number.toFixed(2);
}

export function percent(value: MarketScalar | undefined): string {
  const number = scalarNumber(value);
  if (number === null) return scalarText(value);
  return `${number > 0 ? "+" : ""}${number.toFixed(2)}%`;
}

export function amount(value: MarketScalar | undefined): string {
  const number = scalarNumber(value);
  return number === null ? scalarText(value) : formatCn(number);
}

export function changeTone(value: MarketScalar | undefined): string {
  const number =
    scalarNumber(value) ??
    (typeof value === "string" ? Number(value.replace(/%$/, "").trim()) : null);
  if (number === null || !Number.isFinite(number) || number === 0) return "text-muted";
  return number > 0 ? "text-up" : "text-down";
}

export function clockText(value: MarketScalar | undefined): string {
  const text = scalarText(value);
  if (text === "—") return text;
  const digits = text.replace(/\D/g, "");
  if (digits.length === 6) return `${digits.slice(0, 2)}:${digits.slice(2, 4)}:${digits.slice(4, 6)}`;
  return text;
}

export function formatUnix(seconds: number | null): string {
  if (!seconds) return "—";
  return formatDateTime(new Date(seconds * 1000).toISOString());
}

export function tagText(tag: Record<string, unknown>): string {
  const preferred = ["market_topic", "concept", "industry", "reason", "title"];
  const parts: string[] = [];
  for (const key of preferred) {
    const value = tag[key];
    if (typeof value === "string" && value.trim()) parts.push(value.trim());
  }
  if (parts.length === 0) {
    for (const value of Object.values(tag)) {
      if (typeof value === "string" && value.trim()) parts.push(value.trim());
      else if (typeof value === "number") parts.push(String(value));
    }
  }
  return Array.from(new Set(parts)).join(" · ") || "—";
}

export type AutoRefreshMs = 0 | 60_000 | 180_000;

export const AUTO_REFRESH_OPTIONS: readonly { value: AutoRefreshMs; label: string }[] = [
  { value: 0, label: "关闭" },
  { value: 60_000, label: "60 秒" },
  { value: 180_000, label: "180 秒" },
];

export const UP_DOWN_LABELS: Record<string, string> = {
  rise_num: "上涨",
  fall_num: "下跌",
  flat_num: "平盘",
  limit_up_num: "涨停",
  limit_down_num: "跌停",
};

const UPSTREAM_LABELS: Record<string, string> = {
  cls: "财联社",
  cls_api: "财联社 api3",
  eastmoney: "东方财富 push2ex",
  eastmoney_delay: "东方财富 push2delay",
  eastmoney_push2: "东方财富 push2",
  eastmoney_his: "东方财富 push2his",
  ths: "同花顺",
  kph_realtime: "开盘啦实时",
  kph_history: "开盘啦历史",
  levizhang: "问财 Cookie",
  wencai: "问财",
};

function upstreamLabel(upstream: string): string {
  return UPSTREAM_LABELS[upstream] ?? upstream;
}

export function StatusPanel({ status }: { status: MarketStatus | undefined }) {
  const upstreamCooldowns = status?.upstream_cooldowns ?? [];
  const hasDetailedCooldown =
    status !== undefined &&
    (status.global_cooldown_remaining_ms !== undefined || status.upstream_cooldowns !== undefined);
  const globalCooldownMs = !status
    ? 0
    : typeof status.global_cooldown_remaining_ms === "number"
      ? status.global_cooldown_remaining_ms
      : hasDetailedCooldown
        ? 0
        : status.cooldown_remaining_ms;
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[11.5px] text-muted">
      <Badge
        tone={
          status && globalCooldownMs > 0
            ? "err"
            : status && (upstreamCooldowns.length > 0 || status.last_error)
              ? "warn"
              : "ok"
        }
      >
        {!status
          ? "读取中"
          : globalCooldownMs > 0
            ? `全源冷却 ${Math.ceil(globalCooldownMs / 1000)}s`
            : upstreamCooldowns.length > 0
              ? `部分来源冷却 ${upstreamCooldowns.length}`
              : status.last_error
                ? "最近有错误"
                : "正常"}
      </Badge>
      {status && (
        <>
          <span>间隔 {status.min_interval_ms} ms</span>
          <span>抖动 {status.jitter_percent}%</span>
          <span>重试 {status.max_retries} 次</span>
          <span>冷却 {Math.round(status.cooldown_ms / 1000)}s</span>
          <span>成功 {status.completed_requests} 次</span>
          <span>重试 {status.retries} 次</span>
          {status.last_success_at && <span>最近成功 {formatUnix(status.last_success_at)}</span>}
          <span>
            缓存 {status.cache_entries} 条 · 命中 {status.cache_hits} · 未命中 {status.cache_misses} · 合并 {status.cache_coalesced}
          </span>
          {upstreamCooldowns.length > 0 && (
            <span>
              来源冷却：
              {upstreamCooldowns
                .map(
                  (item) =>
                    `${upstreamLabel(item.upstream)} ${Math.ceil(item.remaining_ms / 1000)}s`,
                )
                .join("、")}
            </span>
          )}
          {status.last_error && (
            <span className="text-up">
              最近错误：{status.last_error}
              {status.last_error_at ? `（${formatUnix(status.last_error_at)}）` : ""}
            </span>
          )}
        </>
      )}
    </div>
  );
}

export function formatSeconds(value: MarketScalar | undefined): string {
  const number = scalarNumber(value);
  if (number === null || number < 0) return scalarText(value);
  const total = Math.floor(number);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  return `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

export function plainValue(value: unknown): string {
  if (value === null || value === undefined || value === "") return "—";
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  if (Array.isArray(value)) {
    return value.map(plainValue).filter((item) => item !== "—").join(" / ") || "—";
  }
  return JSON.stringify(value);
}

export function Metric({ label, value, tone }: { label: string; value: string; tone?: string }) {
  return (
    <div className="min-w-0 rounded-[4px] border border-line bg-bg/40 px-3.5 py-3">
      <p className="text-[10.5px] tracking-[0.02em] text-faint">{label}</p>
      <p className={cn("mt-1.5 font-mono text-[20px] leading-tight text-fg tabular-nums", tone)}>
        {value}
      </p>
    </div>
  );
}
