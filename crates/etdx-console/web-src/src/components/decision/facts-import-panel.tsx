import { useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Button } from "@/components/ui/button";
import { useImportDecisionFacts } from "@/api/decision";

const EXAMPLE = JSON.stringify(
  {
    source: "manual-json",
    facts: [
      {
        trade_date: "2026-04-02",
        up_count: 1052,
        down_count: 4378,
        limit_up_count: 32,
        limit_down_count: 16,
        broken_count: 21,
        broken_rate: 39.62,
        promotion_1to2: 0.38,
        promotion_2to3: 0.32,
        prev_limit_premium: 1.2,
        prev_lianban_premium: 2.1,
        max_ladder_height: 5,
        big_loss_count: 28,
        turnover_wan_yi: 1.8,
        index_pct: -0.74,
        data_version: "manual-2026-04-02",
        source_run_ids: "manual"
      }
    ],
    index_bars: [
      {
        trade_date: "2026-04-02",
        high: 3072.0,
        low: 3040.0,
        close: 3050.0
      }
    ]
  },
  null,
  2,
);

export function FactsImportPanel() {
  const [text, setText] = useState("");
  const [parseError, setParseError] = useState<string | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const mutation = useImportDecisionFacts();
  const result = mutation.data;

  const handleFile = async (file: File | undefined) => {
    setFileError(null);
    if (!file) return;
    try {
      const content = await file.text();
      setText(content);
      setParseError(null);
      mutation.reset();
    } catch {
      setFileError("读取 JSON 文件失败，请检查文件后重试");
    }
  };

  const handleImport = () => {
    setParseError(null);
    setFileError(null);
    mutation.reset();
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch (error) {
      setParseError(`JSON 解析失败：${error instanceof Error ? error.message : "格式错误"}`);
      return;
    }
    if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
      setParseError("JSON 顶层必须是对象，例如 { \"facts\": [...] }");
      return;
    }
    mutation.mutate(parsed as Record<string, unknown>);
  };

  return (
    <Panel
      title="导入 T1 事实 JSON"
      hint="本地导入 · 写事实/指数日线与审计"
      actions={
        <Button
          size="sm"
          onClick={handleImport}
          disabled={mutation.isPending || text.trim().length === 0}
        >
          {mutation.isPending ? "导入中…" : "导入事实"}
        </Button>
      }
    >
      <p className="text-[11.5px] leading-relaxed text-muted">
        T1 事实本地导入：仅把显式提供的市场日事实与 sh000001 指数日线写入本地库并写审计；不推导/不补造缺失字段，不改规则/参数/门控，不调用外部模型，不下单。
      </p>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        <label
          className="inline-flex h-7 cursor-pointer items-center rounded-[3px] border border-line bg-raised px-2.5 text-xs text-fg hover:border-muted"
          htmlFor="decision-facts-file"
        >
          选择 JSON 文件
        </label>
        <input
          id="decision-facts-file"
          type="file"
          accept=".json,application/json"
          className="sr-only"
          onChange={(event) => {
            void handleFile(event.target.files?.[0]);
            event.target.value = "";
          }}
        />
        <span className="text-[11px] text-faint">
          或在下方粘贴对象：facts 与 index_bars 至少一项；缺失字段留空，不要用 0 猜测。
        </span>
      </div>
      <label htmlFor="decision-facts-json" className="mt-3 block text-[11px] text-faint">
        事实 JSON
      </label>
      <textarea
        id="decision-facts-json"
        value={text}
        onChange={(event) => setText(event.target.value)}
        rows={9}
        spellCheck={false}
        placeholder={EXAMPLE}
        aria-describedby="decision-facts-hint"
        className="mt-1 w-full resize-y rounded-[3px] border border-line bg-bg px-2.5 py-2 font-mono text-[11.5px] leading-relaxed text-fg outline-none focus:border-muted"
      />
      <p id="decision-facts-hint" className="mt-1 text-[10.5px] leading-relaxed text-faint">
        每行事实必须含 trade_date（YYYY-MM-DD）；数值字段范围：broken_rate 0–100、promotion_1to2/2to3 0–1、heat_synthetic 0–100、计数非负。available_at 未给出时默认交易日 07:00Z；captured_at 默认当前时间；两者必须为 UTC ISO 时间。
      </p>

      <ErrorLine error={fileError ?? parseError ?? mutation.error} />

      {result && (
        <div
          role="status"
          className="mt-3 rounded-[3px] border border-line-soft bg-raised/40 p-2.5 text-[11.5px] leading-relaxed text-muted"
        >
          <p className="font-medium text-fg">
            已导入 {result.facts_imported} 条市场事实（新增 {result.facts_created}，更新{" "}
            {result.facts_updated}）、指数日线 {result.index_bars_imported} 条。
          </p>
          {result.trade_dates.length > 0 && (
            <p className="mt-1">交易日：{result.trade_dates.join("、")}</p>
          )}
          {result.index_dates.length > 0 && (
            <p className="mt-1">指数日线日期：{result.index_dates.join("、")}</p>
          )}
          {result.same_day_unavailable.length > 0 && (
            <p className="mt-1 text-primary">
              以下日期的 available_at 晚于当日 07:00Z，不会参与当日决策：
              {result.same_day_unavailable.join("、")}
            </p>
          )}
          {result.missing_core_by_date.length > 0 && (
            <div className="mt-1 text-primary">
              {result.missing_core_by_date.map((item) => (
                <p key={item.trade_date}>
                  {item.trade_date} 缺失核心字段：{item.missing_core_fields.join("、")}
                </p>
              ))}
            </div>
          )}
          <p className="mt-1 text-faint">{result.disclaimer}</p>
        </div>
      )}

      <details className="mt-3 rounded-[3px] border border-line-soft bg-raised/30 p-2.5">
        <summary className="cursor-pointer text-[11.5px] text-muted">展开 JSON 格式示例</summary>
        <pre className="mt-2 overflow-x-auto whitespace-pre-wrap font-mono text-[10.5px] leading-relaxed text-muted">
          {EXAMPLE}
        </pre>
      </details>
    </Panel>
  );
}
