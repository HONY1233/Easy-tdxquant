// 决策台 · 个股只读事实联动：按决策日读取本地已落库 typed/raw 行。
// 只做展示：不触网、不改规则/门控/订单/纸面；没有自动轮询；缺失与仅原始行不补值、不猜字段。
import { useState } from "react";
import type { FormEvent } from "react";
import { ErrorLine, EmptyState, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useDecisionStockContext } from "@/api/decision";
import type {
  DecisionStockContextResponse,
  DecisionStockDiagnostics,
  DecisionStockSection,
  DecisionStockSectionStatus,
} from "@/api/decision";
import { citationLabel, stockCodeValid } from "@/lib/decision";

const SECTION_LABELS: Record<string, string> = {
  profile: "公司概况",
  index_changes: "指数变动",
  valuation: "估值快照",
  financial: "财务指标",
  holders: "股东结构",
  controllers: "实际控制人",
  institutions: "机构持仓",
  rankings: "排名与流通股东",
  governance: "治理与违规",
  guarantees: "担保",
  northbound: "北向持股",
  allotment: "增发获配",
  rating: "个股总评",
  forecast: "盈利预测",
  diagnoses: "财务诊断",
  reports: "研报",
  supervision: "监管措施",
  finance_reviews: "财务点评",
  news: "本地资讯",
};

const STATUS_META: Record<
  DecisionStockSectionStatus,
  { label: string; tone: "ok" | "warn" | "default" }
> = {
  present: { label: "已有事实", tone: "ok" },
  raw_only: { label: "仅原始行", tone: "warn" },
  missing: { label: "缺失", tone: "default" },
};

function sectionLabel(name: string): string {
  return SECTION_LABELS[name] ?? name;
}

function sectionStatusMeta(
  section: DecisionStockSection,
): { label: string; tone: "ok" | "warn" | "default" } {
  if (section.status === "present") return STATUS_META.present;
  if (section.status === "raw_only" || section.raw_only) return STATUS_META.raw_only;
  return STATUS_META.missing;
}

function diagnosticStatusMeta(status: string): {
  label: string;
  tone: "ok" | "warn" | "default";
} {
  if (status === "observed") return { label: "已观察", tone: "ok" };
  if (status === "raw_only") return { label: "仅原始行", tone: "warn" };
  return { label: "未知/缺失", tone: "default" };
}

function FactSection({ section }: { section: DecisionStockSection }) {
  const meta = sectionStatusMeta(section);
  const rawOnly = meta.label === "仅原始行";
  return (
    <li
      className="rounded-[3px] border border-line-soft bg-raised/20 px-2.5 py-2"
      data-section={section.section}
      data-status={rawOnly ? "raw_only" : section.status}
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[12px] font-medium text-fg">{sectionLabel(section.section)}</span>
        <span className="font-mono text-[10px] text-faint">{section.section}</span>
        <Badge tone={meta.tone}>{meta.label}</Badge>
        <span className="ml-auto font-mono text-[10.5px] text-faint">
          共 {section.total_rows} 条
        </span>
      </div>

      {section.status === "present" && section.items.length > 0 ? (
        <ul className="mt-1.5 space-y-1.5">
          {section.items.map((item) => (
            <li
              key={item.citation}
              className="border-t border-line-soft/60 pt-1.5 first:border-t-0 first:pt-0"
            >
              <div className="flex flex-wrap items-center gap-1.5">
                <span
                  title={item.citation}
                  className="inline-flex rounded-[2px] border border-line-soft px-1.5 font-mono text-[10px] text-primary"
                >
                  {citationLabel(item.citation)}
                </span>
                {item.date && (
                  <span className="font-mono text-[10px] text-faint">{item.date}</span>
                )}
                <span className="font-mono text-[10px] text-faint" title={item.citation}>
                  {item.citation}
                </span>
              </div>
              <p className="mt-0.5 text-[11.5px] leading-relaxed text-fg">{item.text}</p>
              <p className="mt-0.5 font-mono text-[10px] text-faint">
                source={item.source || "unknown"} · fetched_at={item.fetched_at ?? "unknown"} · run_id=
                {item.run_id ?? "unknown"}
              </p>
            </li>
          ))}
        </ul>
      ) : rawOnly ? (
        <p className="mt-1.5 text-[11.5px] leading-relaxed text-warn">
          仅有未映射原始行，未生成 typed 事实；不猜测字段、标签或单位。
        </p>
      ) : (
        <p className="mt-1.5 text-[11.5px] leading-relaxed text-muted">
          缺失：本地无已落库 typed 事实（不补值）。
        </p>
      )}
      {section.note && section.status === "present" && (
        <p className="mt-1 text-[10.5px] text-faint">{section.note}</p>
      )}
    </li>
  );
}

function DiagnosticsBlock({ diagnostics }: { diagnostics: DecisionStockDiagnostics }) {
  return (
    <div className="mt-2 rounded-[3px] border border-line-soft px-2.5 py-2">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[12px] font-medium text-fg">个股只读诊断</span>
        <Badge tone="run">diagnostic_only=true</Badge>
        <span className="font-mono text-[10px] text-faint">
          {diagnostics.rule_version} · {diagnostics.param_version}
        </span>
      </div>
      <p className="mt-1 text-[10.5px] leading-relaxed text-faint">
        版本化确定性观察事实，仅用于展示与证据引用；不影响规则、硬门、订单、纸面或回放。
      </p>
      <ul className="mt-1.5 space-y-1" aria-label="个股只读诊断规则">
        {diagnostics.rules.map((rule) => {
          const meta = diagnosticStatusMeta(rule.status);
          return (
            <li key={rule.rule_id} className="border-t border-line-soft/60 pt-1 first:border-t-0 first:pt-0">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-mono text-[10.5px] text-fg">{rule.rule_id}</span>
                <span className="text-[11.5px] text-fg">{rule.name}</span>
                <Badge tone={meta.tone}>{meta.label}</Badge>
                {rule.missing_inputs.length > 0 && (
                  <span className="ml-auto font-mono text-[10px] text-faint">
                    缺失输入：{rule.missing_inputs.join("、")}
                  </span>
                )}
              </div>
              {rule.summary && (
                <p className="mt-0.5 text-[11px] leading-relaxed text-muted">{rule.summary}</p>
              )}
            </li>
          );
        })}
      </ul>
      {diagnostics.missing_inputs.length > 0 && (
        <p className="mt-1.5 font-mono text-[10px] text-faint">
          缺失输入汇总：{diagnostics.missing_inputs.join("、")}
        </p>
      )}
    </div>
  );
}

function StockContextView({ data }: { data: DecisionStockContextResponse }) {
  const present = data.sections.filter((section) => section.status === "present").length;
  const rawOnly = data.sections.filter(
    (section) => section.status === "raw_only" || section.raw_only,
  ).length;
  const missing = data.sections.filter(
    (section) => section.status === "missing" && !section.raw_only,
  ).length;

  return (
    <div className="mt-3 space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <Badge tone="run">{data.code}</Badge>
        <span className="font-mono text-[11px] text-muted">as_of {data.as_of_date}</span>
        <Badge>read_only=true</Badge>
        <Badge>local_only=true</Badge>
        {data.policy.diagnostic_only && <Badge>diagnostic_only=true</Badge>}
        <Badge>orders=false</Badge>
        <span className="ml-auto font-mono text-[10px] text-faint">{data.context_version}</span>
      </div>

      <p className="text-[11px] leading-relaxed text-muted">{data.availability.rule}</p>

      <div className="flex flex-wrap gap-1.5 text-[10.5px]">
        <Badge tone="ok">已有事实 {present} 区</Badge>
        <Badge tone={rawOnly > 0 ? "warn" : "default"}>仅原始行 {rawOnly} 区</Badge>
        <Badge tone={missing > 0 ? "warn" : "default"}>缺失 {missing} 区</Badge>
        <Badge>原始行 {data.raw_rows_count} 条</Badge>
        <Badge>引用 {data.citations.length} 条</Badge>
      </div>

      {data.missing_sections.length > 0 && (
        <div className="rounded-[3px] border border-line-soft bg-raised/20 px-2.5 py-1.5 text-[11px] leading-relaxed text-muted">
          缺失分区（不补值）：{data.missing_sections.map(sectionLabel).join("、")}
        </div>
      )}
      {data.raw_only_sections.length > 0 && (
        <div className="rounded-[3px] border border-warn/35 bg-warn/10 px-2.5 py-1.5 text-[11px] leading-relaxed text-warn">
          仅有未映射原始行（不猜字段/标签/单位）：{data.raw_only_sections.map(sectionLabel).join("、")}
        </div>
      )}

      <ul className="space-y-1.5" aria-label="个股事实分区">
        {data.sections.map((section) => (
          <FactSection key={section.section} section={section} />
        ))}
      </ul>

      {data.raw_sections.length > 0 && (
        <details className="rounded-[3px] border border-line-soft px-2.5 py-2">
          <summary className="cursor-pointer text-[11.5px] text-muted">
            原始行分区（{data.raw_sections.length} 个分区 / {data.raw_rows_count} 行）
          </summary>
          <ul className="mt-1.5 space-y-1">
            {data.raw_sections.map((raw) => (
              <li
                key={`${raw.entry}-${raw.section}`}
                className="flex flex-wrap items-center gap-2 border-t border-line-soft/60 pt-1 font-mono text-[10.5px] text-faint first:border-t-0 first:pt-0"
              >
                <span className="text-fg">{raw.entry}</span>
                <Badge>section {raw.section}</Badge>
                <span className="ml-auto">{raw.rows} 行</span>
              </li>
            ))}
          </ul>
        </details>
      )}

      <DiagnosticsBlock diagnostics={data.diagnostics} />

      <p className="text-[10.5px] leading-relaxed text-faint">{data.disclaimer}</p>
    </div>
  );
}

export function StockFactsPanel({
  date,
  initialCode = "",
}: {
  date: string;
  initialCode?: string;
}) {
  const [codeInput, setCodeInput] = useState(initialCode);
  const [activeCode, setActiveCode] = useState(initialCode);
  const [validation, setValidation] = useState<string | null>(null);
  const context = useDecisionStockContext(activeCode || null, date || undefined);

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmed = codeInput.trim();
    if (!stockCodeValid(trimmed)) {
      setValidation("请输入 6 位股票代码（可带 sh/sz/bj 前缀）");
      return;
    }
    setValidation(null);
    if (trimmed === activeCode) {
      void context.refetch();
    } else {
      setActiveCode(trimmed);
    }
  };

  return (
    <Panel
      title="个股只读事实"
      hint="按决策日关联本地已落库 typed/raw 行 · 不触网 · 不新增轮询"
      actions={<Badge tone="run">只读资料 · 不改规则/门控/订单/纸面</Badge>}
    >
      <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
        输入股票代码后按当前决策日读取本地已落库事实：业务日期与抓取日期均不晚于决策日才可见；缺失与仅原始行显式标记，不补值、不猜字段/标签/单位；
        不改变规则、门控、订单、纸面或回放，也不构成投资建议。
      </div>

      <form onSubmit={submit} className="mt-3 flex flex-wrap items-end gap-2">
        <div>
          <label htmlFor="decision-stock-code" className="mb-1 block text-[11px] text-faint">
            个股代码
          </label>
          <Input
            id="decision-stock-code"
            value={codeInput}
            onChange={(event) => setCodeInput(event.target.value)}
            maxLength={12}
            placeholder="如 000034"
            aria-describedby="decision-stock-hint"
            className="w-[150px] font-mono"
          />
        </div>
        <Button type="submit" size="sm" disabled={context.isFetching || !codeInput.trim()}>
          {context.isFetching ? "读取中…" : "查看个股事实"}
        </Button>
        {activeCode && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => void context.refetch()}
            disabled={context.isFetching}
          >
            刷新
          </Button>
        )}
        <p id="decision-stock-hint" className="ml-auto text-[11px] text-faint">
          {date ? `决策日 ${date}` : "未指定决策日时取最新交易日"}
        </p>
      </form>

      {validation && (
        <p role="alert" className="mt-2 text-[11.5px] text-up">
          {validation}
        </p>
      )}

      {context.isLoading && activeCode && (
        <div className="mt-3 space-y-2">
          <Skeleton className="h-5 w-56" />
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      )}

      {context.isError && (
        <div className="mt-3">
          <ErrorLine error={context.error} />
        </div>
      )}

      {context.data && <StockContextView data={context.data} />}

      {!activeCode && !context.isError && (
        <div className="mt-2">
          <EmptyState
            title="未选择个股"
            hint="输入 6 位代码并点击「查看个股事实」；仅在点击后读取一次，不自动轮询。"
          />
        </div>
      )}
    </Panel>
  );
}
