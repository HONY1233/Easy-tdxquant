import { useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useBackfillDecisionFacts } from "@/api/decision";
import type { DecisionFactBackfillStatus } from "@/api/decision";
import { fieldLabel, formatFactValue } from "@/lib/decision";

function formatLocalDate(date: Date): string {
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

function defaultStartDate(): string {
  return formatLocalDate(new Date(Date.now() - 10 * 86_400_000));
}

function defaultEndDate(): string {
  return formatLocalDate(new Date(Date.now() - 86_400_000));
}

function statusLabel(status: DecisionFactBackfillStatus): string {
  switch (status) {
    case "created":
      return "新增";
    case "updated":
      return "更新";
    case "skipped_existing":
      return "跳过（已存在）";
    case "skipped_unavailable":
      return "跳过（数据不可用）";
  }
}

export function FactsBackfillPanel() {
  const mutation = useBackfillDecisionFacts();
  const [startDate, setStartDate] = useState(defaultStartDate);
  const [endDate, setEndDate] = useState(defaultEndDate);
  const [skipExisting, setSkipExisting] = useState(true);
  const result = mutation.data;

  return (
    <Panel
      title="历史回填 T1 事实"
      hint="网关历史指数日线 + F10 涨跌停 + 昨日涨停股日线"
      actions={
        <Button
          type="submit"
          form="facts-backfill-form"
          size="sm"
          disabled={mutation.isPending}
        >
          {mutation.isPending ? "回填中…" : "回填历史"}
        </Button>
      }
    >
      <p className="text-[11.5px] leading-relaxed text-muted">
        仅回填上海今天之前的已收盘历史交易日，单次最多 60 个自然日：读取历史指数日线、F10
        涨跌停明细/概况与昨日涨停股历史日线，按 D27/D36 口径计算并原子写入 market_daily_fact
        与指数日线。
      </p>
      <p className="mt-1 text-[11px] leading-relaxed text-faint">
        历史日期没有完整历史全市场快照/股票池，big_loss_count
        恒留空并报告诊断；不使用当前快照或当前股票列表猜测历史数据。已存在事实默认跳过，避免覆盖本地导入的更完整字段；关闭跳过后才整行覆盖，且历史回填不会补回 big_loss_count。
      </p>

      <form
        id="facts-backfill-form"
        className="mt-3 flex flex-wrap items-end gap-3 rounded-[3px] border border-line-soft px-3 py-2.5"
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate({
            start_date: startDate,
            end_date: endDate,
            skip_existing: skipExisting,
          });
        }}
      >
        <label className="flex flex-col gap-1 text-[10.5px] text-faint">
          开始日期
          <Input
            type="date"
            aria-label="开始日期"
            value={startDate}
            disabled={mutation.isPending}
            className="h-7 text-[12px]"
            onChange={(event) => setStartDate(event.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1 text-[10.5px] text-faint">
          结束日期
          <Input
            type="date"
            aria-label="结束日期"
            value={endDate}
            disabled={mutation.isPending}
            className="h-7 text-[12px]"
            onChange={(event) => setEndDate(event.target.value)}
          />
        </label>
        <label className="flex h-7 items-center gap-1.5 text-[11.5px] text-muted">
          <input
            type="checkbox"
            aria-label="跳过已有事实"
            checked={skipExisting}
            disabled={mutation.isPending}
            onChange={(event) => setSkipExisting(event.target.checked)}
          />
          跳过已有事实
        </label>
      </form>
      {!skipExisting && (
        <p className="mt-2 text-[11px] leading-relaxed text-primary">
          已关闭“跳过已有事实”：本次将整行覆盖区间内已存在的 market_daily_fact，历史回填不会补回
          big_loss_count，原有更完整字段可能被置空。
        </p>
      )}

      <div className="mt-2">
        <ErrorLine error={mutation.error} />
      </div>

      {result && (
        <div
          role="status"
          className="mt-3 space-y-1.5 rounded-[3px] border border-line-soft bg-raised/40 p-2.5 text-[11.5px] leading-relaxed text-muted"
        >
          <p className="font-medium text-fg">
            已回填 {result.start_date} 至 {result.end_date} · 新增 {result.facts_created} / 更新{" "}
            {result.facts_updated} / 跳过 {result.facts_skipped} · 指数日线{" "}
            {result.index_bars_imported} 条
          </p>
          {result.items.map((item) => (
            <div key={item.trade_date} className="border-t border-line-soft/60 pt-1.5">
              <p>
                <span className="font-mono text-fg">{item.trade_date}</span>{" "}
                <span className="text-faint">{statusLabel(item.status)}</span>
                {item.previous_trade_date ? (
                  <span className="text-faint"> · 上一交易日 {item.previous_trade_date}</span>
                ) : null}
                {item.fact ? (
                  <span className="text-muted">
                    {" "}
                    · 上证 {formatFactValue("index_pct", item.fact.index_pct)} · 涨停{" "}
                    {item.fact.limit_up_count ?? "缺失"} / 炸板{" "}
                    {item.fact.broken_count ?? "缺失"} / 跌停{" "}
                    {item.fact.limit_down_count ?? "缺失"}
                  </span>
                ) : null}
              </p>
              {item.missing_core_fields.length > 0 && (
                <p className="text-primary">
                  缺失核心字段：
                  {item.missing_core_fields.map((field) => fieldLabel(field)).join("、")}
                </p>
              )}
              {item.diagnostics.map((line, index) => (
                <p key={`${index}-${line}`} className="text-primary">
                  诊断：{line}
                </p>
              ))}
            </div>
          ))}
          <p className="border-t border-line-soft/60 pt-1.5 text-faint">{result.disclaimer}</p>
        </div>
      )}
    </Panel>
  );
}
