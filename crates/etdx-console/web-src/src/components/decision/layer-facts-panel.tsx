import { useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useImportLayerFacts, useLayerFacts } from "@/api/decision";

const EXAMPLE = JSON.stringify(
  {
    source: "manual-json",
    themes: [
      {
        trade_date: "2026-04-02",
        theme_code: "2817",
        theme_name: "跨境支付CIPS",
        member_count: 18,
        limit_up_count: 4,
        lianban_count: 2,
        highest_ladder_level: 3,
        total_seal_amount: 58000000,
        turnover_wan_yi: 0.42,
        limit_up_reason: "政策催化"
      }
    ],
    stock_limits: [
      {
        trade_date: "2026-04-02",
        code: "600001",
        theme_code: "2817",
        limit_status: "sealed",
        limit_streak: 3,
        ladder_level: 3,
        limit_up_count: 4,
        seal_amount: 12000000,
        seal_to_float: 2.4,
        year_limit_up_days: 9,
        alignment: "same_day"
      }
    ],
    new_high_leaders: [
      {
        trade_date: "2026-04-02",
        board_code: "880001",
        board_name: "示例板块",
        new_high_member_count: 7,
        turnover_wan_yi: 1.25,
        leader_code: "600001",
        leader_name: "示例股"
      }
    ]
  },
  null,
  2,
);

function valueOrDash(value: number | null | undefined): string {
  return value === null || value === undefined ? "—" : String(value);
}

function missingSummary(label: string, counts: Record<string, number>): string | null {
  const entries = Object.entries(counts);
  if (entries.length === 0) return null;
  return `${label}缺失字段计数：${entries.map(([key, count]) => `${key}×${count}`).join("、")}`;
}

export function LayerFactsPanel() {
  const [date, setDate] = useState("");
  const validDate = /^\d{4}-\d{2}-\d{2}$/.test(date) ? date : "";
  const layers = useLayerFacts(validDate || undefined);
  const mutation = useImportLayerFacts();
  const [text, setText] = useState("");
  const [parseError, setParseError] = useState<string | null>(null);
  const result = mutation.data;
  const data = layers.data;

  const handleImport = () => {
    setParseError(null);
    mutation.reset();
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch (error) {
      setParseError(`JSON 解析失败：${error instanceof Error ? error.message : "格式错误"}`);
      return;
    }
    if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
      setParseError("JSON 顶层必须是对象，例如 { \"themes\": [...] }");
      return;
    }
    mutation.mutate(parsed as Record<string, unknown>);
  };

  const missingLines = data
    ? [
        missingSummary("题材", data.missing_fields.themes),
        missingSummary("个股涨停", data.missing_fields.stock_limits),
        missingSummary("百日新高板块", data.missing_fields.new_high_leaders),
      ].filter((line): line is string => line !== null)
    : [];

  return (
    <Panel
      title="T2–T4 分层事实"
      hint="题材 / 个股涨停 / 百日新高板块 · 本地显式导入"
      actions={
        <Badge tone="default">规则诊断 v1 已就绪（未接动作许可）</Badge>
      }
    >
      <p className="text-[11.5px] leading-relaxed text-muted">
        T2–T4 分层事实（正式 v1 列集，schema v22）：仅把显式提供的题材日事实、个股涨停日事实与百日新高板块日事实写入本地库并写审计；不推导/不补造缺失字段，不存阶段/梯队/集群角色等规则状态，不改规则/参数/门控，不调用外部模型、不下单。网关 helper 实测超时且部分字段无可靠来源，因此本面板只提供本地 JSON 导入与只读展示；规则诊断见下方面板。
      </p>

      <div className="mt-3 flex flex-wrap items-end gap-3 rounded-[3px] border border-line-soft px-3 py-2.5">
        <label className="flex flex-col gap-1 text-[10.5px] text-faint">
          查看日期
          <Input
            type="date"
            aria-label="分层事实日期"
            value={date}
            className="h-7 text-[12px]"
            onChange={(event) => setDate(event.target.value)}
          />
        </label>
        <span className="pb-1 text-[10.5px] text-faint">留空显示最新已存日期</span>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => void layers.refetch()}
          disabled={layers.isFetching}
        >
          {layers.isFetching ? "刷新中…" : "刷新"}
        </Button>
      </div>
      <ErrorLine error={layers.error} />
      {data && (
        <div role="status" className="mt-2 space-y-1.5 rounded-[3px] border border-line-soft bg-raised/40 p-2.5 text-[11.5px] leading-relaxed text-muted">
          <p className="font-medium text-fg">
            {data.trade_date ? `交易日 ${data.trade_date}` : "尚无分层事实"} · 题材{" "}
            {data.counts.themes} / 个股涨停 {data.counts.stock_limits} / 百日新高板块{" "}
            {data.counts.new_high_leaders}
          </p>
          {missingLines.map((line) => (
            <p key={line} className="text-primary">
              {line}
            </p>
          ))}
          {data.themes.length > 0 && (
            <div className="overflow-x-auto">
              <p className="mt-1 text-faint">T2 题材日事实（前 10 条）</p>
              <table className="mt-1 w-full border-collapse text-left text-[10.5px]">
                <thead>
                  <tr className="border-b border-line-soft text-faint">
                    <th className="py-1 pr-2">代码</th>
                    <th className="py-1 pr-2">题材</th>
                    <th className="py-1 pr-2">成员</th>
                    <th className="py-1 pr-2">涨停</th>
                    <th className="py-1 pr-2">连板</th>
                    <th className="py-1 pr-2">最高板</th>
                    <th className="py-1 pr-2">成交额(万亿)</th>
                    <th className="py-1">涨停原因</th>
                  </tr>
                </thead>
                <tbody>
                  {data.themes.slice(0, 10).map((row) => (
                    <tr key={`${row.trade_date}-${row.theme_code}`} className="border-b border-line-soft/50">
                      <td className="py-1 pr-2 font-mono">{row.theme_code}</td>
                      <td className="py-1 pr-2">{row.theme_name}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.member_count)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.limit_up_count)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.lianban_count)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.highest_ladder_level)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.turnover_wan_yi)}</td>
                      <td className="py-1">{row.limit_up_reason ?? "—"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {data.stock_limits.length > 0 && (
            <div className="overflow-x-auto">
              <p className="mt-1 text-faint">T3 个股涨停日事实（前 10 条）</p>
              <table className="mt-1 w-full border-collapse text-left text-[10.5px]">
                <thead>
                  <tr className="border-b border-line-soft text-faint">
                    <th className="py-1 pr-2">代码</th>
                    <th className="py-1 pr-2">题材</th>
                    <th className="py-1 pr-2">状态</th>
                    <th className="py-1 pr-2">连板</th>
                    <th className="py-1 pr-2">高度</th>
                    <th className="py-1 pr-2">统计期涨停</th>
                    <th className="py-1 pr-2">封单额</th>
                    <th className="py-1 pr-2">封流比</th>
                    <th className="py-1">对齐</th>
                  </tr>
                </thead>
                <tbody>
                  {data.stock_limits.slice(0, 10).map((row) => (
                    <tr key={`${row.trade_date}-${row.code}`} className="border-b border-line-soft/50">
                      <td className="py-1 pr-2 font-mono">{row.code}</td>
                      <td className="py-1 pr-2">{row.theme_code ?? "—"}</td>
                      <td className="py-1 pr-2">{row.limit_status}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.limit_streak)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.ladder_level)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.limit_up_count)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.seal_amount)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.seal_to_float)}</td>
                      <td className="py-1">{row.alignment ?? "—"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {data.new_high_leaders.length > 0 && (
            <div className="overflow-x-auto">
              <p className="mt-1 text-faint">T4 百日新高板块日事实（前 10 条）</p>
              <table className="mt-1 w-full border-collapse text-left text-[10.5px]">
                <thead>
                  <tr className="border-b border-line-soft text-faint">
                    <th className="py-1 pr-2">板块代码</th>
                    <th className="py-1 pr-2">板块</th>
                    <th className="py-1 pr-2">新高成员</th>
                    <th className="py-1 pr-2">成交额(万亿)</th>
                    <th className="py-1 pr-2">龙头</th>
                  </tr>
                </thead>
                <tbody>
                  {data.new_high_leaders.slice(0, 10).map((row) => (
                    <tr key={`${row.trade_date}-${row.board_code}`} className="border-b border-line-soft/50">
                      <td className="py-1 pr-2 font-mono">{row.board_code}</td>
                      <td className="py-1 pr-2">{row.board_name}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.new_high_member_count)}</td>
                      <td className="py-1 pr-2">{valueOrDash(row.turnover_wan_yi)}</td>
                      <td className="py-1">{row.leader_code ? `${row.leader_name ?? ""} ${row.leader_code}`.trim() : "—"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <p className="text-faint">{data.disclaimer}</p>
        </div>
      )}

      <div className="mt-3 border-t border-line-soft pt-3">
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            onClick={handleImport}
            disabled={mutation.isPending || text.trim().length === 0}
          >
            {mutation.isPending ? "导入中…" : "导入 T2–T4 事实"}
          </Button>
          <span className="text-[10.5px] text-faint">
            顶层支持 themes / stock_limits / new_high_leaders，至少一项；缺失字段可留空或省略。
          </span>
        </div>
        <label htmlFor="decision-layer-facts-json" className="mt-2 block text-[11px] text-faint">
         分层事实 JSON
        </label>
        <textarea
          id="decision-layer-facts-json"
          value={text}
          onChange={(event) => setText(event.target.value)}
          rows={9}
          spellCheck={false}
          placeholder={EXAMPLE}
          className="mt-1 w-full resize-y rounded-[3px] border border-line bg-bg px-2.5 py-2 font-mono text-[11.5px] leading-relaxed text-fg outline-none focus:border-muted"
        />
        <p className="mt-1 text-[10.5px] leading-relaxed text-faint">
日期 YYYY-MM-DD；计数非负，金额/比率非负有限；stock_limits 可选 theme_code 用于分题材梯队规则；limit_status 为 sealed / touched / none / unknown；alignment 为 same_day / previous_trading_day / stats_row_missing / stats_date_unaligned；leader_name 提供时须同时提供 leader_code；available_at 默认交易日 07:00Z，captured_at 默认当前时间且不能早于 available_at。
        </p>
        <ErrorLine error={parseError ?? mutation.error} />
        {result && (
          <div role="status" className="mt-2 rounded-[3px] border border-line-soft bg-raised/40 p-2.5 text-[11.5px] leading-relaxed text-muted">
            <p className="font-medium text-fg">
              已导入分层事实：题材 {result.themes_imported}（新增 {result.themes_created}，更新{" "}
              {result.themes_updated}）、个股涨停 {result.stock_limits_imported}（新增{" "}
              {result.stock_limits_created}，更新 {result.stock_limits_updated}）、百日新高板块{" "}
              {result.new_high_leaders_imported}（新增 {result.new_high_leaders_created}，更新{" "}
              {result.new_high_leaders_updated}）
            </p>
            {result.trade_dates.length > 0 && <p className="mt-1">交易日：{result.trade_dates.join("、")}</p>}
            <p className="mt-1 text-faint">{result.disclaimer}</p>
          </div>
        )}
        <details className="mt-2 rounded-[3px] border border-line-soft bg-raised/30 p-2.5">
          <summary className="cursor-pointer text-[11.5px] text-muted">展开 JSON 格式示例</summary>
          <pre className="mt-2 overflow-x-auto whitespace-pre-wrap font-mono text-[10.5px] leading-relaxed text-muted">
            {EXAMPLE}
          </pre>
        </details>
      </div>
    </Panel>
  );
}
