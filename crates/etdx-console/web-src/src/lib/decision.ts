// 决策台展示元数据与格式化：只做标签/单位映射，不在这里计算规则。
import type { MarketDailyFact, RuleCatalogEntry } from "@/api/decision";

export const FACT_FIELDS: {
  key: Exclude<keyof MarketDailyFact, "trade_date" | "data_version" | "source_run_ids" | "available_at" | "captured_at">;
  label: string;
  unit: string;
  note: string;
}[] = [
  { key: "up_count", label: "上涨家数", unit: "家", note: "全市场上涨家数" },
  { key: "down_count", label: "下跌家数", unit: "家", note: "全市场下跌家数" },
  { key: "limit_up_count", label: "涨停家数", unit: "家", note: "冰点候选 ≤30；M4 阈值 >30" },
  { key: "limit_down_count", label: "跌停家数", unit: "家", note: "R-M-04：跌停 > 涨停 构成亏钱效应泛滥" },
  { key: "broken_count", label: "炸板家数", unit: "家", note: "炸板率分母之一" },
  { key: "broken_rate", label: "炸板率", unit: "%", note: "百分点；H-HEAT-01 >45 触发硬门" },
  { key: "promotion_1to2", label: "1进2晋级率", unit: "比例", note: "0–1 小数，当前仅展示" },
  { key: "promotion_2to3", label: "2进3晋级率", unit: "比例", note: "0–1 小数；H-HEAT-02 描述提示" },
  { key: "prev_limit_premium", label: "昨日涨停溢价", unit: "%", note: "百分点；R-E-01 正向指标" },
  { key: "prev_lianban_premium", label: "昨日连板溢价", unit: "%", note: "百分点；R-E-01 正向指标" },
  { key: "max_ladder_height", label: "最高板高度", unit: "板", note: "位置轴、hi60 的分子" },
  { key: "big_loss_count", label: "大面家数", unit: "家", note: "较前一日下降视为收敛" },
  { key: "heat_synthetic", label: "热度合成", unit: "分", note: "仅展示；当前不参与动作许可" },
  { key: "turnover_wan_yi", label: "成交额", unit: "万亿", note: "冰点确认：当日 > 前 5 日均值" },
  { key: "index_pct", label: "上证涨跌幅", unit: "%", note: "百分点；仅展示/校验" },
];

export function formatFactValue(
  key: string,
  value: number | string | null | undefined,
): string {
  if (value === null || value === undefined || value === "") return "缺失";
  if (typeof value !== "number") return String(value);
  if (!Number.isFinite(value)) return String(value);
  const field = FACT_FIELDS.find((item) => item.key === key);
  if (field?.unit === "%") {
    return `${value > 0 ? "+" : ""}${value.toFixed(2)}%`;
  }
  if (field?.unit === "比例") {
    return value.toFixed(2);
  }
  if (Number.isInteger(value)) return value.toLocaleString("zh-CN");
  return value.toFixed(2);
}

export function formatRatio(value: number | null | undefined): string {
  if (value === null || value === undefined) return "—";
  return value.toFixed(2);
}

export function formatCap(value: number | null | undefined): string {
  if (value === null || value === undefined) return "未知";
  if (value === 0) return "0 成（空仓）";
  return `${value} 成（${value * 10}%）`;
}

export function gateStatusLabel(status: string): string {
  switch (status) {
    case "passed":
      return "通过";
    case "triggered":
      return "触发";
    case "skipped":
      return "跳过（不默认通过）";
    default:
      return status;
  }
}

export function gateStatusTone(status: string): "default" | "ok" | "err" | "run" | "warn" {
  if (status === "passed") return "ok";
  if (status === "triggered") return "err";
  if (status === "skipped") return "warn";
  return "default";
}

export function hintStatusLabel(status: string): string {
  switch (status) {
    case "triggered":
      return "提示触发";
    case "clear":
      return "未触发";
    case "unknown":
      return "未知";
    default:
      return status;
  }
}

export function ruleStatusLabel(status: string): string {
  switch (status) {
    case "active":
      return "生效";
    case "descriptive":
      return "描述层";
    case "suspended":
      return "挂起";
    case "not_enabled":
      return "未启用";
    default:
      return status;
  }
}

export function ruleStatusTone(status: string): "default" | "ok" | "err" | "run" | "warn" {
  if (status === "active") return "ok";
  if (status === "descriptive") return "run";
  if (status === "suspended") return "warn";
  return "default";
}

export function vetoTone(tier: string): "default" | "ok" | "err" | "run" | "warn" {
  if (tier === "strong") return "err";
  if (tier === "weak") return "warn";
  return "ok";
}

export function dataStatusLabel(status: string): string {
  if (status === "complete") return "事实完整";
  if (status === "partial") return "部分字段缺失";
  return status;
}

export function groupRulesByStatus(rules: RuleCatalogEntry[]): Record<string, RuleCatalogEntry[]> {
  const groups: Record<string, RuleCatalogEntry[]> = {
    active: [],
    descriptive: [],
    suspended: [],
    not_enabled: [],
  };
  for (const rule of rules) {
    (groups[rule.status] ?? (groups[rule.status] = [])).push(rule);
  }
  return groups;
}

export function shortDigest(digest: string): string {
  if (digest.length <= 22) return digest;
  const [prefix, hex] = digest.includes(":") ? digest.split(":", 2) : ["", digest];
  return `${prefix ? `${prefix}:` : ""}${hex.slice(0, 12)}…${hex.slice(-4)}`;
}

export function fieldLabel(key: string): string {
  return FACT_FIELDS.find((item) => item.key === key)?.label ?? key;
}

export function citationLabel(raw: string): string {
  if (raw.startsWith("rule:")) return `规则 ${raw.slice(5)}`;
  if (raw.startsWith("field:")) return `字段 ${raw.slice(6)}`;
  if (raw.startsWith("gate:")) return `硬门 ${raw.slice(5)}`;
  if (raw.startsWith("hint:")) return `提示 ${raw.slice(5)}`;
  if (raw.startsWith("skipped:")) return `跳过 ${raw.slice(8)}`;
  if (raw.startsWith("news:")) return `新闻 #${raw.slice(5)}`;
  if (raw.startsWith("market:")) return `市场 ${raw.slice(7)}`;
  if (raw.startsWith("sector:")) return `板块 ${raw.slice(7)}`;
  if (raw.startsWith("stock:")) {
    const [, code, section] = raw.split(":");
    return `个股 ${code ?? ""} ${section ?? ""}`.trim();
  }
  if (raw.startsWith("research:")) return `研判 #${raw.slice(9)}`;
  if (raw.startsWith("regime:")) return `情境 ${raw.slice(7)}`;
  if (raw === "manual:red_lines") return "人工红线（未编码）";
  return raw;
}

/** Parse up to 3 A-share codes from a comma/space separated input. */
export function parseStockCodes(raw: string): string[] {
  const codes: string[] = [];
  for (const token of raw.split(/[\s,，;；]+/)) {
    const value = token.trim();
    if (!/^(?:(?:sh|sz|bj))?\d{6}$/i.test(value)) continue;
    if (!codes.includes(value)) codes.push(value);
    if (codes.length >= 3) break;
  }
  return codes;
}

export function stockCodeValid(raw: string): boolean {
  return /^(?:(?:sh|sz|bj))?\d{6}$/i.test(raw.trim());
}
