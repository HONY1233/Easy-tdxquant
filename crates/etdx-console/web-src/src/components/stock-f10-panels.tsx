// 个股 F10 拓展面板：治理/北向/增发/股东剩余/总评/研报资讯/详情/原始行。
// 所有数据只来自本地只读 API；缺失值显示 —，不推断单位、标签或字段含义。
import { useState, type ReactNode } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { formatCount } from "@/lib/format";
import {
  useStockAllotmentDates,
  useStockAllotmentDetails,
  useStockBondHolders,
  useStockDetailBody,
  useStockDigest,
  useStockF10RawRows,
  useStockFinanceReviews,
  useStockGuarantees,
  useStockIndexChanges,
  useStockNewsCache,
  useStockNorthboundHoldings,
  useStockOverallRatings,
  useStockResearchReports,
  useStockShareholderRankings,
  useStockSupervisionMeasures,
  useStockTopCirculatingSnapshots,
  useStockViolations,
  type StockDataStatus,
  type StockF10RawRow,
  type StockF10SectionStatus,
  type StockNewsCache,
} from "@/api/stocks";

const DIGEST_ENTRIES = new Set(["CWServ.tdxf10_gg_zxts", "CWServ.tdxf10_gg_zxtstzzhd"]);
const COMPANY_PROFILE_REMAINING_ENTRY = "CWServ.tdxf10_gg_gsgk";
const FORECAST_ENTRY = "CWServ.tdxf10_gg_ybpj";
const DIAGNOSIS_ENTRY = "CWServ.tdxf10_gg_cwzd";

function text(value: string | number | null | undefined): string {
  if (value === null || value === undefined || value === "") return "—";
  return String(value);
}

function num(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  return value.toLocaleString("zh-CN", { maximumFractionDigits: 4 });
}

function pct(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  return `${value.toFixed(2)}%`;
}

function rankFraction(rank: number | null, total: number | null): string {
  if (rank === null && total === null) return "—";
  return `${rank === null ? "—" : formatCount(rank)} / ${total === null ? "—" : formatCount(total)}`;
}

const SECTION_STATUS_META: Record<
  StockF10SectionStatus,
  { label: string; tone: "ok" | "warn" | "default" }
> = {
  present: { label: "有", tone: "ok" },
  raw_only: { label: "仅原始行", tone: "warn" },
  missing: { label: "缺", tone: "default" },
};

function SectionStatusBadge({
  label,
  status,
}: {
  label: string;
  status: StockF10SectionStatus | undefined;
}) {
  const meta = status ? SECTION_STATUS_META[status] : SECTION_STATUS_META.missing;
  return <Badge tone={meta.tone}>{`${label}：${meta.label}`}</Badge>;
}

function ExportLink({
  label,
  dataset,
  extra,
  reversed,
  exportQuery,
}: {
  label: string;
  dataset: string;
  extra?: Record<string, string>;
  reversed: boolean;
  exportQuery: (extra?: Record<string, string>) => string;
}) {
  return (
    <a
      href={reversed ? undefined : `/api/export/${dataset}?${exportQuery(extra)}`}
      download
      aria-disabled={reversed}
      className={reversed ? "pointer-events-none opacity-50" : undefined}
    >
      <Button size="sm" variant="ghost" disabled={reversed}>
        {label}
      </Button>
    </a>
  );
}

function EmptyNote({ children }: { children: ReactNode }) {
  return <p className="mt-2.5 text-[12px] text-muted">{children}</p>;
}

function RawJsonRowView({ row }: { row: StockF10RawRow }) {
  return (
    <details className="rounded-[2px] border border-line-soft bg-bg">
      <summary className="flex cursor-pointer flex-wrap items-center gap-2 px-2.5 py-1.5 text-[11.5px] text-muted">
        <span className="font-mono text-fg">{row.entry}</span>
        <Badge>{`section ${row.section}`}</Badge>
        <span className="font-mono text-[10.5px] text-faint">{row.row_key}</span>
        <span className="ml-auto font-mono text-[10.5px] text-faint">
          {row.fetched_at}
        </span>
      </summary>
      <div className="border-t border-line-soft px-2.5 py-2">
        {row.columns.length > 0 && (
          <div className="mb-1.5 flex flex-wrap gap-1">
            {row.columns.map((column, index) => (
              <Badge key={`${column}-${index}`}>{column}</Badge>
            ))}
          </div>
        )}
        <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-all rounded-[2px] bg-panel p-2 font-mono text-[11px] leading-relaxed text-fg">
          {JSON.stringify(row.row, null, 2)}
        </pre>
        {row.row_cells !== null && row.row_cells !== undefined && (
          <div className="mt-2">
            <p className="mb-1 text-[10.5px] text-faint">重复列原位置</p>
            <pre className="max-h-40 overflow-auto whitespace-pre-wrap break-all rounded-[2px] bg-panel p-2 font-mono text-[11px] leading-relaxed text-fg">
              {JSON.stringify(row.row_cells, null, 2)}
            </pre>
          </div>
        )}
        <p className="mt-1.5 break-all font-mono text-[10px] text-faint">
          {row.source} · query {row.query_key} · result_set {row.result_set} · row {row.row_ordinal} · run{" "}
          {row.run_id ?? "—"}
        </p>
      </div>
    </details>
  );
}

function rawRowKey(row: StockF10RawRow): string {
  return `${row.entry}-${row.section}-${row.query_key}-${row.result_set}-${row.row_ordinal}-${row.source}`;
}

function isDigestEntry(entry: string): boolean {
  return DIGEST_ENTRIES.has(entry);
}

function isCompanyProfileRemaining(row: StockF10RawRow): boolean {
  return (
    row.entry === COMPANY_PROFILE_REMAINING_ENTRY && row.section !== "8" && row.section !== "9"
  );
}

function isForecastOrDiagnosisRemaining(row: StockF10RawRow): boolean {
  return row.entry === FORECAST_ENTRY || row.entry === DIAGNOSIS_ENTRY;
}

function ExternalLinkOrText({ href, label }: { href: string | null; label?: string }) {
  if (!href) return <>—</>;
  const isHttp = /^https?:\/\//i.test(href);
  if (!isHttp) return <span className="break-all">{href}</span>;
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer"
      className="text-primary hover:underline"
      title={href}
    >
      {label ?? "打开 ↗"}
    </a>
  );
}

function NewsCacheList({
  rows,
  kind,
  empty,
}: {
  rows: StockNewsCache[];
  kind: "gg" | "xw" | "ly";
  empty: string;
}) {
  if (rows.length === 0) return <EmptyNote>{empty}</EmptyNote>;
  return (
    <ul className="mt-2 divide-y divide-line-soft/60">
      {rows.map((row) => {
        const when =
          kind === "ly"
            ? `${text(row.start_date)}${row.start_time ? ` ${row.start_time}` : ""}${row.end_time ? ` ~ ${row.end_time}` : ""}`
            : text(row.issue_date ?? row.redistime);
        const meta =
          kind === "xw"
            ? row.relatecolumn ?? row.source_name
            : kind === "ly"
              ? row.summary ?? row.source_name
              : row.source_name ?? row.typename;
        return (
          <li key={`${row.kind}-${row.row_key}-${row.query_key}-${row.source}`} className="py-2 first:pt-0 last:pb-0">
            <div className="flex flex-wrap items-center gap-2 font-mono text-[10.5px] text-faint">
              <span>{when}</span>
              <span>{text(row.kind)}</span>
              {row.typename && <Badge>{row.typename}</Badge>}
              {row.roadshow_type && <Badge tone="run">{row.roadshow_type}</Badge>}
              {row.rec_id && <span>ID {row.rec_id}</span>}
              {row.url && <ExternalLinkOrText href={row.url} label="原文 ↗" />}
            </div>
            <p className="mt-1 text-[12px] text-fg">{text(row.title)}</p>
            {meta && <p className="mt-0.5 line-clamp-2 text-[11px] text-muted">{meta}</p>}
          </li>
        );
      })}
    </ul>
  );
}

export function StockF10Panels({
  code,
  reversed,
  exportQuery,
  dataStatus,
}: {
  code: string;
  reversed: boolean;
  exportQuery: (extra?: Record<string, string>) => string;
  dataStatus: StockDataStatus | null;
}) {
  const violations = useStockViolations(code);
  const guarantees = useStockGuarantees(code);
  const northbound = useStockNorthboundHoldings(code);
  const allotmentDates = useStockAllotmentDates(code);
  const allotmentDetails = useStockAllotmentDetails(code);
  const indexChanges = useStockIndexChanges(code);
  const shareholderRankings = useStockShareholderRankings(code);
  const topCirculating = useStockTopCirculatingSnapshots(code);
  const bondHolders = useStockBondHolders(code);
  const overallRatings = useStockOverallRatings(code);
  const researchReports = useStockResearchReports(code);
  const supervisionMeasures = useStockSupervisionMeasures(code);
  const financeReviews = useStockFinanceReviews(code);
  const announcements = useStockNewsCache(code, "gg");
  const newsCache = useStockNewsCache(code, "xw");
  const roadshows = useStockNewsCache(code, "ly");
  const digest = useStockDigest(code);
  const rawRows = useStockF10RawRows(code, {}, 200);

  const [detailTypeInput, setDetailTypeInput] = useState("");
  const [detailIdInput, setDetailIdInput] = useState("");
  const [detailTarget, setDetailTarget] = useState<{ detailType: string; recordId: string } | null>(
    null,
  );
  const detail = useStockDetailBody(
    detailTarget?.detailType ?? null,
    detailTarget?.recordId ?? null,
  );

  const violationRows = violations.data?.items ?? [];
  const guaranteeRows = guarantees.data?.items ?? [];
  const northboundRows = northbound.data?.items ?? [];
  const allotmentDateRows = allotmentDates.data?.items ?? [];
  const allotmentDetailRows = allotmentDetails.data?.items ?? [];
  const indexChangeRows = indexChanges.data?.items ?? [];
  const rankingRows = shareholderRankings.data?.items ?? [];
  const circulatingRows = topCirculating.data?.items ?? [];
  const bondHolderRows = bondHolders.data?.items ?? [];
  const ratingRows = overallRatings.data?.items ?? [];
  const reportRows = researchReports.data?.items ?? [];
  const supervisionRows = supervisionMeasures.data?.items ?? [];
  const financeReviewRows = financeReviews.data?.items ?? [];
  const announcementRows = announcements.data?.items ?? [];
  const newsCacheRows = newsCache.data?.items ?? [];
  const roadshowRows = roadshows.data?.items ?? [];
  const digestRows = digest.data?.items ?? [];
  const rawItems = rawRows.data?.items ?? [];
  const nonDigestRaw = rawItems.filter((row) => !isDigestEntry(row.entry));
  const profileRemainingRaw = nonDigestRaw.filter(isCompanyProfileRemaining);
  const forecastRemainingRaw = nonDigestRaw.filter(isForecastOrDiagnosisRemaining);
  const otherRaw = nonDigestRaw.filter(
    (row) => !isCompanyProfileRemaining(row) && !isForecastOrDiagnosisRemaining(row),
  );
  const rawTotalCount = dataStatus?.stock_f10_raw_row_count ?? rawItems.length;
  const digestSections = dataStatus?.digest_sections ?? [];

  const openDetail = (detailType: string, recordId: string) => {
    setDetailTypeInput(detailType);
    setDetailIdInput(recordId);
    setDetailTarget({ detailType, recordId });
  };

  return (
    <>
      <Panel
        title="治理与担保合规"
        hint={`违规处理 ${formatCount(violationRows.length)} · 对外担保 ${formatCount(guaranteeRows.length)} · 来自 CWServ.tdxf10_gg_zbyz 本地只读投影`}
        actions={
          <>
            <ExportLink
              label="导出违规处理"
              dataset="stock-violations"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出担保明细"
              dataset="stock-guarantees"
              reversed={reversed}
              exportQuery={exportQuery}
            />
          </>
        }
      >
        <ErrorLine
          error={
            violations.isError
              ? violations.error
              : guarantees.isError
                ? guarantees.error
                : null
          }
        />
        <div className="mb-3 flex flex-wrap items-center gap-1.5">
          <SectionStatusBadge label="违规处理" status={dataStatus?.violations_status} />
          <SectionStatusBadge label="担保明细" status={dataStatus?.guarantees_status} />
          <span className="ml-auto font-mono text-[10.5px] text-faint">
            缺失字段显示 —，不推断单位或标签
          </span>
        </div>
        <div className="space-y-5">
          <section className="min-w-0">
            <h3 className="text-[12.5px] font-semibold text-fg">违规处理（wgcl）</h3>
            {violationRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[760px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">立案日期</th>
                      <th className="py-1 pr-3 font-normal">进度</th>
                      <th className="py-1 pr-3 font-normal">处罚决定</th>
                      <th className="py-1 pr-3 font-normal">处罚公布日</th>
                      <th className="py-1 pr-3 font-normal">案件类型</th>
                      <th className="py-1 pr-3 font-normal">延期</th>
                      <th className="py-1 font-normal">记录ID</th>
                    </tr>
                  </thead>
                  <tbody>
                    {violationRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.row_key}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.filing_date)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.progress)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.penalty_decision)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">
                          {text(row.penalty_published_date)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.case_type)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.extension)}</td>
                        <td className="py-1.5 font-mono text-fg">{text(row.detail_id)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>
                还没有违规处理投影；采集 F10「诉讼仲裁（违规处理）」后自动生成；原始分区仍可在下方原始行查看。
              </EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">对外担保（dbmx）</h3>
            {guaranteeRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[980px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">报告期</th>
                      <th className="py-1 pr-3 font-normal">担保方</th>
                      <th className="py-1 pr-3 font-normal">被担保方</th>
                      <th className="py-1 pr-3 text-right font-normal">金额</th>
                      <th className="py-1 pr-3 font-normal">币种</th>
                      <th className="py-1 pr-3 font-normal">担保类型</th>
                      <th className="py-1 pr-3 font-normal">已完成</th>
                      <th className="py-1 pr-3 font-normal">关联方</th>
                      <th className="py-1 pr-3 font-normal">实际日期</th>
                      <th className="py-1 font-normal">期限</th>
                    </tr>
                  </thead>
                  <tbody>
                    {guaranteeRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.row_key}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.report_date)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.guarantor)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.guaranteed_party)}</td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {num(row.amount)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.currency)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.guarantee_type)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.completed_text)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.related_party_text)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.actual_date)}</td>
                        <td className="py-1.5 text-fg">{text(row.term)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>
                还没有对外担保投影；采集 F10「诉讼仲裁（对外担保）」后自动生成；未映射分区仅保留原始行。
              </EmptyNote>
            )}
          </section>
        </div>
      </Panel>

      <Panel
        title="北向持股与增发获配"
        hint={`北向持股 ${formatCount(northboundRows.length)} · 增发获配日期 ${formatCount(allotmentDateRows.length)} · 获配明细 ${formatCount(allotmentDetailRows.length)}`}
        actions={
          <>
            <ExportLink
              label="导出北向持股"
              dataset="stock-northbound-holdings"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出增发日期"
              dataset="stock-allotment-dates"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出增发明细"
              dataset="stock-allotment-details"
              reversed={reversed}
              exportQuery={exportQuery}
            />
          </>
        }
      >
        <ErrorLine
          error={
            northbound.isError
              ? northbound.error
              : allotmentDates.isError
                ? allotmentDates.error
                : allotmentDetails.isError
                  ? allotmentDetails.error
                  : null
          }
        />
        <div className="mb-3 flex flex-wrap items-center gap-1.5">
          <SectionStatusBadge label="北向持股" status={dataStatus?.northbound_holdings_status} />
          <SectionStatusBadge label="增发日期" status={dataStatus?.allotment_dates_status} />
          <SectionStatusBadge label="增发明细" status={dataStatus?.allotment_details_status} />
          <span className="ml-auto font-mono text-[10.5px] text-faint">
            比例按 % 原值展示；数量/金额不换算单位
          </span>
        </div>
        <div className="space-y-5">
          <section className="min-w-0">
            <h3 className="text-[12.5px] font-semibold text-fg">北向持股（bszj）</h3>
            {northboundRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[680px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">指标日期</th>
                      <th className="py-1 pr-3 text-right font-normal">持股比例</th>
                      <th className="py-1 pr-3 text-right font-normal">持股数量</th>
                      <th className="py-1 pr-3 text-right font-normal">变动数量</th>
                      <th className="py-1 pr-3 text-right font-normal">变动比例</th>
                      <th className="py-1 text-right font-normal">收盘价</th>
                    </tr>
                  </thead>
                  <tbody>
                    {northboundRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.metric_date}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{row.metric_date}</td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {pct(row.holding_pct)}
                        </td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {num(row.holding_shares)}
                        </td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {num(row.change_shares)}
                        </td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {pct(row.change_pct)}
                        </td>
                        <td className="py-1.5 text-right font-mono text-fg">
                          {num(row.close_price)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>
                还没有北向持股投影；采集 F10「沪深股通持股（bszj）」后自动生成。
              </EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">增发获配日期（zfpg_bgq）</h3>
            {allotmentDateRows.length > 0 ? (
              <div className="mt-2 flex flex-wrap gap-1.5">
                {allotmentDateRows.map((row) => (
                  <Badge key={`${row.allotment_date}-${row.query_key}-${row.source}`}>
                    {row.allotment_date}
                  </Badge>
                ))}
              </div>
            ) : (
              <EmptyNote>还没有增发获配日期投影；采集 F10「分红融资（增发获配日期）」后自动生成。</EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">增发获配明细（zfpg）</h3>
            {allotmentDetailRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[1180px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">获配日期</th>
                      <th className="py-1 pr-3 font-normal">机构名称</th>
                      <th className="py-1 pr-3 font-normal">股东ID</th>
                      <th className="py-1 pr-3 font-normal">详情参数</th>
                      <th className="py-1 pr-3 font-normal">详情标志</th>
                      <th className="py-1 pr-3 text-right font-normal">获配数量</th>
                      <th className="py-1 pr-3 text-right font-normal">认购数量</th>
                      <th className="py-1 pr-3 text-right font-normal">获配金额</th>
                      <th className="py-1 pr-3 text-right font-normal">限售月数</th>
                      <th className="py-1 pr-3 font-normal">机构类型</th>
                      <th className="py-1 font-normal">解禁日期</th>
                    </tr>
                  </thead>
                  <tbody>
                    {allotmentDetailRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.allotment_date}-${row.row_key}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{row.allotment_date}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.institution_name)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.shareholder_id)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.detail_param)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.detail_flag)}</td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {num(row.allotted_shares)}
                        </td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {num(row.subscribed_shares)}
                        </td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {num(row.allotted_amount)}
                        </td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {text(row.lockup_months)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.institution_type)}</td>
                        <td className="py-1.5 font-mono text-fg">{text(row.unlock_date)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>还没有增发获配明细投影；采集 F10「分红融资（增发获配明细）」后自动生成。</EmptyNote>
            )}
          </section>
        </div>
      </Panel>

      <Panel
        title="指数变动与公司概况剩余分区"
        hint={`指数调入调出 ${formatCount(indexChangeRows.length)} · 公司概况剩余原始行 ${formatCount(profileRemainingRaw.length)}`}
        actions={
          <>
            <ExportLink
              label="导出指数变动"
              dataset="stock-index-changes"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出概况原始行"
              dataset="stock-f10-raw-rows"
              extra={{ entry: COMPANY_PROFILE_REMAINING_ENTRY }}
              reversed={reversed}
              exportQuery={exportQuery}
            />
          </>
        }
      >
        <ErrorLine
          error={
            indexChanges.isError
              ? indexChanges.error
              : rawRows.isError
                ? rawRows.error
                : null
          }
        />
        <div className="mb-3 flex flex-wrap items-center gap-1.5">
          <SectionStatusBadge label="指数变动" status={dataStatus?.index_changes_status} />
        </div>
        <section className="min-w-0">
          <h3 className="text-[12.5px] font-semibold text-fg">指数调入调出（gsgk section 9）</h3>
          {indexChangeRows.length > 0 ? (
            <div className="mt-2 overflow-x-auto">
              <table className="w-full min-w-[760px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                    <th className="py-1 pr-3 font-normal">公告日</th>
                    <th className="py-1 pr-3 font-normal">方向</th>
                    <th className="py-1 pr-3 font-normal">指数名称</th>
                    <th className="py-1 pr-3 text-right font-normal">公告日涨跌幅</th>
                    <th className="py-1 pr-3 font-normal">调整日</th>
                    <th className="py-1 text-right font-normal">调整日涨跌幅</th>
                  </tr>
                </thead>
                <tbody>
                  {indexChangeRows.slice(0, 20).map((row) => (
                    <tr
                      key={`${row.row_key}-${row.query_key}-${row.source}`}
                      className="border-b border-line-soft/50 last:border-0"
                    >
                      <td className="py-1.5 pr-3 font-mono text-fg">{text(row.announce_date)}</td>
                      <td className="py-1.5 pr-3 text-fg">{text(row.direction)}</td>
                      <td className="py-1.5 pr-3 text-fg">{text(row.index_name)}</td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {pct(row.announce_day_pct)}
                      </td>
                      <td className="py-1.5 pr-3 font-mono text-fg">{text(row.adjust_date)}</td>
                      <td className="py-1.5 text-right font-mono text-fg">
                        {pct(row.adjust_day_pct)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <EmptyNote>
              还没有指数调入调出投影；采集 F10「公司概况（指数变动）」后自动生成。
            </EmptyNote>
          )}
        </section>
        <section className="mt-5 min-w-0 border-t border-line-soft pt-4">
          <h3 className="text-[12.5px] font-semibold text-fg">公司概况剩余分区（仅原始行）</h3>
          <p className="mt-1 text-[11px] text-faint">
            section 0/3/4/5/6/20/21/23 等未确认字段分区按原始行只读展示；section 22 文档标注暂无数据，不猜测字段。
          </p>
          {profileRemainingRaw.length > 0 ? (
            <div className="mt-2 space-y-1.5">
              {profileRemainingRaw.map((row) => (
                <RawJsonRowView key={rawRowKey(row)} row={row} />
              ))}
            </div>
          ) : (
            <EmptyNote>还没有公司概况剩余分区的原始行；section 22 文档标注暂无数据，不猜测字段。</EmptyNote>
          )}
        </section>
      </Panel>

      <Panel
        title="股东结构补充与综合评分"
        hint={`同行排名 ${formatCount(rankingRows.length)} · 流通快照 ${formatCount(circulatingRows.length)} · 债券持有人 ${formatCount(bondHolderRows.length)} · 综合评分 ${formatCount(ratingRows.length)}`}
        actions={
          <>
            <ExportLink
              label="导出同行股东排名"
              dataset="stock-shareholder-rankings"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出流通股东快照"
              dataset="stock-top-circulating-snapshots"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出债券持有人"
              dataset="stock-bond-holders"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出综合评分"
              dataset="stock-overall-ratings"
              reversed={reversed}
              exportQuery={exportQuery}
            />
          </>
        }
      >
        <ErrorLine
          error={
            shareholderRankings.isError
              ? shareholderRankings.error
              : topCirculating.isError
                ? topCirculating.error
                : bondHolders.isError
                  ? bondHolders.error
                  : overallRatings.isError
                    ? overallRatings.error
                    : null
          }
        />
        <div className="mb-3 flex flex-wrap items-center gap-1.5">
          <SectionStatusBadge label="同行排名" status={dataStatus?.shareholder_rankings_status} />
          <SectionStatusBadge
            label="流通快照"
            status={dataStatus?.top_circulating_snapshots_status}
          />
          <SectionStatusBadge label="债券持有人" status={dataStatus?.bond_holders_status} />
          <SectionStatusBadge
            label="机构明细"
            status={dataStatus?.institution_holdings_status}
          />
          <SectionStatusBadge label="综合评分" status={dataStatus?.overall_ratings_status} />
          <span className="ml-auto font-mono text-[10.5px] text-faint">
            未确认字段不猜中文名或单位
          </span>
        </div>
        <div className="grid gap-5 lg:grid-cols-2">
          <section className="min-w-0">
            <h3 className="text-[12.5px] font-semibold text-fg">同行业股东户数排名（ranking）</h3>
            {rankingRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[560px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">行序</th>
                      <th className="py-1 pr-3 font-normal">代码</th>
                      <th className="py-1 pr-3 font-normal">名称</th>
                      <th className="py-1 pr-3 font-normal">市场</th>
                      <th className="py-1 pr-3 text-right font-normal">股东户数</th>
                      <th className="py-1 text-right font-normal">较上期</th>
                    </tr>
                  </thead>
                  <tbody>
                    {rankingRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.peer_code}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{row.row_order}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.peer_code)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.peer_name)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.market)}</td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {formatCount(row.shareholder_count)}
                        </td>
                        <td className="py-1.5 text-right font-mono text-fg">
                          {pct(row.change_pct)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>还没有同行业股东户数排名投影；采集 F10「股东研究（同行业股东户数排名）」后自动生成。</EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-3 lg:border-t-0 lg:border-l lg:pt-0 lg:pl-5">
            <h3 className="text-[12.5px] font-semibold text-fg">十大流通股东快照（top_circulating）</h3>
            {circulatingRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[440px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">报告期</th>
                      <th className="py-1 pr-3 text-right font-normal">总股本</th>
                      <th className="py-1 text-right font-normal">流通股本</th>
                    </tr>
                  </thead>
                  <tbody>
                    {circulatingRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.report_date}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{row.report_date}</td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {num(row.total_shares)}
                        </td>
                        <td className="py-1.5 text-right font-mono text-fg">
                          {num(row.circulating_shares)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>还没有十大流通股东快照投影；采集 F10「股东研究（十大流通股东）」后自动生成。</EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-3 lg:border-t-0 lg:pt-0">
            <h3 className="text-[12.5px] font-semibold text-fg">十大债券持有人（bonds）</h3>
            {bondHolderRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[480px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">债券代码</th>
                      <th className="py-1 pr-3 font-normal">债券名称</th>
                      <th className="py-1 pr-3 text-right font-normal">持有数量</th>
                      <th className="py-1 text-right font-normal">持有比例</th>
                    </tr>
                  </thead>
                  <tbody>
                    {bondHolderRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.row_key}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.bond_code)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.bond_name)}</td>
                        <td className="py-1.5 pr-3 text-right font-mono text-fg">
                          {num(row.holding_count)}
                        </td>
                        <td className="py-1.5 text-right font-mono text-fg">
                          {pct(row.holding_pct)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>还没有债券持有人投影；采集 F10「股东研究（十大债券持有人）」后自动生成。</EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-3 lg:border-t-0 lg:border-l lg:pt-0 lg:pl-5">
            <h3 className="text-[12.5px] font-semibold text-fg">机构持股明细（institution_holdings）</h3>
            <div className="mt-2 flex flex-wrap items-center gap-1.5">
              <span className="text-[11.5px] text-muted">
                该分区未确认字段含义，仅保留在「F10 原始行」只读展示；状态见上方「机构明细」徽章。
              </span>
            </div>
          </section>
        </div>

        <section className="mt-5 min-w-0 border-t border-line-soft pt-4">
          <h3 className="text-[12.5px] font-semibold text-fg">个股综合评分（pf）</h3>
          {ratingRows.length > 0 ? (
            <div className="mt-2 overflow-x-auto">
              <table className="w-full min-w-[980px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                    <th className="py-1 pr-3 font-normal">日期</th>
                    <th className="py-1 pr-3 text-right font-normal">综合得分</th>
                    <th className="py-1 pr-3 text-right font-normal">行业排名</th>
                    <th className="py-1 pr-3 text-right font-normal">市场排名</th>
                    <th className="py-1 pr-3 text-right font-normal">跑赢市场</th>
                    <th className="py-1 pr-3 text-right font-normal">资金</th>
                    <th className="py-1 pr-3 text-right font-normal">基本面</th>
                    <th className="py-1 pr-3 text-right font-normal">新闻</th>
                    <th className="py-1 pr-3 text-right font-normal">题材</th>
                    <th className="py-1 pr-3 font-normal">行业</th>
                    <th className="py-1 font-normal">名称</th>
                  </tr>
                </thead>
                <tbody>
                  {ratingRows.slice(0, 20).map((row) => (
                    <tr
                      key={`${row.as_of_date}-${row.query_key}-${row.source}`}
                      className="border-b border-line-soft/50 last:border-0"
                    >
                      <td className="py-1.5 pr-3 font-mono text-fg">{row.as_of_date}</td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {num(row.total_score)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {rankFraction(row.industry_rank, row.industry_total)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {rankFraction(row.market_rank, row.market_total)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {pct(row.beat_market_pct)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {num(row.capital_score)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {num(row.fundamental_score)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {num(row.news_score)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-fg">
                        {num(row.theme_score)}
                      </td>
                      <td className="py-1.5 pr-3 text-fg">{text(row.industry_name)}</td>
                      <td className="py-1.5 text-fg">{text(row.stock_name)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <EmptyNote>还没有综合评分投影；采集 F10「综合评分（pf）」后自动生成；其他分区仅保留原始行。</EmptyNote>
          )}
        </section>
      </Panel>

      <Panel
        title="资讯研报、监管措施与公告路演"
        hint={`研报 ${formatCount(reportRows.length)} · 监管措施 ${formatCount(supervisionRows.length)} · 财报点评 ${formatCount(financeReviewRows.length)} · 公告 ${formatCount(announcementRows.length)} · 新闻 ${formatCount(newsCacheRows.length)} · 路演 ${formatCount(roadshowRows.length)}`}
        actions={
          <>
            <ExportLink
              label="导出研报"
              dataset="stock-research-reports"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出监管措施"
              dataset="stock-supervision-measures"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出财报点评"
              dataset="stock-finance-reviews"
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出公司公告"
              dataset="stock-news-cache"
              extra={{ kind: "gg" }}
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出公司新闻"
              dataset="stock-news-cache"
              extra={{ kind: "xw" }}
              reversed={reversed}
              exportQuery={exportQuery}
            />
            <ExportLink
              label="导出路演"
              dataset="stock-news-cache"
              extra={{ kind: "ly" }}
              reversed={reversed}
              exportQuery={exportQuery}
            />
          </>
        }
      >
        <ErrorLine
          error={
            researchReports.isError
              ? researchReports.error
              : supervisionMeasures.isError
                ? supervisionMeasures.error
                : financeReviews.isError
                  ? financeReviews.error
                  : announcements.isError
                    ? announcements.error
                    : newsCache.isError
                      ? newsCache.error
                      : roadshows.isError
                        ? roadshows.error
                        : null
          }
        />
        <div className="mb-3 flex flex-wrap items-center gap-1.5">
          <SectionStatusBadge label="研报" status={dataStatus?.research_reports_status} />
          <SectionStatusBadge label="监管措施" status={dataStatus?.supervision_measures_status} />
          <SectionStatusBadge label="财报点评" status={dataStatus?.finance_reviews_status} />
          <SectionStatusBadge label="资讯缓存" status={dataStatus?.news_cache_status} />
        </div>

        <div className="space-y-5">
          <section className="min-w-0">
            <h3 className="text-[12.5px] font-semibold text-fg">研究报告（gsyj）</h3>
            {reportRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[760px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">日期</th>
                      <th className="py-1 pr-3 font-normal">标题</th>
                      <th className="py-1 pr-3 font-normal">评级</th>
                      <th className="py-1 pr-3 font-normal">研究员</th>
                      <th className="py-1 pr-3 font-normal">记录ID</th>
                      <th className="py-1 font-normal">附件</th>
                    </tr>
                  </thead>
                  <tbody>
                    {reportRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.row_key}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.report_date)}</td>
                        <td className="max-w-[320px] truncate py-1.5 pr-3 text-fg" title={row.title ?? undefined}>
                          {text(row.title)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.rating)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.analyst)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.detail_id)}</td>
                        <td className="max-w-[180px] truncate py-1.5 font-mono text-[11px] text-muted">
                          {text(row.attachment)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>还没有研究报告投影；采集 F10「公司资讯研报（gsyj）」后自动生成。</EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">监管措施（jgcs）</h3>
            {supervisionRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[760px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">发布日期</th>
                      <th className="py-1 pr-3 font-normal">对象</th>
                      <th className="py-1 pr-3 font-normal">措施</th>
                      <th className="py-1 pr-3 font-normal">内容</th>
                      <th className="py-1 font-normal">链接</th>
                    </tr>
                  </thead>
                  <tbody>
                    {supervisionRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.row_key}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.publish_date)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.target)}</td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.measure)}</td>
                        <td className="max-w-[320px] truncate py-1.5 pr-3 text-fg" title={row.content ?? undefined}>
                          {text(row.content)}
                        </td>
                        <td className="max-w-[160px] truncate py-1.5 text-[11.5px]">
                          <ExternalLinkOrText href={row.link} />
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>还没有监管措施投影；采集 F10「公司资讯研报（jgcs）」后自动生成。</EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">财报点评（cwfx）</h3>
            {financeReviewRows.length > 0 ? (
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[640px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                      <th className="py-1 pr-3 font-normal">日期</th>
                      <th className="py-1 pr-3 font-normal">标题</th>
                      <th className="py-1 pr-3 font-normal">机构</th>
                      <th className="py-1 pr-3 font-normal">记录ID</th>
                      <th className="py-1 font-normal">正文</th>
                    </tr>
                  </thead>
                  <tbody>
                    {financeReviewRows.slice(0, 20).map((row) => (
                      <tr
                        key={`${row.row_key}-${row.query_key}-${row.source}`}
                        className="border-b border-line-soft/50 last:border-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.review_date)}</td>
                        <td className="max-w-[320px] truncate py-1.5 pr-3 text-fg" title={row.title ?? undefined}>
                          {text(row.title)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{text(row.institution)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">{text(row.detail_id)}</td>
                        <td className="py-1.5">
                          {row.detail_id ? (
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => openDetail("cwfx", row.detail_id ?? "")}
                            >
                              查看正文
                            </Button>
                          ) : (
                            "—"
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyNote>还没有财报点评投影；采集 F10「财报点评（cwfx）」后自动生成。</EmptyNote>
            )}
          </section>

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">公司公告缓存（gg）</h3>
            <NewsCacheList
              rows={announcementRows}
              kind="gg"
              empty="还没有公司公告缓存；采集 F10 公告缓存（gg）后自动生成。"
            />
          </section>

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">公司新闻缓存（xw）</h3>
            <NewsCacheList
              rows={newsCacheRows}
              kind="xw"
              empty="还没有公司新闻缓存；采集 F10 新闻缓存（xw）后自动生成。"
            />
          </section>

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">路演活动缓存（ly）</h3>
            <NewsCacheList
              rows={roadshowRows}
              kind="ly"
              empty="还没有路演活动缓存；采集 F10 路演缓存（ly）后自动生成。"
            />
          </section>
        </div>
        <p className="mt-3 text-[11px] text-faint">
          研报/监管/点评/缓存字段仅采用 docs/methods/F10-公司资讯研报.md 与 F10-新闻公告路演.md 已确认映射；未确认字段保留在原始行 JSON 中。
        </p>
      </Panel>

      <Panel
        title="F10 详情正文"
        hint={
          detailTarget
            ? `${detailTarget.detailType} · 记录 ${detailTarget.recordId} · 读取本地已入库正文，不访问网关`
            : "只读取本地已入库的 f10.detail 正文；详情类型使用后端已确认注册项"
        }
        actions={
          detailTarget ? (
            <ExportLink
              label="导出详情正文"
              dataset="stock-detail-bodies"
              extra={{
                detail_type: detailTarget.detailType,
                record_id: detailTarget.recordId,
              }}
              reversed={reversed}
              exportQuery={exportQuery}
            />
          ) : undefined
        }
      >
        <div className="flex flex-wrap items-end gap-2">
          <label className="text-[11.5px] text-muted">
            详情类型
            <Input
              aria-label="详情类型"
              className="mt-1 h-7 w-32 text-[12px]"
              value={detailTypeInput}
              placeholder="例如 cwfx"
              onChange={(event) => setDetailTypeInput(event.target.value)}
            />
          </label>
          <label className="text-[11.5px] text-muted">
            记录 ID
            <Input
              aria-label="记录 ID"
              className="mt-1 h-7 w-36 text-[12px]"
              value={detailIdInput}
              placeholder="rec_id"
              onChange={(event) => setDetailIdInput(event.target.value)}
            />
          </label>
          <Button
            size="sm"
            variant="outline"
            disabled={!detailTypeInput.trim() || !detailIdInput.trim()}
            onClick={() =>
              setDetailTarget({
                detailType: detailTypeInput.trim(),
                recordId: detailIdInput.trim(),
              })
            }
          >
            读取正文
          </Button>
        </div>
        {detailTarget ? (
          <div className="mt-3 border-t border-line-soft pt-3">
            <div className="flex flex-wrap items-center gap-1.5">
              <Badge tone="run">{detailTarget.detailType}</Badge>
              <Badge>记录 {detailTarget.recordId}</Badge>
              {detail.data?.content_hash && (
                <span className="font-mono text-[10.5px] text-faint">
                  hash {detail.data.content_hash}
                </span>
              )}
              {detail.data?.fetched_at && (
                <span className="ml-auto font-mono text-[10.5px] text-faint">
                  {detail.data.source} · {detail.data.fetched_at}
                </span>
              )}
            </div>
            {detail.isLoading ? (
              <p className="mt-2 text-[12px] text-muted">正在读取正文…</p>
            ) : detail.isError ? (
              <div className="mt-2">
                <ErrorLine error={detail.error} />
              </div>
            ) : detail.data ? (
              <>
                <p className="mt-2 text-[13px] font-medium text-fg">{text(detail.data.title)}</p>
                <pre className="mt-2 max-h-96 overflow-auto whitespace-pre-wrap break-words rounded-[2px] border border-line-soft bg-bg p-2.5 font-mono text-[11.5px] leading-relaxed text-fg">
                  {text(detail.data.content)}
                </pre>
              </>
            ) : null}
          </div>
        ) : (
          <EmptyNote>
            尚未选择详情正文；可在上方输入已确认的详情类型与记录 ID，或在「财报点评」中点击「查看正文」。
          </EmptyNote>
        )}
      </Panel>

      <Panel
        title="F10 原始行与公司动态摘要"
        hint={`原始行 ${formatCount(nonDigestRaw.length)} / 共 ${formatCount(rawTotalCount)} · digest ${formatCount(digestRows.length)} · 仅只读查看`}
        actions={
          <ExportLink
            label="导出原始行"
            dataset="stock-f10-raw-rows"
            reversed={reversed}
            exportQuery={exportQuery}
          />
        }
      >
        <ErrorLine
          error={
            rawRows.isError ? rawRows.error : digest.isError ? digest.error : null
          }
        />
        <div className="mb-3 flex flex-wrap items-center gap-1.5">
          <SectionStatusBadge label="原始行" status={dataStatus?.raw_f10_status} />
          <SectionStatusBadge label="公司摘要" status={dataStatus?.digest_status} />
          {digestSections.map((item) => (
            <Badge key={`${item.entry}-${item.section}`}>
              {`digest ${item.section} · ${item.rows} 行`}
            </Badge>
          ))}
          <span className="ml-auto font-mono text-[10.5px] text-faint">
            仅展示前 {formatCount(rawItems.length)} 条，完整历史可导出 CSV
          </span>
        </div>

        <div className="space-y-5">
          {forecastRemainingRaw.length > 0 && (
            <section className="min-w-0">
              <h3 className="text-[12.5px] font-semibold text-fg">预测与诊断剩余分区（仅原始行）</h3>
              <p className="mt-1 text-[11px] text-faint">
                盈利预测与财务诊断未映射分区字段含义未确认，全部保留原始行 JSON。
              </p>
              <div className="mt-2 space-y-1.5">
                {forecastRemainingRaw.map((row) => (
                  <RawJsonRowView key={rawRowKey(row)} row={row} />
                ))}
              </div>
            </section>
          )}
          {otherRaw.length > 0 && (
            <section className={forecastRemainingRaw.length > 0 ? "min-w-0 border-t border-line-soft pt-4" : "min-w-0"}>
              <h3 className="text-[12.5px] font-semibold text-fg">其他原始行</h3>
              <div className="mt-2 space-y-1.5">
                {otherRaw.map((row) => (
                  <RawJsonRowView key={rawRowKey(row)} row={row} />
                ))}
              </div>
            </section>
          )}
          {forecastRemainingRaw.length === 0 && otherRaw.length === 0 && (
            <EmptyNote>暂无预测、诊断或其他未映射原始行。</EmptyNote>
          )}

          <section className="min-w-0 border-t border-line-soft pt-4">
            <h3 className="text-[12.5px] font-semibold text-fg">公司动态摘要（digest，仅原始行）</h3>
            <p className="mt-1 text-[11px] text-faint">
              digest 各分区字段含义未确认，按原始行保存与展示，不写入资讯文章表。
            </p>
            {digestRows.length > 0 ? (
              <div className="mt-2 space-y-1.5">
                {digestRows.map((row) => (
                  <RawJsonRowView key={rawRowKey(row)} row={row} />
                ))}
              </div>
            ) : (
              <EmptyNote>还没有公司动态摘要原始行；digest 字段未确认，仅保留原始行。</EmptyNote>
            )}
          </section>
        </div>
      </Panel>
    </>
  );
}
