import { useState } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  streamResearch,
  useCompareResearch,
  useCreateResearch,
  useResearchDetail,
  useResearchList,
} from "@/api/decision";
import type {
  DecisionContextSummary,
  ResearchClaimItem,
  ResearchCompareResponse,
  ResearchCompareSide,
  ResearchDetail,
  ResearchRoleEvent,
  ResearchRun,
  ResearchStreamMeta,
} from "@/api/decision";
import { parseStockCodes, shortDigest } from "@/lib/decision";
import { BriefsPanel } from "@/components/decision/briefs-panel";
import { StockFactsPanel } from "@/components/decision/stock-facts-panel";
import { AiProviderBar } from "@/components/decision/ai-provider-bar";
import { formatDateTime } from "@/lib/format";

function claimTypeLabel(value: string): string {
  switch (value) {
    case "observation":
      return "观察";
    case "rule_explanation":
      return "规则解释";
    case "counter_review":
      return "反方复核";
    case "checklist":
      return "核对清单";
    default:
      return value;
  }
}

function verdictLabel(value: string): string {
  switch (value) {
    case "supported":
      return "引用校验通过";
    case "unsupported":
      return "未通过（已剔除正文）";
    case "unchecked":
      return "未校验";
    default:
      return value;
  }
}

function verdictTone(value: string): "default" | "ok" | "err" | "run" | "warn" {
  if (value === "supported") return "ok";
  if (value === "unsupported") return "err";
  if (value === "unchecked") return "warn";
  return "default";
}

function statusTone(value: string): "default" | "ok" | "err" | "run" | "warn" {
  if (value === "succeeded") return "ok";
  if (value === "failed") return "err";
  if (value === "running") return "run";
  if (value === "partial") return "warn";
  return "default";
}

function citationLabel(raw: string): string {
  if (raw.startsWith("rule:")) return `规则 ${raw.slice(5)}`;
  if (raw.startsWith("field:")) return `字段 ${raw.slice(6)}`;
  if (raw.startsWith("gate:")) return `硬门 ${raw.slice(5)}`;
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

function ClaimItem({ claim }: { claim: ResearchClaimItem }) {
  return (
    <li className="rounded-[4px] border border-line bg-bg/40 px-3.5 py-3">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-[11px] text-faint">#{claim.seq}</span>
        <span className="text-[12px] text-fg">{claimTypeLabel(claim.claim_type)}</span>
        <span className="ml-auto">
          <Badge tone={verdictTone(claim.verdict)}>{verdictLabel(claim.verdict)}</Badge>
        </span>
      </div>
      <p className="mt-1 text-[12px] leading-relaxed text-fg">{claim.text}</p>
      <div className="mt-1.5 flex flex-wrap gap-1">
        {claim.citations.map((citation) => (
          <span
            key={citation}
            title={citation}
            className="inline-flex rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-muted"
          >
            {citationLabel(citation)}
          </span>
        ))}
      </div>
    </li>
  );
}

function ResearchDetailView({ detail }: { detail: ResearchDetail }) {
  const { run, report } = detail;
  const externalModel = detail.policy.external_model;
  return (
    <Panel
      title="研判稿"
      hint={`${run.trade_date} · ${run.provider}`}
      actions={
        <div className="flex flex-wrap items-center gap-1.5">
          <Badge tone={statusTone(run.status)}>{run.status === "succeeded" ? "已生成" : run.status}</Badge>
          <Badge tone="run">提交 {detail.claim_counts.supported}/{detail.claim_counts.total} 通过</Badge>
        </div>
      }
    >
      <div className="space-y-3">
        <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
          {externalModel
            ? "外部模型解释稿：仅基于本地规则上下文生成，输出已通过引用与政策校验；不改规则/参数/门控/事实，不构成投资建议，不下单。"
            : "本地离线解释稿：未调用外部模型；只解释规则结果与证据缺口，不改规则/参数/门控/事实，不构成投资建议，不下单。"}
        </div>

        {report ? (
          <>
            <div>
              <h3 className="text-[14px] font-semibold text-fg">{report.title}</h3>
              <p className="mt-1 text-[12.5px] leading-relaxed text-muted">{report.summary}</p>
            </div>

            <dl className="grid gap-x-6 gap-y-1 text-[11.5px] sm:grid-cols-2">
              <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
                <dt className="text-faint">生成时间</dt>
                <dd className="font-mono text-fg">{formatDateTime(run.created_at)}</dd>
              </div>
              <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
                <dt className="text-faint">规则 / 参数版本</dt>
                <dd className="font-mono text-fg">
                  {run.rule_version} · {run.param_version}
                </dd>
              </div>
              <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
                <dt className="text-faint">决策摘要</dt>
                <dd className="font-mono text-fg" title={run.decision_digest}>
                  {shortDigest(run.decision_digest)}
                </dd>
              </div>
              <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
                <dt className="text-faint">Provider</dt>
                <dd className="font-mono text-fg">
                  {run.provider} · external_model={String(detail.policy.external_model)}
                </dd>
              </div>
            </dl>

            <section>
              <h4 className="mb-1.5 text-[12px] font-semibold text-fg">
                结构化声明 <span className="font-normal text-faint">（{detail.claims.length} 条）</span>
              </h4>
              {detail.claims.length === 0 ? (
                <p className="text-[11.5px] text-muted">本次没有生成声明。</p>
              ) : (
                <ul className="grid gap-2.5 md:grid-cols-2">
                  {detail.claims.map((claim) => (
                    <ClaimItem key={claim.id} claim={claim} />
                  ))}
                </ul>
              )}
            </section>

            <section>
              <h4 className="mb-1.5 text-[12px] font-semibold text-fg">执行步骤与工具轨迹</h4>
              <div className="grid gap-3 lg:grid-cols-2">
                <ol className="space-y-1.5">
                  {detail.steps.map((step) => (
                    <li key={step.id} className="flex items-start gap-2 text-[11.5px] leading-relaxed">
                      <span className="font-mono text-faint">{step.seq}.</span>
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="font-mono text-[11px] text-fg">{step.kind}</span>
                          <Badge tone={statusTone(step.status)}>{step.status}</Badge>
                        </div>
                        <p className="text-muted">{step.summary}</p>
                      </div>
                    </li>
                  ))}
                </ol>
                <ul className="space-y-1.5">
                  {detail.tool_calls.map((call) => (
                    <li key={call.id} className="rounded-[3px] border border-line-soft px-2.5 py-1.5 text-[11.5px]">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-mono text-[11px] text-fg">{call.tool}</span>
                        <Badge tone={statusTone(call.status)}>{call.status}</Badge>
                        <span className="ml-auto font-mono text-[10.5px] text-faint" title={call.result_digest ?? ""}>
                          {call.result_digest ? shortDigest(call.result_digest) : "无结果摘要"}
                        </span>
                      </div>
                      <p className="mt-0.5 font-mono text-[10.5px] break-all text-faint">
                        {JSON.stringify(call.args)}
                      </p>
                    </li>
                  ))}
                </ul>
              </div>
            </section>

            <details className="rounded-[3px] border border-line-soft px-3 py-2">
              <summary className="cursor-pointer text-[11.5px] text-muted">查看报告正文</summary>
              <p className="mt-2 text-[12px] leading-relaxed whitespace-pre-wrap text-muted">{report.body}</p>
            </details>
            <p className="text-[11px] leading-relaxed text-faint">{report.disclaimer}</p>
          </>
        ) : (
          <p className="text-[11.5px] text-muted">该运行没有报告内容。</p>
        )}
      </div>
    </Panel>
  );
}

function RunRow({
  run,
  active,
  onSelect,
}: {
  run: ResearchRun;
  active: boolean;
  onSelect: () => void;
}) {
  return (
    <li>
      <button
        type="button"
        onClick={onSelect}
        aria-pressed={active}
        className={`w-full rounded-[3px] border px-2.5 py-2 text-left text-[11.5px] transition-colors ${
          active
            ? "border-primary bg-primary/10 text-fg"
            : "border-line-soft bg-raised/30 text-muted hover:border-line hover:text-fg"
        }`}
      >
        <span className="flex flex-wrap items-center gap-2">
          <span className="font-mono text-[11.5px] text-fg">{run.trade_date}</span>
          <Badge tone={statusTone(run.status)}>{run.status === "succeeded" ? "已生成" : run.status}</Badge>
          <span className="ml-auto font-mono text-[10.5px] text-faint">{formatDateTime(run.created_at)}</span>
        </span>
        <span className="mt-0.5 block font-mono text-[10.5px] text-faint">
          #{run.id} · {run.provider}
        </span>
      </button>
    </li>
  );
}

function CompareSide({
  label,
  side,
}: {
  label: string;
  side: ResearchCompareSide;
}) {
  return (
    <div className="rounded-[3px] border border-line-soft bg-raised/20 px-3 py-2">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[12px] font-semibold text-fg">{label}</span>
        <Badge tone={side.provider === "local_explainer" ? "run" : "warn"}>
          {side.provider}
        </Badge>
        <span className="ml-auto font-mono text-[10.5px] text-faint">
          通过 {side.claim_counts.supported}/{side.claim_counts.total}
        </span>
      </div>
      <p className="mt-1 text-[12px] font-medium text-fg">{side.title}</p>
      <p className="mt-0.5 text-[11.5px] leading-relaxed text-muted">{side.summary}</p>
      <div className="mt-2 flex flex-wrap gap-1">
        {side.citations.map((citation) => (
          <span
            key={citation}
            title={citation}
            className="inline-flex rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-muted"
          >
            {citationLabel(citation)}
          </span>
        ))}
      </div>
    </div>
  );
}

function contextSummaryText(context: DecisionContextSummary): string {
  const parts = [
    `新闻 ${context.news_items}`,
    `市场 ${context.market_items}`,
    ...((context.sector_items ?? 0) > 0 ? [`板块 ${context.sector_items}`] : []),
    `个股 ${context.stock_items ?? 0}`,
    `${context.chars} 字符`,
  ];
  if ((context.stock_codes?.length ?? 0) > 0) {
    parts.push(`代码 ${context.stock_codes?.join("、")}`);
  }
  if ((context.stock_missing_sections ?? 0) > 0) {
    parts.push(`缺失 ${context.stock_missing_sections} 区`);
  }
  if ((context.stock_raw_only_sections ?? 0) > 0) {
    parts.push(`仅原始行 ${context.stock_raw_only_sections} 区`);
  }
  return parts.join(" / ");
}

function CompareResult({ result }: { result: ResearchCompareResponse }) {
  return (
    <Panel
      title="本地 / 外部模型对比"
      hint={`${result.trade_date} · ${result.mode} · 不落库`}
      actions={<Badge tone="warn">临时对比</Badge>}
    >
      <div className="space-y-3">
        <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
          {result.policy.boundary}
        </div>
        <div className="grid gap-3 lg:grid-cols-2">
          <CompareSide label="本地确定性" side={result.local} />
          <CompareSide label="外部模型" side={result.external} />
        </div>
        <dl className="grid gap-x-6 gap-y-1 text-[11.5px] sm:grid-cols-2">
          <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
            <dt className="text-faint">共同引用</dt>
            <dd className="font-mono text-fg">{result.diff.shared_citations.length}</dd>
          </div>
          <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
            <dt className="text-faint">仅本地引用</dt>
            <dd className="font-mono text-fg">{result.diff.local_only_citations.length}</dd>
          </div>
          <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
            <dt className="text-faint">仅外部引用</dt>
            <dd className="font-mono text-fg">{result.diff.external_only_citations.length}</dd>
          </div>
          <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
            <dt className="text-faint">外部被剔除声明</dt>
            <dd className="font-mono text-fg">{result.diff.external_rejected}</dd>
          </div>
          <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
            <dt className="text-faint">上下文</dt>
            <dd className="font-mono text-fg">{contextSummaryText(result.context)}</dd>
          </div>
        </dl>
        <p className="text-[10.5px] leading-relaxed text-faint">{result.disclaimer}</p>
      </div>
    </Panel>
  );
}

function roleLabel(role: string): string {
  switch (role) {
    case "fundamentals":
      return "市场基本面分析员";
    case "sentiment":
      return "新闻/舆情分析员";
    case "bull":
      return "多方研究员";
    case "bear":
      return "反方/风险研究员";
    case "risk_safe":
      return "保守风险评审员";
    case "risk_risky":
      return "进取风险评审员";
    case "manager":
      return "研判经理";
    default:
      return role;
  }
}

function StreamPreview({
  streaming,
  meta,
  roles,
  preview,
  draft,
  context,
  error,
}: {
  streaming: boolean;
  meta: ResearchStreamMeta | null;
  roles: ResearchRoleEvent[];
  preview: string;
  draft: ResearchCompareSide | null;
  context: DecisionContextSummary | null;
  error: unknown;
}) {
  return (
    <Panel
      title="外部模型流式预览"
      hint="不落库；实时 delta 为未校验草稿，最终稿由服务端校验后替换"
      actions={
        <Badge tone={draft ? "warn" : streaming ? "run" : "err"}>
          {draft ? "已校验预览" : streaming ? "生成中" : "失败"}
        </Badge>
      }
    >
      <div className="space-y-3">
        <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
          delta 事件仅用于显示模型生成进度，属于未校验的原始草稿，不写库、不改变规则或门控；成功后仅用通过引用与政策校验的最终稿替换下方预览。
        </div>
        {meta && (
          <p className="font-mono text-[10.5px] text-faint">
            {meta.trade_date} · {meta.mode} · {meta.model} · {meta.provider} · prompt {meta.prompt_version}
          </p>
        )}
        {context && (
          <p className="font-mono text-[10.5px] text-faint">
            上下文：{contextSummaryText(context)}
          </p>
        )}
        {roles.length > 0 && (
          <ul className="grid gap-1.5 sm:grid-cols-2" aria-label="多角色进度">
            {roles.map((role, index) => (
              <li
                key={`${role.role}-${role.phase}-${index}`}
                className="flex flex-wrap items-center gap-2 text-[11px] text-muted"
              >
                <span className="text-fg">{roleLabel(role.role)}</span>
                {role.phase === "started" ? (
                  <Badge tone="run">开始</Badge>
                ) : (
                  <>
                    <Badge tone={(role.rejected ?? 0) > 0 ? "warn" : "ok"}>
                      通过 {role.supported ?? 0}
                    </Badge>
                    {(role.rejected ?? 0) > 0 && <span>剔除 {role.rejected}</span>}
                  </>
                )}
              </li>
            ))}
          </ul>
        )}
        {streaming && (
          <pre
            aria-label="未校验流式草稿"
            className="max-h-64 overflow-auto rounded-[3px] border border-line-soft bg-raised/25 px-3 py-2 font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-muted"
          >
            {preview || "等待模型输出…"}
          </pre>
        )}
        {draft && (
          <>
            <CompareSide label="最终已校验草稿" side={draft} />
            <details className="rounded-[3px] border border-line-soft px-3 py-2">
              <summary className="cursor-pointer text-[11.5px] text-muted">查看最终正文</summary>
              <pre className="mt-2 font-sans text-[12px] leading-relaxed whitespace-pre-wrap text-muted">
                {draft.body}
              </pre>
            </details>
          </>
        )}
        {error ? <ErrorLine error={error} /> : null}
      </div>
    </Panel>
  );
}

export function ResearchTab({
  date,
  onDateChange,
}: {
  date: string;
  onDateChange: (next: string) => void;
}) {
  const list = useResearchList(date || undefined, 20);
  const create = useCreateResearch();
  const compare = useCompareResearch();
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [useExternalModel, setUseExternalModel] = useState(false);
  const [mode, setMode] = useState<"explain" | "digest" | "team">("explain");
  const [includeNews, setIncludeNews] = useState(false);
  const [includeMarket, setIncludeMarket] = useState(false);
  const [includeSectors, setIncludeSectors] = useState(false);
  const [includeStock, setIncludeStock] = useState(false);
  const [stockCodesInput, setStockCodesInput] = useState("");
  const stockCodes = parseStockCodes(stockCodesInput);
  const stockPayload = includeStock
    ? {
        include_stock: true,
        ...(stockCodes.length > 0 ? { stock_codes: stockCodes } : {}),
      }
    : {};
  const [streaming, setStreaming] = useState(false);
  const [streamMeta, setStreamMeta] = useState<ResearchStreamMeta | null>(null);
  const [streamRoles, setStreamRoles] = useState<ResearchRoleEvent[]>([]);
  const [streamPreview, setStreamPreview] = useState("");
  const [streamDraft, setStreamDraft] = useState<ResearchCompareSide | null>(null);
  const [streamContext, setStreamContext] = useState<DecisionContextSummary | null>(null);
  const [streamError, setStreamError] = useState<unknown>(null);
  const activeId = selectedId ?? list.data?.items[0]?.run.id ?? null;
  const detail = useResearchDetail(activeId);
  const externalActive = useExternalModel || mode === "team";

  const generate = () => {
    create.mutate(
      {
        trade_date: date || undefined,
        provider: externalActive ? "openai_compatible" : "local_explainer",
        ...(mode !== "explain" ? { mode } : {}),
        ...(externalActive && includeNews ? { include_news: true } : {}),
        ...(externalActive && includeMarket ? { include_market: true } : {}),
        ...(externalActive && includeSectors ? { include_sectors: true } : {}),
        ...(externalActive ? stockPayload : {}),
      },
      {
        onSuccess: (result) => {
          setSelectedId(result.run.id);
        },
      },
    );
  };

  const runCompare = () => {
    compare.mutate({
      trade_date: date || undefined,
      ...(mode !== "explain" ? { mode } : {}),
      ...(includeNews ? { include_news: true } : {}),
      ...(includeMarket ? { include_market: true } : {}),
      ...(includeSectors ? { include_sectors: true } : {}),
      ...stockPayload,
    });
  };

  const runStream = () => {
    setStreaming(true);
    setStreamError(null);
    setStreamMeta(null);
    setStreamRoles([]);
    setStreamPreview("");
    setStreamDraft(null);
    setStreamContext(null);
    void streamResearch(
      {
        trade_date: date || undefined,
        ...(mode !== "explain" ? { mode } : {}),
        ...(includeNews ? { include_news: true } : {}),
        ...(includeMarket ? { include_market: true } : {}),
        ...(includeSectors ? { include_sectors: true } : {}),
        ...stockPayload,
      },
      {
        onMeta: (meta) => setStreamMeta(meta),
        onRole: (role) =>
          setStreamRoles((current) => {
            const index = current.findIndex((item) => item.role === role.role);
            if (index < 0) return [...current, role];
            const next = [...current];
            next[index] = role;
            return next;
          }),
        onDelta: (_delta, full) => setStreamPreview(full),
        onDone: (done) => {
          setStreamDraft(done.draft);
          setStreamContext(done.context);
          setStreaming(false);
        },
      },
    ).catch((error) => {
      setStreamError(error);
      setStreaming(false);
    });
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end gap-2.5 rounded-[4px] border border-line bg-panel px-4 py-3">
        <div>
          <label htmlFor="research-date" className="mb-1 block text-[11px] text-faint">
            交易日（研判对象）
          </label>
          <Input
            id="research-date"
            type="date"
            value={date}
            onChange={(event) => {
              setSelectedId(null);
              setStreamMeta(null);
              setStreamRoles([]);
              setStreamPreview("");
              setStreamDraft(null);
              setStreamContext(null);
              setStreamError(null);
              onDateChange(event.target.value);
            }}
            className="w-[150px] font-mono"
          />
        </div>
        <Button
          variant="ghost"
          size="sm"
          onClick={() => {
            setSelectedId(null);
            onDateChange("");
          }}
          disabled={!date}
        >
          最新
        </Button>
        <Button size="sm" onClick={generate} disabled={create.isPending || list.isLoading}>
          {create.isPending ? "生成中…" : "生成研判稿"}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={runCompare}
          disabled={compare.isPending}
        >
          {compare.isPending ? "对比中…" : "对比本地/外部"}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={runStream}
          disabled={streaming || !externalActive}
          title={
            externalActive
              ? mode === "team"
                ? "流式预览多角色研判（仅经理稿增量，不落库）"
                : "流式预览外部模型（不落库）"
              : "需先勾选使用外部模型"
          }
        >
          {streaming ? "流式生成中…" : "流式预览"}
        </Button>
        <label className="flex items-center gap-1.5 text-[11px] text-muted">
          <input
            type="checkbox"
            checked={useExternalModel}
            onChange={(event) => setUseExternalModel(event.target.checked)}
            disabled={create.isPending}
          />
          使用外部模型
        </label>
        <select
          aria-label="研判模式"
          className="h-7 rounded-[3px] border border-line-soft bg-raised px-2 text-[11.5px] text-fg"
          value={mode}
          disabled={create.isPending}
          onChange={(event) => {
            const next =
              event.target.value === "team"
                ? "team"
                : event.target.value === "digest"
                  ? "digest"
                  : "explain";
            setMode(next);
            if (next === "team") setUseExternalModel(true);
          }}
        >
          <option value="explain">解释模式</option>
          <option value="digest">摘要模式</option>
          <option value="team">多角色研判（外部模型）</option>
        </select>
        <label className="flex items-center gap-1.5 text-[11px] text-muted">
          <input
            type="checkbox"
            checked={includeNews}
            onChange={(event) => setIncludeNews(event.target.checked)}
            disabled={create.isPending || !externalActive}
          />
          附本地新闻
        </label>
        <label className="flex items-center gap-1.5 text-[11px] text-muted">
          <input
            type="checkbox"
            checked={includeMarket}
            onChange={(event) => setIncludeMarket(event.target.checked)}
            disabled={create.isPending || !externalActive}
          />
          附市场缓存
        </label>
        <label className="flex items-center gap-1.5 text-[11px] text-muted">
          <input
            type="checkbox"
            checked={includeSectors}
            onChange={(event) => setIncludeSectors(event.target.checked)}
            disabled={create.isPending || !externalActive}
          />
          研判附本地板块事实
        </label>
        <label className="flex items-center gap-1.5 text-[11px] text-muted">
          <input
            type="checkbox"
            checked={includeStock}
            onChange={(event) => setIncludeStock(event.target.checked)}
            disabled={create.isPending || !externalActive}
          />
          研判附本地个股事实
        </label>
        <Input
          aria-label="研判个股代码（最多 3 个）"
          value={stockCodesInput}
          onChange={(event) => setStockCodesInput(event.target.value)}
          disabled={create.isPending || !externalActive || !includeStock}
          maxLength={40}
          placeholder="代码，如 000034"
          className="h-7 w-[150px] font-mono text-[11px]"
        />
        <AiProviderBar className="w-full" />
        <p className="ml-auto text-[11px] leading-relaxed text-faint">
          append-only 研判稿：默认本地离线；勾选外部模型后仅在「设置 → LLM 增强」启用并配置完成时调用 OpenAI 兼容接口，输出仍需通过引用/政策校验。新闻/市场缓存/板块事实/个股事实只读本地已有数据，不触发新的上游请求；板块与个股事实按交易日过滤，缺失与仅原始行不补值；板块单位未确认时只按原始值引用。
          <br />
          {date ? `当前对象 ${date}` : "未指定时取最新交易日"}
        </p>
      </div>

      {create.isError && (
        <Panel title="生成研判稿失败">
          <ErrorLine error={create.error} />
        </Panel>
      )}

      {compare.isError && (
        <Panel title="本地/外部对比失败">
          <ErrorLine error={compare.error} />
        </Panel>
      )}

      {(streaming || streamMeta || streamDraft || Boolean(streamError)) && (
        <StreamPreview
          streaming={streaming}
          meta={streamMeta}
          roles={streamRoles}
          preview={streamPreview}
          draft={streamDraft}
          context={streamContext}
          error={streamError}
        />
      )}

      {compare.data && <CompareResult result={compare.data} />}

      {list.isError && (
        <Panel title="研判列表加载失败">
          <ErrorLine error={list.error} />
          <div className="mt-2">
            <Button size="sm" variant="ghost" onClick={() => void list.refetch()}>
              重试
            </Button>
          </div>
        </Panel>
      )}

      <div className="grid gap-4 xl:grid-cols-[280px_minmax(0,1fr)]">
        <Panel title="已有研判稿" hint={list.data ? `${list.data.total} 份` : undefined}>
          {list.isLoading ? (
            <div className="space-y-2">
              {Array.from({ length: 3 }).map((_, index) => (
                <Skeleton key={index} className="h-12 w-full" />
              ))}
            </div>
          ) : list.data && list.data.items.length === 0 ? (
            <EmptyState
              title="尚无研判稿"
              hint="点击「生成研判稿」，只基于当前规则输出生成结构化解释稿；默认不会调用外部模型。"
            />
          ) : list.data ? (
            <ul className="space-y-1.5">
              {list.data.items.map((item) => (
                <RunRow
                  key={item.run.id}
                  run={item.run}
                  active={activeId === item.run.id}
                  onSelect={() => setSelectedId(item.run.id)}
                />
              ))}
            </ul>
          ) : null}
        </Panel>

        <div className="min-w-0">
          {detail.isLoading && activeId !== null ? (
            <Panel title="研判稿">
              <div className="space-y-2">
                <Skeleton className="h-5 w-52" />
                <Skeleton className="h-20 w-full" />
                <Skeleton className="h-20 w-full" />
              </div>
            </Panel>
          ) : detail.isError ? (
            <Panel title="研判详情加载失败">
              <ErrorLine error={detail.error} />
            </Panel>
          ) : detail.data ? (
            <ResearchDetailView detail={detail.data} />
          ) : activeId === null && list.data ? (
            <Panel title="研判稿">
              <EmptyState
                title="选择或生成一份研判稿"
                hint="研判稿只读当前规则输出；生成后会出现在左侧列表，并可重复查看。"
              />
            </Panel>
          ) : null}
        </div>
      </div>

      <BriefsPanel date={date} />

      <StockFactsPanel date={date} />
    </div>
  );
}
