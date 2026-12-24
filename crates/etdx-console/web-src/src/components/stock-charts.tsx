import { useState } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Skeleton } from "@/components/ui/badge";
import { useLocalKlines, useLocalMinutes, type LocalKline } from "@/api/stock-workbench";

const CHART_W = 640;
const CHART_H = 200;
const PAD_X = 10;
const PAD_TOP = 12;
const PAD_BOTTOM = 22;

function valueRange(values: number[], padRatio = 0.06): { min: number; max: number } {
  if (values.length === 0) return { min: 0, max: 1 };
  let min = Math.min(...values);
  let max = Math.max(...values);
  if (min === max) {
    min -= 1;
    max += 1;
  }
  const pad = (max - min) * padRatio;
  return { min: min - pad, max: max + pad };
}

function yOf(value: number, range: { min: number; max: number }): number {
  const usable = CHART_H - PAD_TOP - PAD_BOTTOM;
  const ratio = (value - range.min) / (range.max - range.min);
  return PAD_TOP + (1 - ratio) * usable;
}

function KlineSvg({ rows, ariaLabel }: { rows: LocalKline[]; ariaLabel: string }) {
  const draws = rows.filter(
    (row) =>
      row.open !== null &&
      row.high !== null &&
      row.low !== null &&
      row.close !== null,
  );
  const range = valueRange(draws.flatMap((row) => [row.low ?? 0, row.high ?? 0]));
  const usableW = CHART_W - PAD_X * 2;
  const step = usableW / Math.max(draws.length, 1);
  const bodyW = Math.max(2, Math.min(9, step * 0.62));

  return (
    <svg
      role="img"
      aria-label={ariaLabel}
      viewBox={`0 0 ${CHART_W} ${CHART_H}`}
      className="h-auto w-full"
    >
      {[0, 0.5, 1].map((ratio) => {
        const y = PAD_TOP + ratio * (CHART_H - PAD_TOP - PAD_BOTTOM);
        const value = range.max - ratio * (range.max - range.min);
        return (
          <g key={ratio}>
            <line
              x1={PAD_X}
              x2={CHART_W - PAD_X}
              y1={y}
              y2={y}
              stroke="var(--color-line)"
              strokeWidth="1"
            />
            <text
              x={PAD_X}
              y={y - 3}
              fontSize="9"
              fill="var(--color-faint)"
              fontFamily="var(--font-mono)"
            >
              {value.toFixed(2)}
            </text>
          </g>
        );
      })}
      {draws.map((row, index) => {
        const x = PAD_X + step * index + step / 2;
        const open = row.open as number;
        const high = row.high as number;
        const low = row.low as number;
        const close = row.close as number;
        const up = close >= open;
        const color = up ? "var(--color-up)" : "var(--color-down)";
        const bodyTop = yOf(Math.max(open, close), range);
        const bodyBottom = yOf(Math.min(open, close), range);
        const bodyHeight = Math.max(1, bodyBottom - bodyTop);
        return (
          <g key={`${row.trade_date}-${row.source}`}>
            <line
              x1={x}
              x2={x}
              y1={yOf(high, range)}
              y2={yOf(low, range)}
              stroke={color}
              strokeWidth="1"
            />
            <rect
              x={x - bodyW / 2}
              y={bodyTop}
              width={bodyW}
              height={bodyHeight}
              fill={color}
            />
          </g>
        );
      })}
      <text
        x={PAD_X}
        y={CHART_H - 5}
        fontSize="9"
        fill="var(--color-faint)"
        fontFamily="var(--font-mono)"
      >
        {draws[0]?.trade_date ?? ""}
      </text>
      <text
        x={CHART_W - PAD_X}
        y={CHART_H - 5}
        textAnchor="end"
        fontSize="9"
        fill="var(--color-faint)"
        fontFamily="var(--font-mono)"
      >
        {draws.at(-1)?.trade_date ?? ""}
      </text>
    </svg>
  );
}

function MinuteSvg({
  rows,
}: {
  rows: { minute: string | number; price: number | null; avg_price: number | null }[];
}) {
  const points = rows.filter((row) => row.price !== null);
  const range = valueRange(
    points.flatMap((row) => [row.price ?? 0, row.avg_price ?? row.price ?? 0]),
  );
  const usableW = CHART_W - PAD_X * 2;
  const xAt = (index: number) =>
    PAD_X + (points.length <= 1 ? usableW / 2 : (index / (points.length - 1)) * usableW);
  const pathOf = (getter: (row: (typeof points)[number]) => number | null) =>
    points
      .map((row, index) => {
        const value = getter(row);
        if (value === null || value === undefined) return null;
        return `${index === 0 ? "M" : "L"}${xAt(index).toFixed(1)},${yOf(value, range).toFixed(1)}`;
      })
      .filter((part): part is string => Boolean(part))
      .join(" ");

  return (
    <svg
      role="img"
      aria-label="分时价格图"
      viewBox={`0 0 ${CHART_W} ${CHART_H}`}
      className="h-auto w-full"
    >
      {[0, 0.5, 1].map((ratio) => {
        const y = PAD_TOP + ratio * (CHART_H - PAD_TOP - PAD_BOTTOM);
        const value = range.max - ratio * (range.max - range.min);
        return (
          <g key={ratio}>
            <line
              x1={PAD_X}
              x2={CHART_W - PAD_X}
              y1={y}
              y2={y}
              stroke="var(--color-line)"
              strokeWidth="1"
            />
            <text
              x={PAD_X}
              y={y - 3}
              fontSize="9"
              fill="var(--color-faint)"
              fontFamily="var(--font-mono)"
            >
              {value.toFixed(2)}
            </text>
          </g>
        );
      })}
      <path d={pathOf((row) => row.avg_price)} fill="none" stroke="var(--color-faint)" strokeWidth="1" strokeDasharray="3 3" />
      <path d={pathOf((row) => row.price)} fill="none" stroke="var(--color-primary)" strokeWidth="1.5" />
      <text
        x={PAD_X}
        y={CHART_H - 5}
        fontSize="9"
        fill="var(--color-faint)"
        fontFamily="var(--font-mono)"
      >
        {String(points[0]?.minute ?? "")}
      </text>
      <text
        x={CHART_W - PAD_X}
        y={CHART_H - 5}
        textAnchor="end"
        fontSize="9"
        fill="var(--color-faint)"
        fontFamily="var(--font-mono)"
      >
        {String(points.at(-1)?.minute ?? "")}
      </text>
    </svg>
  );
}

const KLINE_PERIODS = [
  { key: "day", label: "日" },
  { key: "week", label: "周" },
  { key: "month", label: "月" },
] as const;

type KlinePeriod = (typeof KLINE_PERIODS)[number]["key"];

export function StockCharts({ code, name }: { code: string; name?: string | null }) {
  const [period, setPeriod] = useState<KlinePeriod>("day");
  const klines = useLocalKlines(code, 60, period);
  const minutes = useLocalMinutes(code);

  const periodLabel = KLINE_PERIODS.find((item) => item.key === period)?.label ?? "日";
  const klineRows = klines.data ?? [];
  const minuteRows = minutes.data?.rows ?? [];

  return (
    <div className="grid gap-4 xl:grid-cols-2">
      <Panel
        title="K 线"
        hint={`本地归档 · 不复权原始 OHLC · 最多 60 根 · ${periodLabel}线`}
        actions={
          <div className="flex items-center gap-1" role="group" aria-label="K 线周期">
            {KLINE_PERIODS.map((item) => (
              <button
                key={item.key}
                type="button"
                aria-pressed={period === item.key}
                onClick={() => setPeriod(item.key)}
                className={
                  "rounded-[2px] border px-2 py-1 text-[10.5px] transition-colors " +
                  (period === item.key
                    ? "border-primary/50 bg-primary/10 text-primary"
                    : "border-line text-muted hover:bg-raised hover:text-fg")
                }
              >
                {item.label}
              </button>
            ))}
          </div>
        }
      >
        <ErrorLine error={klines.isError ? klines.error : null} />
        {klines.isLoading && <Skeleton className="h-44 w-full" />}
        {!klines.isLoading && klineRows.length === 0 && (
          <EmptyState
            title={`本地尚无${periodLabel} K 线`}
            hint="去「采集」运行对应周期行情任务后再查看；这里不会自动触网补数。"
          />
        )}
        {!klines.isLoading && klineRows.length > 0 && (
          <>
            <KlineSvg rows={klineRows} ariaLabel={`${periodLabel} K 线图`} />
            <p className="mt-1 text-[10.5px] text-faint">
              {name ?? code} · 来源 {klines.data?.at(-1)?.source ?? "—"} · 最近交易日{" "}
              {klines.data?.at(-1)?.trade_date ?? "—"}
            </p>
          </>
        )}
      </Panel>

      <Panel
        title="分时"
        hint="本地最新交易日分时 · 虚线为均价"
        actions={
          <span className="font-mono text-[10.5px] text-faint">
            {minutes.data?.trade_date ?? "—"}
          </span>
        }
      >
        <ErrorLine error={minutes.isError ? minutes.error : null} />
        {minutes.isLoading && <Skeleton className="h-44 w-full" />}
        {!minutes.isLoading && minuteRows.length === 0 && (
          <EmptyState
            title="本地尚无分时数据"
            hint="采集分时任务后展示；缺失日期不插值、不补 0。"
          />
        )}
        {!minutes.isLoading && minuteRows.length > 0 && (
          <>
            <MinuteSvg rows={minuteRows} />
            <p className="mt-1 text-[10.5px] text-faint">
              共 {minuteRows.length} 个分钟点 · 来源仅本地 minute_bars
            </p>
          </>
        )}
      </Panel>
    </div>
  );
}
