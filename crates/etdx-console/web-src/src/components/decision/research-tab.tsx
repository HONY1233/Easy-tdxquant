import { useState } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  useCreateResearch,
  useResearchDetail,
  useResearchList,
} from "@/api/decision";
import type { ResearchClaimItem, ResearchDetail, ResearchRun } from "@/api/decision";
import { shortDigest } from "@/lib/decision";
import { BriefsPanel } from "@/components/decision/briefs-panel";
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
  if (raw === "manual:red_lines") return "人工红线（未编码）";
  return raw;
}

function ClaimItem({ claim }: { claim: ResearchClaimItem }) {
  return (
    <li className="rounded-[3px] border border-line-soft bg-raised/30 px-3 py-2">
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
          本地离线解释稿：未调用外部模型；只解释规则结果与证据缺口，不改规则/参数/门控/事实，不构成投资建议，不下单。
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
                <ul className="space-y-2">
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

export function ResearchTab({
  date,
  onDateChange,
}: {
  date: string;
  onDateChange: (next: string) => void;
}) {
  const list = useResearchList(date || undefined, 20);
  const create = useCreateResearch();
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const activeId = selectedId ?? list.data?.items[0]?.run.id ?? null;
  const detail = useResearchDetail(activeId);

  const generate = () => {
    create.mutate(
      {
        trade_date: date || undefined,
        provider: "local_explainer",
      },
      {
        onSuccess: (result) => {
          setSelectedId(result.run.id);
        },
      },
    );
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end gap-2 rounded-[4px] border border-line-soft bg-panel px-3.5 py-2.5">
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
        <p className="ml-auto text-[11px] leading-relaxed text-faint">
          P1 Phase A：append-only 本地离线解释稿，未接外部模型；不写事实/规则/门控，不下单。
          <br />
          {date ? `当前对象 ${date}` : "未指定时取最新交易日"}
        </p>
      </div>

      {create.isError && (
        <Panel title="生成研判稿失败">
          <ErrorLine error={create.error} />
        </Panel>
      )}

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
              hint="点击「生成研判稿」，只基于当前规则输出生成结构化解释稿；不会调用外部模型。"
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
    </div>
  );
}
