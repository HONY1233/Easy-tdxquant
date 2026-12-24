// 板块 7 日纯 SVG 图：不引入图表库。
// 支持综合视图（累计涨跌线 + 每日主力净额柱）、指标切换、悬停提示、缺失日期断点、
// 图表/数据表切换与 7 日摘要；null 不补 0，不连线，不插值。
import { useEffect, useMemo, useState } from "react";
import { EmptyState } from "@/components/panel";
import { cn } from "@/components/ui/utils";

export interface SectorChartPoint {
  trade_date: string;
  value: number | null;
  source?: string;
  index_value?: number | null;
  change_pct?: number | null;
  change_pct_unit?: string | null;
  turnover_amount?: number | null;
  amount_unit?: string | null;
  main_net?: number | null;
}

export interface SectorChartFlowPoint {
  trade_date: string;
  source?: string;
  main_net: number | null;
  amount_unit?: string | null;
}

export type SectorChartMetricOption =
  | "composite"
  | "change_pct"
  | "index_value"
  | "turnover_amount"
  | "main_net";

const METRIC_TABS: { id: SectorChartMetricOption; label: string }[] = [
  { id: "composite", label: "综合" },
  { id: "change_pct", label: "涨跌" },
  { id: "turnover_amount", label: "成交额" },
  { id: "main_net", label: "主力净额" },
];

function isNum(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function fmtNumber(value: number | null | undefined): string {
  if (!isNum(value)) return "—";
  if (Math.abs(value) >= 1000) {
    return value.toLocaleString("en-US", { maximumFractionDigits: 2 });
  }
  return value.toFixed(2);
}

function withSign(value: number | null | undefined, suffix = ""): string {
  if (!isNum(value)) return "—";
  const sign = value > 0 ? "+" : "";
  return `${sign}${fmtNumber(value)}${suffix}`;
}

function axisNumber(value: number): string {
  if (!Number.isFinite(value)) return "0";
  const abs = Math.abs(value);
  if (abs >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}e6`;
  if (abs >= 1000) return value.toLocaleString("en-US", { maximumFractionDigits: 0 });
  return Number(value.toFixed(2)).toString();
}

function changeValue(point: SectorChartPoint): number | null {
  return isNum(point.change_pct) ? point.change_pct : null;
}

function indexValue(point: SectorChartPoint): number | null {
  return isNum(point.index_value) ? point.index_value : null;
}

function turnoverValue(point: SectorChartPoint): number | null {
  return isNum(point.turnover_amount) ? point.turnover_amount : null;
}

function chartValue(point: SectorChartPoint): number | null {
  return isNum(point.value) ? point.value : null;
}

function resolveLineMetric(
  metric: SectorChartMetricOption,
  point: SectorChartPoint,
): number | null {
  // Each metric owns its own unit. Falling back to `point.value` would mix the
  // chart_metric field (usually index points) into change_pct/turnover lines.
  if (metric === "change_pct") return changeValue(point);
  if (metric === "index_value") return indexValue(point);
  if (metric === "turnover_amount") return turnoverValue(point);
  return chartValue(point);
}

interface CompositeLine {
  kind: "change_pct" | "index_value" | "value";
  values: (number | null)[];
  label: string;
}

function buildCompositeLine(points: SectorChartPoint[]): CompositeLine {
  const hasChange = points.some((point) => changeValue(point) !== null);
  if (hasChange) {
    let running = 0;
    const values = points.map((point) => {
      const daily = changeValue(point);
      if (daily === null) return null;
      running += daily;
      return running;
    });
    return { kind: "change_pct", values, label: "累计涨跌" };
  }
  const hasIndex = points.some((point) => indexValue(point) !== null);
  if (hasIndex) {
    const first = points.find((point) => indexValue(point) !== null);
    const base = first ? (indexValue(first) ?? 0) : 0;
    const values = points.map((point) => {
      const index = indexValue(point);
      return index === null ? null : index - base;
    });
    return { kind: "index_value", values, label: "点位变化" };
  }
  return {
    kind: "value",
    values: points.map((point) => chartValue(point)),
    label: "值",
  };
}

function lineSegments(
  values: (number | null)[],
  sources: (string | undefined)[],
  xAt: (index: number) => number,
  yAt: (value: number) => number,
): string[] {
  const segments: string[] = [];
  let current: string[] = [];
  let currentSource: string | undefined | null = null;
  const flush = () => {
    if (current.length > 0) segments.push(current.join(" "));
    current = [];
  };
  values.forEach((value, index) => {
    if (!isNum(value)) {
      flush();
      currentSource = null;
      return;
    }
    const source = sources[index];
    if (current.length > 0 && source !== currentSource) flush();
    currentSource = source ?? null;
    const command = current.length === 0 ? "M" : "L";
    current.push(`${command}${xAt(index).toFixed(2)} ${yAt(value).toFixed(2)}`);
  });
  flush();
  return segments;
}

export interface SectorChartSummary {
  cumulativeChange: number | null;
  changeUnit: string;
  changeKind: "change_pct" | "index_value" | "value" | null;
  turnoverTotal: number | null;
  amountUnit: string;
  mainNetTotal: number | null;
  mainNetUnit: string;
  inflowDays: number;
  mainNetDays: number;
  maxInflow: number | null;
  maxOutflow: number | null;
}

export function summarizeSectorChart(
  points: SectorChartPoint[],
  flowPoints: SectorChartFlowPoint[] = [],
): SectorChartSummary {
  const ordered = [...points].sort((a, b) => a.trade_date.localeCompare(b.trade_date));
  const flowByDate = new Map<string, number>();
  for (const flow of flowPoints) {
    if (!isNum(flow.main_net)) continue;
    if (!flowByDate.has(flow.trade_date)) flowByDate.set(flow.trade_date, flow.main_net);
  }
  const changes = ordered.map(changeValue).filter(isNum);
  const indexes = ordered.map(indexValue).filter(isNum);
  let cumulativeChange: number | null = null;
  let changeKind: SectorChartSummary["changeKind"] = null;
  if (changes.length > 0) {
    cumulativeChange = changes.reduce((sum, value) => sum + value, 0);
    changeKind = "change_pct";
  } else if (indexes.length > 0) {
    cumulativeChange = indexes[indexes.length - 1] - indexes[0];
    changeKind = "index_value";
  }
  const firstChange = ordered.find((point) => changeValue(point) !== null);
  const changeUnit = firstChange?.change_pct_unit ?? "unknown";
  const turnovers = ordered.map(turnoverValue).filter(isNum);
  const turnoverTotal =
    turnovers.length > 0 ? turnovers.reduce((sum, value) => sum + value, 0) : null;
  const firstTurnover = ordered.find((point) => turnoverValue(point) !== null);
  const bars = ordered.map((point) => {
    const fromFlow = flowByDate.get(point.trade_date);
    if (fromFlow !== undefined) return fromFlow;
    return isNum(point.main_net) ? point.main_net : null;
  });
  const numericBars = bars.filter(isNum);
  const mainNetTotal =
    numericBars.length > 0 ? numericBars.reduce((sum, value) => sum + value, 0) : null;
  const firstFlow = flowPoints.find((point) => isNum(point.main_net));
  const mainNetUnit = firstFlow?.amount_unit ?? firstTurnover?.amount_unit ?? "unknown";
  const inflowDays = numericBars.filter((value) => value > 0).length;
  const positives = numericBars.filter((value) => value > 0);
  const negatives = numericBars.filter((value) => value < 0);
  return {
    cumulativeChange,
    changeUnit,
    changeKind,
    turnoverTotal,
    amountUnit: firstTurnover?.amount_unit ?? "unknown",
    mainNetTotal,
    mainNetUnit,
    inflowDays,
    mainNetDays: numericBars.length,
    maxInflow: positives.length > 0 ? Math.max(...positives) : null,
    maxOutflow: negatives.length > 0 ? Math.min(...negatives) : null,
  };
}

export function SectorSevenDayChart({
  points,
  metric,
  unitNote,
  title,
  compact = false,
  flowPoints = [],
}: {
  points: SectorChartPoint[];
  metric?: SectorChartMetricOption;
  unitNote?: string;
  title?: string;
  compact?: boolean;
  flowPoints?: SectorChartFlowPoint[];
}) {
  const defaultMetric: SectorChartMetricOption = metric ?? "composite";
  const [activeMetric, setActiveMetric] = useState<SectorChartMetricOption>(defaultMetric);
  const [view, setView] = useState<"chart" | "table">("chart");
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);

  useEffect(() => {
    setActiveMetric(defaultMetric);
  }, [defaultMetric]);

  const ordered = useMemo(
    () => [...points].sort((a, b) => a.trade_date.localeCompare(b.trade_date)),
    [points],
  );
  const flowByDate = useMemo(() => {
    const map = new Map<string, SectorChartFlowPoint>();
    for (const flow of flowPoints) {
      if (!isNum(flow.main_net)) continue;
      if (!map.has(flow.trade_date)) map.set(flow.trade_date, flow);
    }
    return map;
  }, [flowPoints]);
  const barValues = useMemo(
    () =>
      ordered.map((point) => {
        const fromFlow = flowByDate.get(point.trade_date);
        if (fromFlow && isNum(fromFlow.main_net)) return fromFlow.main_net;
        return isNum(point.main_net) ? point.main_net : null;
      }),
    [ordered, flowByDate],
  );
  const composite = useMemo(() => buildCompositeLine(ordered), [ordered]);
  const summary = useMemo(
    () => summarizeSectorChart(ordered, flowPoints),
    [ordered, flowPoints],
  );

  const effectiveMetric: SectorChartMetricOption = compact
    ? (metric ?? (composite.kind === "change_pct" ? "change_pct" : "index_value"))
    : activeMetric;

  const chartSpec = useMemo(() => {
    if (effectiveMetric === "composite") {
      return {
        kind: "composite" as const,
        line: composite.values,
        bars: barValues,
        lineLabel: composite.label,
        lineUnit: "",
      };
    }
    if (effectiveMetric === "main_net") {
      return {
        kind: "bars" as const,
        line: [] as (number | null)[],
        bars: barValues,
        lineLabel: "主力净额",
        lineUnit: "",
      };
    }
    const line = ordered.map((point) => resolveLineMetric(effectiveMetric, point));
    const label =
      effectiveMetric === "change_pct"
        ? "涨跌"
        : effectiveMetric === "turnover_amount"
          ? "成交额"
          : effectiveMetric === "index_value"
            ? "点位"
            : "值";
    return {
      kind: "line" as const,
      line,
      bars: [] as (number | null)[],
      lineLabel: label,
      lineUnit: "",
    };
  }, [effectiveMetric, composite, barValues, ordered]);

  const validLine = chartSpec.line.filter(isNum).length;
  const validBars = chartSpec.bars.filter(isNum).length;
  const validCount = Math.max(validLine, validBars);
  const hasData = chartSpec.kind === "composite" ? validLine + validBars > 0 : validCount > 0;
  const chartTitle = title ?? "七日走势";
  const ariaLabel = `${chartTitle}，${validCount} 个数据点`;

  if (ordered.length === 0 || !hasData) {
    if (compact) {
      return (
        <span className="text-[11px] text-faint" data-testid="sector-seven-day-chart-empty">
          暂无 7 日序列
        </span>
      );
    }
    return (
      <div data-testid="sector-seven-day-chart-empty">
        <EmptyState title="暂无 7 日序列" hint={unitNote ?? "需先采集板块快照；缺失日期不补 0。"} />
      </div>
    );
  }

  const width = compact ? 320 : 640;
  const height = compact ? 120 : 220;
  const padLeft = compact ? 8 : 52;
  const padRight = compact ? 8 : 18;
  const padTop = compact ? 12 : 18;
  const padBottom = compact ? 16 : 34;
  const plotWidth = width - padLeft - padRight;
  const plotBottom = height - padBottom;
  const count = ordered.length;
  const xAt = (index: number) =>
    count <= 1 ? padLeft + plotWidth / 2 : padLeft + (index / (count - 1)) * plotWidth;

  // 图例/摘要展示的当前度量值（用于 tooltip）。
  const pointMetricValue = (index: number): { label: string; text: string } => {
    if (chartSpec.kind === "bars") {
      const value = chartSpec.bars[index];
      return {
        label: "主力净额",
        text: isNum(value) ? withSign(value) : "—",
      };
    }
    const value = chartSpec.line[index];
    return {
      label: effectiveMetric === "composite" ? composite.label : chartSpec.lineLabel,
      text: isNum(value) ? withSign(value) : "—",
    };
  };

  const renderChart = () => {
    const lineValues = chartSpec.line;
    const barValuesForChart = chartSpec.bars;
    const numericLine = lineValues.filter(isNum);
    const numericBarsLocal = barValuesForChart.filter(isNum);
    // 纵向分带：综合视图左侧/上半是线，下半是柱；单指标占满绘图区。
    const lineBandTop = padTop;
    const lineBandBottom =
      chartSpec.kind === "composite"
        ? Math.round(padTop + (plotBottom - padTop) * 0.46)
        : plotBottom;
    const barZeroBase =
      chartSpec.kind === "composite"
        ? Math.round(padTop + (plotBottom - padTop) * 0.76)
        : plotBottom;
    const barHalfHeight = compact ? 18 : Math.max(24, Math.round((plotBottom - barZeroBase) * 0.82));

    // 线 y 范围：全相等时加 ±1，避免除 0；涨跌线包含 0 基准。
    let lineMin = numericLine.length > 0 ? Math.min(...numericLine) : 0;
    let lineMax = numericLine.length > 0 ? Math.max(...numericLine) : 1;
    if (effectiveMetric === "change_pct" || composite.kind === "change_pct") {
      lineMin = Math.min(lineMin, 0);
      lineMax = Math.max(lineMax, 0);
    }
    if (lineMin === lineMax) {
      const pad = Math.max(Math.abs(lineMin) * 0.05, 1);
      lineMin -= pad;
      lineMax += pad;
    } else {
      const span = lineMax - lineMin;
      lineMin -= span * 0.06;
      lineMax += span * 0.06;
    }
    const lineY = (value: number) => {
      const ratio = (value - lineMin) / (lineMax - lineMin);
      const clamped = Math.min(1, Math.max(0, Number.isFinite(ratio) ? ratio : 0));
      return lineBandBottom - clamped * (lineBandBottom - lineBandTop);
    };

    // 柱 y 范围：包含 0；单指标柱使用全高，综合视图柱使用下半区。
    const barValuesForScale =
      chartSpec.kind === "composite" ? numericBarsLocal.map((v) => Math.abs(v)) : numericBarsLocal;
    let barMin = 0;
    let barMax = 1;
    if (chartSpec.kind === "composite") {
      const maxAbs = barValuesForScale.length > 0 ? Math.max(...barValuesForScale) : 1;
      barMax = maxAbs > 0 ? maxAbs : 1;
      barMin = -barMax;
    } else {
      barMin = Math.min(0, ...numericBarsLocal, 0);
      barMax = Math.max(0, ...numericBarsLocal, 0);
      if (barMin === barMax) {
        barMin = 0;
        barMax = 1;
      } else {
        const span = barMax - barMin;
        barMax += span * 0.08;
        if (barMin < 0) barMin -= span * 0.08;
      }
    }
    const barZeroY =
      chartSpec.kind === "composite"
        ? barZeroBase
        : (() => {
            const ratio = (0 - barMin) / (barMax - barMin);
            const clamped = Math.min(1, Math.max(0, ratio));
            return plotBottom - clamped * (plotBottom - padTop);
          })();
    const barHeightFor = (value: number): number => {
      if (!Number.isFinite(value) || barMax === barMin) return 0;
      if (chartSpec.kind === "composite") {
        return (Math.abs(value) / barMax) * barHalfHeight;
      }
      const ratio = Math.abs(value) / (barMax - barMin);
      return Math.min(plotBottom - padTop, ratio * (plotBottom - padTop));
    };

    const segments = lineSegments(
      lineValues,
      ordered.map((point) => point.source),
      xAt,
      lineY,
    );
    const ticks = compact
      ? []
      : chartSpec.kind === "composite"
        ? [lineMax, (lineMax + lineMin) / 2, lineMin]
        : chartSpec.kind === "bars"
          ? [barMax, (barMax + barMin) / 2, barMin]
          : [lineMax, (lineMax + lineMin) / 2, lineMin];
    const tickY = (value: number) =>
      chartSpec.kind === "bars"
        ? plotBottom -
          ((value - barMin) / (barMax - barMin)) * (plotBottom - padTop)
        : lineY(value);
    const xLabelIndices = (() => {
      if (count <= 7) return ordered.map((_, index) => index);
      const step = (count - 1) / 6;
      return Array.from(new Set(Array.from({ length: 7 }, (_, i) => Math.round(i * step))));
    })();
    const compactEdges = compact ? [0, count - 1].filter((v, i, arr) => arr.indexOf(v) === i) : [];
    const labelIndices = compact ? compactEdges : xLabelIndices;
    const firstValueIndex = ordered.findIndex((_, index) =>
      chartSpec.kind === "bars" ? isNum(barValuesForChart[index]) : isNum(lineValues[index]),
    );
    const lastValueIndex = (() => {
      for (let i = ordered.length - 1; i >= 0; i -= 1) {
        if (chartSpec.kind === "bars" ? isNum(barValuesForChart[i]) : isNum(lineValues[i])) return i;
      }
      return -1;
    })();

    const hovered = hoverIndex !== null && hoverIndex >= 0 && hoverIndex < ordered.length ? hoverIndex : null;
    const tooltipLines: { label: string; value: string }[] = [];
    if (hovered !== null) {
      const point = ordered[hovered];
      const current = pointMetricValue(hovered);
      tooltipLines.push({ label: current.label, value: current.text });
      if (effectiveMetric === "composite" && isNum(point.change_pct)) {
        tooltipLines.push({
          label: "当日涨跌",
          value: withSign(point.change_pct),
        });
      }
      if (isNum(point.turnover_amount)) {
        tooltipLines.push({ label: "成交额", value: withSign(point.turnover_amount) });
      }
      if (isNum(barValuesForChart[hovered])) {
        tooltipLines.push({
          label: "主力净额",
          value: withSign(barValuesForChart[hovered]),
        });
      }
    }
    const tooltipX =
      hovered === null ? 0 : Math.min(width - 214, Math.max(4, xAt(hovered) - 100));
    const tooltipHeight = 24 + tooltipLines.length * 14;

    return (
      <svg
        data-testid="sector-seven-day-chart"
        role="img"
        aria-label={ariaLabel}
        viewBox={`0 0 ${width} ${height}`}
        width="100%"
        height={height}
        className="block overflow-visible"
        preserveAspectRatio="none"
      >
        <title>{chartTitle}</title>
        <desc>
          {chartTitle}：{validCount} 个数据点；缺失日期以断点表示，不补 0、不插值。
        </desc>

        {ticks.map((tick, index) => {
          const y = tickY(tick);
          if (!Number.isFinite(y)) return null;
          return (
            <g key={`tick-${index}`}>
              <line
                x1={padLeft}
                x2={width - padRight}
                y1={y}
                y2={y}
                stroke="var(--color-line)"
                strokeWidth={1}
                strokeDasharray={index === 0 ? undefined : "2 3"}
              />
              {!compact && (
                <text
                  x={padLeft - 6}
                  y={y + 3}
                  textAnchor="end"
                  fontSize={9}
                  fontFamily="var(--font-mono)"
                  fill="var(--color-faint)"
                >
                  {axisNumber(tick)}
                </text>
              )}
            </g>
          );
        })}

        {((lineMin < 0 && lineMax > 0) ||
          (chartSpec.kind === "bars" && barMin < 0 && barMax > 0)) && (
          <line
            data-testid="sector-chart-zero-line"
            x1={padLeft}
            x2={width - padRight}
            y1={chartSpec.kind === "bars" ? barZeroY : lineY(0)}
            y2={chartSpec.kind === "bars" ? barZeroY : lineY(0)}
            stroke="var(--color-faint)"
            strokeWidth={1}
            strokeDasharray="3 3"
          />
        )}

        {chartSpec.kind === "composite" && (
          <line
            x1={padLeft}
            x2={width - padRight}
            y1={barZeroY}
            y2={barZeroY}
            stroke="var(--color-line)"
            strokeWidth={1}
          />
        )}

        {barValuesForChart.map((value, index) => {
          if (!isNum(value)) return null;
          const h = barHeightFor(value);
          if (!Number.isFinite(h) || h <= 0) return null;
          const x = xAt(index);
          const barWidth = Math.max(compact ? 4 : 12, Math.min(compact ? 10 : 26, plotWidth / Math.max(count, 1) * 0.38));
          const y = value >= 0 ? barZeroY - h : barZeroY;
          return (
            <rect
              key={`bar-${ordered[index].trade_date}`}
              data-testid={`sector-chart-bar-${index}`}
              x={x - barWidth / 2}
              y={y}
              width={barWidth}
              height={h}
              fill={value >= 0 ? "var(--color-up)" : "var(--color-down)"}
              opacity={0.78}
            >
              <title>
                {ordered[index].trade_date} 主力净额 {withSign(value)}
              </title>
            </rect>
          );
        })}

        {segments.map((segment, index) => (
          <path
            key={`line-${index}`}
            data-testid={`sector-chart-line-${index}`}
            d={segment}
            fill="none"
            stroke="var(--color-primary)"
            strokeWidth={compact ? 2 : 2.2}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        ))}

        {lineValues.map((value, index) => {
          if (!isNum(value)) return null;
          const cx = xAt(index);
          const cy = lineY(value);
          if (!Number.isFinite(cx) || !Number.isFinite(cy)) return null;
          const point = ordered[index];
          return (
            <circle
              key={`point-${point.trade_date}`}
              data-testid={`sector-chart-point-${index}`}
              cx={cx}
              cy={cy}
              r={compact ? 2.5 : 3}
              fill="var(--color-panel)"
              stroke="var(--color-primary)"
              strokeWidth={1.8}
            >
              <title>
                {point.trade_date} {chartSpec.lineLabel} {withSign(value)}
              </title>
            </circle>
          );
        })}

        {!compact && lastValueIndex >= 0 && isNum(lineValues[lastValueIndex]) && (
          <text
            x={Math.min(width - padRight, xAt(lastValueIndex))}
            y={Math.max(lineBandTop + 9, lineY(lineValues[lastValueIndex] as number) - 7)}
            textAnchor="end"
            fontSize={10}
            fontFamily="var(--font-mono)"
            fill="var(--color-fg)"
          >
            {withSign(lineValues[lastValueIndex] as number)}
          </text>
        )}

        {compact && firstValueIndex >= 0 && isNum(lineValues[firstValueIndex]) && (
          <text
            x={padLeft}
            y={Math.max(10, lineY(lineValues[firstValueIndex] as number) - 5)}
            textAnchor="start"
            fontSize={9}
            fontFamily="var(--font-mono)"
            fill="var(--color-muted)"
          >
            {withSign(lineValues[firstValueIndex] as number)}
          </text>
        )}
        {compact && lastValueIndex >= 0 && isNum(lineValues[lastValueIndex]) && (
          <text
            x={width - padRight}
            y={Math.max(10, lineY(lineValues[lastValueIndex] as number) - 5)}
            textAnchor="end"
            fontSize={9}
            fontFamily="var(--font-mono)"
            fill="var(--color-muted)"
          >
            {withSign(lineValues[lastValueIndex] as number)}
          </text>
        )}

        {labelIndices.map((index) => {
          const point = ordered[index];
          if (!point) return null;
          return (
            <text
              key={`x-${point.trade_date}`}
              x={xAt(index)}
              y={height - (compact ? 4 : 12)}
              textAnchor={
                compact
                  ? index === 0
                    ? "start"
                    : "end"
                  : index === 0
                    ? "start"
                    : index === count - 1
                      ? "end"
                      : "middle"
              }
              fontSize={compact ? 8.5 : 9.5}
              fontFamily="var(--font-mono)"
              fill="var(--color-faint)"
            >
              {compact ? point.trade_date.slice(5) : point.trade_date.slice(5)}
            </text>
          );
        })}

        {hovered !== null && (
          <g data-testid="sector-chart-tooltip" pointerEvents="none">
            <rect
              x={tooltipX}
              y={4}
              width={210}
              height={tooltipHeight}
              rx={3}
              fill="var(--color-raised)"
              stroke="var(--color-line)"
            />
            <text
              x={tooltipX + 8}
              y={18}
              fontSize={10}
              fontFamily="var(--font-mono)"
              fill="var(--color-fg)"
            >
              {ordered[hovered].trade_date}
              {ordered[hovered].source ? ` · ${ordered[hovered].source}` : ""}
            </text>
            {tooltipLines.map((line, index) => (
              <text
                key={`${line.label}-${index}`}
                x={tooltipX + 8}
                y={32 + index * 14}
                fontSize={9.5}
                fontFamily="var(--font-mono)"
                fill="var(--color-muted)"
              >
                {line.label}：{line.value}
              </text>
            ))}
          </g>
        )}

        {ordered.map((point, index) => {
          const half = count <= 1 ? plotWidth / 2 : plotWidth / Math.max(1, count - 1) / 2;
          const left = Math.max(padLeft, xAt(index) - half);
          const right = Math.min(width - padRight, xAt(index) + half);
          return (
            <rect
              key={`hit-${point.trade_date}`}
              data-testid={`sector-chart-hit-${index}`}
              x={left}
              y={padTop}
              width={Math.max(1, right - left)}
              height={Math.max(1, plotBottom - padTop)}
              fill="transparent"
              onMouseEnter={() => setHoverIndex(index)}
              onMouseLeave={() =>
                setHoverIndex((current) => (current === index ? null : current))
              }
              onClick={() => setHoverIndex((current) => (current === index ? null : index))}
            />
          );
        })}
      </svg>
    );
  };

  if (compact) {
    return <div className="w-full min-w-[120px]">{renderChart()}</div>;
  }

  const summaryCards: { label: string; value: string; hint?: string; tone?: string }[] = [
    {
      label: "7 日累计涨跌",
      value:
        summary.cumulativeChange === null
          ? "—"
          : withSign(summary.cumulativeChange),
      hint:
        summary.changeKind === "change_pct"
          ? "原始值（单位未确认）"
          : summary.changeKind === "index_value"
            ? "点位变化（原始值）"
            : undefined,
      tone:
        summary.cumulativeChange === null
          ? undefined
          : summary.cumulativeChange > 0
            ? "text-up"
            : summary.cumulativeChange < 0
              ? "text-down"
              : "text-muted",
    },
    {
      label: "7 日成交额",
      value: summary.turnoverTotal === null ? "—" : fmtNumber(summary.turnoverTotal),
      hint: summary.amountUnit !== "yuan" && summary.amountUnit !== "unknown" ? summary.amountUnit : summary.amountUnit === "unknown" ? "原始值（单位未确认）" : undefined,
    },
    {
      label: "7 日主力净额",
      value: summary.mainNetTotal === null ? "—" : withSign(summary.mainNetTotal),
      hint: summary.mainNetUnit === "unknown" || !summary.mainNetUnit ? "原始值（单位未确认）" : undefined,
      tone:
        summary.mainNetTotal === null
          ? undefined
          : summary.mainNetTotal > 0
            ? "text-up"
            : summary.mainNetTotal < 0
              ? "text-down"
              : "text-muted",
    },
    {
      label: "净流入天数",
      value: summary.mainNetDays > 0 ? `${summary.inflowDays} / ${summary.mainNetDays}` : "—",
      hint: "按主力净额 > 0 统计",
    },
    {
      label: "最大流入",
      value: summary.maxInflow === null ? "—" : withSign(summary.maxInflow),
      tone: summary.maxInflow !== null ? "text-up" : undefined,
    },
    {
      label: "最大流出",
      value: summary.maxOutflow === null ? "—" : withSign(summary.maxOutflow),
      tone: summary.maxOutflow !== null ? "text-down" : undefined,
    },
  ];

  // 数据表中的行使用全部原始字段，不按当前指标裁剪。
  const tableRows = ordered.map((point, index) => ({
    point,
    cumulative: composite.values[index],
    bar: barValues[index],
  }));

  return (
    <div className="space-y-3" data-testid="sector-seven-day">
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex flex-wrap items-center gap-1" role="group" aria-label="图表指标">
          {METRIC_TABS.map((tab) => (
            <button
              key={tab.id}
              type="button"
              aria-pressed={activeMetric === tab.id}
              onClick={() => {
                setActiveMetric(tab.id);
                setHoverIndex(null);
              }}
              className={cn(
                "min-h-[26px] rounded-[2px] border px-2 text-[11.5px] transition-colors",
                activeMetric === tab.id
                  ? "border-primary bg-primary/10 text-primary"
                  : "border-line text-muted hover:border-muted hover:text-fg",
              )}
            >
              {tab.label}
            </button>
          ))}
        </div>
        <div className="ml-auto flex items-center gap-1" role="group" aria-label="展示方式">
          <button
            type="button"
            aria-pressed={view === "chart"}
            onClick={() => setView("chart")}
            className={cn(
              "min-h-[26px] rounded-[2px] border px-2 text-[11.5px] transition-colors",
              view === "chart"
                ? "border-primary bg-primary/10 text-primary"
                : "border-line text-muted hover:border-muted hover:text-fg",
            )}
          >
            图表
          </button>
          <button
            type="button"
            aria-pressed={view === "table"}
            onClick={() => setView("table")}
            className={cn(
              "min-h-[26px] rounded-[2px] border px-2 text-[11.5px] transition-colors",
              view === "table"
                ? "border-primary bg-primary/10 text-primary"
                : "border-line text-muted hover:border-muted hover:text-fg",
            )}
          >
            数据表
          </button>
        </div>
      </div>

      <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 xl:grid-cols-6">
        {summaryCards.map((card) => (
          <div
            key={card.label}
            className="min-w-0 rounded-[4px] border border-line bg-bg/40 px-3 py-2.5"
          >
            <p className="text-[10.5px] text-faint">{card.label}</p>
            <p
              className={cn(
                "mt-1 font-mono text-[16px] leading-tight text-fg tabular-nums",
                card.tone,
              )}
            >
              {card.value}
            </p>
            {card.hint && <p className="mt-0.5 text-[10px] text-faint">{card.hint}</p>}
          </div>
        ))}
      </div>

      {unitNote && <p className="text-[11px] text-faint">{unitNote}</p>}

      {view === "chart" ? (
        <div className="rounded-[4px] border border-line bg-bg/30 p-2">
          {renderChart()}
        </div>
      ) : (
        <div className="overflow-x-auto">
          <table className="w-full min-w-[620px] border-collapse text-[12px]">
            <thead>
              <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                <th className="py-1.5 pr-3 font-normal">交易日</th>
                <th className="py-1.5 pr-3 font-normal">累计涨跌</th>
                <th className="py-1.5 pr-3 font-normal">当日涨跌</th>
                <th className="py-1.5 pr-3 font-normal">成交额</th>
                <th className="py-1.5 pr-3 font-normal">主力净额</th>
                <th className="py-1.5 font-normal">来源</th>
              </tr>
            </thead>
            <tbody>
              {tableRows.map(({ point, cumulative, bar }) => (
                <tr key={point.trade_date} className="border-b border-line-soft/60 last:border-b-0">
                  <td className="py-1.5 pr-3 font-mono text-fg">{point.trade_date}</td>
                  <td className="py-1.5 pr-3 font-mono text-fg">
                    {withSign(cumulative)}
                  </td>
                  <td className="py-1.5 pr-3 font-mono text-muted">
                    {withSign(changeValue(point))}
                  </td>
                  <td className="py-1.5 pr-3 font-mono text-muted">
                    {fmtNumber(turnoverValue(point))}
                  </td>
                  <td
                    className={cn(
                      "py-1.5 pr-3 font-mono",
                      isNum(bar) ? (bar > 0 ? "text-up" : bar < 0 ? "text-down" : "text-muted") : "text-faint",
                    )}
                  >
                    {withSign(bar)}
                  </td>
                  <td className="py-1.5 font-mono text-muted">{point.source ?? "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
