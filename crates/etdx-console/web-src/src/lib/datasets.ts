// 十类数据集的列模型注册表：查询参数、列定义、默认分页。
// 列模型驱动渲染——后端加字段只需在这里加一行。
// ※ 标记的列用等宽数字右对齐。

export type ColumnAlign = "left" | "right";

export interface ColumnDef {
  key: string;
  label: string;
  align?: ColumnAlign;
  format?: "number" | "bytes" | "cn" | "duration";
  /** 渲染增强：涨跌色需要参照列 */
  colorVs?: string;
  render?: "pill-buy-sell" | "link" | "datetime";
}

export type QueryParamKind = "code" | "period" | "trade_date" | "report_date" | "entry" | "section" | "dataset";

export interface DatasetDef {
  kind: string;
  endpoint: string;
  label: string;
  params: QueryParamKind[];
  columns: ColumnDef[];
  defaultLimit: number;
  csvName: string;
}

const num = (key: string, label: string, format: ColumnDef["format"] = "number"): ColumnDef => ({
  key,
  label,
  align: "right",
  format,
});

export const DATASETS: DatasetDef[] = [
  {
    kind: "klines",
    endpoint: "/api/data/klines",
    label: "K 线",
    params: ["code", "period"],
    defaultLimit: 200,
    csvName: "klines.csv",
    columns: [
      { key: "code", label: "代码" },
      { key: "trade_date", label: "交易日" },
      num("open", "开盘"),
      num("high", "最高"),
      num("low", "最低"),
      { ...num("close", "收盘"), colorVs: "open" },
      num("volume", "成交量", "cn"),
      num("amount", "成交额", "cn"),
    ],
  },
  {
    kind: "quotes",
    endpoint: "/api/data/quotes",
    label: "快照",
    params: ["code", "trade_date"],
    defaultLimit: 500,
    csvName: "quotes.csv",
    columns: [
      { key: "code", label: "代码" },
      { key: "ts", label: "时间", render: "datetime" },
      { ...num("price", "现价"), colorVs: "pre_close" },
      num("pre_close", "昨收"),
      num("open", "开盘"),
      num("high", "最高"),
      num("low", "最低"),
      num("volume", "成交量", "cn"),
      num("amount", "成交额", "cn"),
    ],
  },
  {
    kind: "minutes",
    endpoint: "/api/data/minutes",
    label: "分时",
    params: ["code", "trade_date"],
    defaultLimit: 500,
    csvName: "minutes.csv",
    columns: [
      { key: "code", label: "代码" },
      { key: "trade_date", label: "交易日" },
      { key: "minute", label: "时间" },
      num("price", "价格"),
      num("volume", "成交量", "cn"),
      num("amount", "成交额", "cn"),
      num("avg_price", "均价"),
    ],
  },
  {
    kind: "ticks",
    endpoint: "/api/data/ticks",
    label: "逐笔",
    params: ["code", "trade_date"],
    defaultLimit: 500,
    csvName: "ticks.csv",
    columns: [
      { key: "code", label: "代码" },
      { key: "trade_date", label: "交易日" },
      num("seq", "序号"),
      { key: "time", label: "时间" },
      num("price", "价格"),
      num("volume", "数量", "cn"),
      { key: "side", label: "方向", render: "pill-buy-sell" },
    ],
  },
  {
    kind: "f10",
    endpoint: "/api/data/f10",
    label: "F10",
    params: ["code", "entry", "section"],
    defaultLimit: 200,
    csvName: "f10.csv",
    columns: [
      { key: "code", label: "代码" },
      { key: "entry", label: "条目" },
      { key: "section", label: "小节" },
      { key: "updated_date", label: "更新日期" },
    ],
  },
  {
    kind: "financials",
    endpoint: "/api/data/financials",
    label: "财务快照",
    params: ["code", "report_date"],
    defaultLimit: 200,
    csvName: "financials.csv",
    columns: [
      { key: "code", label: "代码" },
      { key: "report_date", label: "报告期" },
      num("eps", "EPS"),
      num("bvps", "BPS"),
      num("revenue", "营收", "cn"),
      num("net_profit", "净利润", "cn"),
      num("operating_profit", "营业利润", "cn"),
      num("total_assets", "总资产", "cn"),
      num("net_assets", "净资产", "cn"),
    ],
  },
  {
    kind: "capital-changes",
    endpoint: "/api/data/capital-changes",
    label: "股本变迁",
    params: ["code"],
    defaultLimit: 200,
    csvName: "capital-changes.csv",
    columns: [
      { key: "code", label: "代码" },
      { key: "change_date", label: "变更日期" },
      num("total_shares", "总股本", "cn"),
      num("float_shares", "流通股", "cn"),
      { key: "shareholders", label: "股东" },
    ],
  },
  {
    kind: "financial-reports",
    endpoint: "/api/data/financial-reports",
    label: "专业财报",
    params: ["code", "report_date"],
    defaultLimit: 200,
    csvName: "financial-reports.csv",
    columns: [
      { key: "code", label: "代码" },
      { key: "report_date", label: "报告期" },
      { key: "market_id", label: "市场" },
      num("field_count", "字段数"),
      { key: "source_file", label: "来源归档" },
    ],
  },
  {
    kind: "news",
    endpoint: "/api/data/news",
    label: "新闻",
    params: [],
    defaultLimit: 100,
    csvName: "news.csv",
    columns: [
      { key: "published_at", label: "发布时间", render: "datetime" },
      { key: "title", label: "标题" },
      { key: "source", label: "来源" },
      { key: "kind", label: "类型" },
      { key: "url", label: "链接", render: "link" },
    ],
  },
  {
    kind: "payloads",
    endpoint: "/api/data/payloads",
    label: "原始载荷",
    params: ["code", "dataset"],
    defaultLimit: 200,
    csvName: "payloads.csv",
    columns: [
      { key: "id", label: "ID", align: "right", format: "number" },
      { key: "dataset", label: "数据集" },
      { key: "code", label: "代码" },
      { key: "trade_date", label: "交易日" },
      num("bytes", "字节", "bytes"),
      { key: "fetched_at", label: "抓取时间", render: "datetime" },
      { key: "run_id", label: "运行", align: "right", format: "number" },
    ],
  },
];

export function datasetByKind(kind: string): DatasetDef | undefined {
  return DATASETS.find((entry) => entry.kind === kind);
}

// —— 辅助查询参数类型 ——

export type DatasetQuery = Partial<Record<QueryParamName, string>> & { limit?: number; offset?: number };
type QueryParamName = "code" | "period" | "trade_date" | "report_date" | "entry" | "section" | "dataset";

export function buildQuery(dataset: DatasetDef, query: DatasetQuery): URLSearchParams {
  const params = new URLSearchParams();
  for (const name of dataset.params) {
    const value = query[name]?.trim();
    if (value) params.set(name, value);
  }
  params.set("limit", String(query.limit ?? dataset.defaultLimit));
  if (query.offset) params.set("offset", String(query.offset));
  return params;
}
