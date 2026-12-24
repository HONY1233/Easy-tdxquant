// 板块中心展示格式：单位未确认时只展示原始值，不换算为元/亿。
import { formatCn } from "@/lib/format";

function isNum(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

export function formatRawNumber(value: number | null | undefined): string {
  if (!isNum(value)) return "—";
  if (Math.abs(value) >= 1000) {
    return value.toLocaleString("en-US", { maximumFractionDigits: 2 });
  }
  return value.toFixed(2);
}

export function formatSignedRaw(value: number | null | undefined): string {
  if (!isNum(value)) return "—";
  return `${value > 0 ? "+" : ""}${formatRawNumber(value)}`;
}

/** 仅当后端确认 amount_unit=yuan 时才使用万/亿格式；否则保持原始值。 */
export function formatSectorAmount(
  value: number | null | undefined,
  unit: string | null | undefined,
  signed = true,
): string {
  if (!isNum(value)) return "—";
  if (unit === "yuan") {
    return `${value > 0 && signed ? "+" : ""}${formatCn(value)}`;
  }
  return signed ? formatSignedRaw(value) : formatRawNumber(value);
}

/** 仅当 ratio_unit=percentage_points 时才加百分号；否则原始值 + 单位未确认。 */
export function formatSectorRatio(
  value: number | null | undefined,
  unit: string | null | undefined,
): string {
  if (!isNum(value)) return "—";
  if (unit === "percentage_points") {
    return `${value > 0 ? "+" : ""}${value.toFixed(2)}%`;
  }
  return formatRawNumber(value);
}

export function sectorRatioUnitConfirmed(unit: string | null | undefined): boolean {
  return unit === "percentage_points";
}

export function sectorAmountUnitConfirmed(unit: string | null | undefined): boolean {
  return unit === "yuan";
}

export function sectorNetTone(value: number | null | undefined): string {
  if (!isNum(value)) return "text-faint";
  if (value > 0) return "text-up";
  if (value < 0) return "text-down";
  return "text-muted";
}

export function formatUnitNote(unit: string | null | undefined, unknownFallback: string): string {
  if (!unit || unit === "unknown") return unknownFallback;
  return unit;
}

const CATEGORY_LABELS: Record<string, string> = {
  industry: "行业",
  concept: "概念",
  region: "地域",
  style: "风格",
  other: "其他",
};

export function sectorCategoryLabel(category: string | null | undefined): string {
  if (!category) return "未分类";
  return CATEGORY_LABELS[category] ?? category;
}

export function sectorStatusLabel(status: string | null | undefined): string {
  if (status === "ok") return "正常";
  if (status === "stale") return "过期";
  if (status === "empty") return "空";
  return status || "未知";
}
