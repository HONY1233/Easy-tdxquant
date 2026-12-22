import { useMemo, useState } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  useCreateReplay,
  useReplayDetail,
  useReplayList,
} from "@/api/decision";
import type {
  ReplayDetail,
  ReplayMetricReport,
  ReplayPeriodMetrics,
  ReplayRun,
} from "@/api/decision";
import { formatDateTime } from "@/lib/format";

function fmtPct(value: number | null | undefined, signed = false): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  const text = `${Math.abs(value).toFixed(2)}%`;
  if (value > 0 && signed) return `+${text}`;
  if (value < 0) return `-${text}`;
  return text;
}

function fmtNumber(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  return value.toFixed(2);
}

function countEntries(data: Record<string, number>): [string, number][] {
  return Object.entries(data).sort(([a], [b]) => a.localeCompare(b));
}

function MetricsTable({
  rows,
}: {
  rows: { label: string; report: ReplayPeriodMetrics; tone?: "default" | "run" | "ok" }[];
}) {
  return (
    <div className="overflow-x-auto rounded-[3px] border border-line-soft">
      <table className="w-full border-collapse text-[11.5px]">
        <thead>
          <tr className="border-b border-line-soft bg-raised/30">
            <th className="px-2.5 py-1.5 text-left font-medium text-faint">口径</th>
            <th className="px-2 py-1.5 text-right font-medium text-faint">天数</th>
            <th className="px-2 py-1.5 text-right font-medium text-faint">累计收益</th>
            <th className="px-2 py-1.5 text-right font-medium text-faint">最大回撤</th>
            <th className="px-2 py-1.5 text-right font-medium text-faint">夏普≈</th>
            <th className="px-2 py-1.5 text-right font-medium text-faint">平均暴露</th>
            <th className="px-2 py-1.5 text-right font-medium text-faint">空仓日</th>
          </tr>
        </thead>
        <tbody>
          {rows.map(({ label, report, tone = "default" }) => (
            <tr key={label} className="border-b border-line-soft/60 last:border-b-0">
              <td className="px-2.5 py-1.5 text-fg">
                {tone === "default" ? label : <Badge tone={tone}>{label}</Badge>}
              </td>
              <td className="px-2 py-1.5 text-right font-mono text-fg">{report.days}</td>
              <td className="px-2 py-1.5 text-right font-mono text-fg">
                {fmtPct(report.cumulative_return_pct, true)}
              </td>
              <td className="px-2 py-1.5 text-right font-mono text-fg">
                {fmtPct(report.max_drawdown_pct)}
              </td>
              <td className="px-2 py-1.5 text-right font-mono text-fg">
                {fmtNumber(report.sharpe)}
              </td>
              <td className="px-2 py-1.5 text-right font-mono text-fg">
                {fmtPct(report.avg_exposure_pct)}
              </td>
              <td className="px-2 py-1.5 text-right font-mono text-fg">{report.flat_days}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function YearTable({ detail }: { detail: ReplayDetail }) {
  const { evaluation } = detail.result;
  const years = useMemo(() => {
    const all = new Set<string>();
    for (const report of [
      evaluation.modes.cap_tenth,
      evaluation.modes.overlay,
      evaluation.baselines.index_hold,
    ]) {
      Object.keys(report.years).forEach((year) => all.add(year));
    }
    return Array.from(all).sort();
  }, [evaluation]);
  if (years.length === 0) return null;
  const rows: { year: string; label: string; report: ReplayPeriodMetrics }[] = [];
  for (const year of years) {
    const add = (label: string, report: ReplayMetricReport) => {
      const metrics = report.years[year];
      if (metrics) rows.push({ year, label, report: metrics });
    };
    add("cap/10", evaluation.modes.cap_tenth);
    add("overlay", evaluation.modes.overlay);
    add("指数持有", evaluation.baselines.index_hold);
  }
  return (
    <details className="rounded-[3px] border border-line-soft px-3 py-2">
      <summary className="cursor-pointer text-[11.5px] text-muted">分年指标（按决策日年份）</summary>
      <div className="mt-2 overflow-x-auto">
        <table className="w-full border-collapse text-[11px]">
          <thead>
            <tr className="border-b border-line-soft text-faint">
              <th className="px-2 py-1 text-left font-medium">年份</th>
              <th className="px-2 py-1 text-left font-medium">口径</th>
              <th className="px-2 py-1 text-right font-medium">天数</th>
              <th className="px-2 py-1 text-right font-medium">累计</th>
              <th className="px-2 py-1 text-right font-medium">回撤</th>
              <th className="px-2 py-1 text-right font-medium">夏普≈</th>
              <th className="px-2 py-1 text-right font-medium">平均暴露</th>
              <th className="px-2 py-1 text-right font-medium">空仓日</th>
            </tr>
          </thead>
          <tbody>
            {rows.map(({ year, label, report }) => (
              <tr key={`${year}-${label}`} className="border-b border-line-soft/60 last:border-b-0">
                <td className="px-2 py-1 font-mono text-fg">{year}</td>
                <td className="px-2 py-1 text-fg">{label}</td>
                <td className="px-2 py-1 text-right font-mono text-fg">{report.days}</td>
                <td className="px-2 py-1 text-right font-mono text-fg">
                  {fmtPct(report.cumulative_return_pct, true)}
                </td>
                <td className="px-2 py-1 text-right font-mono text-fg">
                  {fmtPct(report.max_drawdown_pct)}
                </td>
                <td className="px-2 py-1 text-right font-mono text-fg">
                  {fmtNumber(report.sharpe)}
                </td>
                <td className="px-2 py-1 text-right font-mono text-fg">
                  {fmtPct(report.avg_exposure_pct)}
                </td>
                <td className="px-2 py-1 text-right font-mono text-fg">{report.flat_days}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </details>
  );
}

function CountList({
  title,
  data,
  suffix = "日",
}: {
  title: string;
  data: Record<string, number>;
  suffix?: string;
}) {
  const entries = countEntries(data);
  return (
    <div className="rounded-[3px] border border-line-soft bg-raised/20 px-2.5 py-2">
      <p className="text-[10.5px] text-faint">{title}</p>
      {entries.length === 0 ? (
        <p className="mt-1 text-[11px] text-faint">无</p>
      ) : (
        <div className="mt-1 flex flex-wrap gap-1">
          {entries.map(([key, count]) => (
            <span
              key={key}
              className="inline-flex items-center gap-1 rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-muted"
            >
              {key} <span className="text-fg">{count}</span>
              {suffix}
            </span>
          ))}
        </div>
      )}
    </div>
  );
}

function CountDistribution({ detail }: { detail: ReplayDetail }) {
  const { summary, counts } = detail.result;
  return (
    <section>
      <h4 className="mb-1.5 text-[12px] font-semibold text-fg">规则触发与覆盖审计</h4>
      <div className="mb-2 flex flex-wrap gap-1.5 text-[10.5px] text-faint">
        <span className="rounded-[2px] border border-line-soft px-1.5 py-0.5">
          区间事实 {counts.facts_in_range}
        </span>
        <span className="rounded-[2px] border border-line-soft px-1.5 py-0.5">
          决策 {counts.decisions}
        </span>
        <span className="rounded-[2px] border border-line-soft px-1.5 py-0.5">
          有 T+1 收益 {counts.return_days}
        </span>
        <span className="rounded-[2px] border border-line-soft px-1.5 py-0.5">
          未到可用时间 {counts.unavailable}
        </span>
        <span className="rounded-[2px] border border-line-soft px-1.5 py-0.5">
          缺失指数 {counts.missing_index_bar}
        </span>
        <span className="rounded-[2px] border border-line-soft px-1.5 py-0.5">
          无下一交易日 {counts.no_next_return}
        </span>
      </div>
      <div className="grid gap-2 md:grid-cols-2">
        <CountList title="相位分布" data={summary.phase_counts} />
        <CountList title="象限分布" data={summary.quadrant_counts} />
        <CountList title="Veto 分档" data={summary.veto_tier_counts} />
        <CountList title="Flow 分布" data={summary.flow_counts} />
        <CountList title="允许动作覆盖" data={summary.allowed_action_days} />
        <CountList title="数据状态" data={summary.data_status_counts} />
        <CountList title="跳过规则计数" data={summary.skipped_rule_counts} suffix="次" />
        {Object.entries(summary.gate_counts).map(([rule, statuses]) => (
          <div key={rule} className="rounded-[3px] border border-line-soft bg-raised/20 px-2.5 py-2">
            <p className="text-[10.5px] text-faint">硬门 {rule}</p>
            <div className="mt-1 flex flex-wrap gap-1">
              {countEntries(statuses).map(([status, count]) => (
                <span
                  key={status}
                  className="inline-flex items-center gap-1 rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-muted"
                >
                  {status} <span className="text-fg">{count}</span>日
                </span>
              ))}
            </div>
          </div>
        ))}
        {Object.entries(summary.phase_quadrant_matrix).map(([phase, quadrants]) => (
          <div key={phase} className="rounded-[3px] border border-line-soft bg-raised/20 px-2.5 py-2">
            <p className="text-[10.5px] text-faint">相位×象限 {phase}</p>
            <div className="mt-1 flex flex-wrap gap-1">
              {countEntries(quadrants).map(([quadrant, count]) => (
                <span
                  key={quadrant}
                  className="inline-flex items-center gap-1 rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-muted"
                >
                  {quadrant} <span className="text-fg">{count}</span>日
                </span>
              ))}
            </div>
          </div>
        ))}
        <div className="rounded-[3px] border border-line-soft bg-raised/20 px-2.5 py-2">
          <p className="text-[10.5px] text-faint">变化与收窄</p>
          <p className="mt-1 text-[11px] text-muted">
            切换留痕变化 <span className="font-mono text-fg">{summary.transition_changed_days}</span> 日 · Veto
            激活 <span className="font-mono text-fg">{summary.veto_active_days}</span> 日 · 动作存在收窄原因{" "}
            <span className="font-mono text-fg">{summary.unknown_action_days}</span> 日
          </p>
        </div>
      </div>
    </section>
  );
}

function ReplayDetailView({ detail }: { detail: ReplayDetail }) {
  const { run, result } = detail;
  const { evaluation } = result;
  return (
    <Panel
      title="回放结果"
      hint={`#${run.id} · ${run.from_date} → ${run.to_date}`}
      actions={
        <div className="flex flex-wrap items-center gap-1.5">
          <Badge tone="warn">纸面回放 / 自洽性检验</Badge>
          <a
            href={`/api/decision/replay/${run.id}/export?format=json`}
            download
            className="inline-flex h-6 items-center rounded-[3px] border border-line px-2 text-[11px] text-muted hover:border-primary hover:text-primary"
          >
            导出 JSON
          </a>
          <a
            href={`/api/decision/replay/${run.id}/export?format=csv`}
            download
            className="inline-flex h-6 items-center rounded-[3px] border border-line px-2 text-[11px] text-muted hover:border-primary hover:text-primary"
          >
            导出 CSV
          </a>
        </div>
      }
    >
      <div className="space-y-3">
        <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
          {result.header}；{result.disclaimer}
        </div>
        <div className="rounded-[3px] border border-line-soft px-3 py-2">
          <p className="text-[10.5px] text-faint">事前登记（{formatDateTime(run.created_at)}）</p>
          <p className="mt-0.5 text-[12px] leading-relaxed whitespace-pre-wrap text-fg">
            {run.pre_registration}
          </p>
        </div>
        <dl className="grid gap-x-4 gap-y-1 text-[11px] sm:grid-cols-2">
          <div className="flex justify-between gap-2 border-b border-line-soft/60 py-1">
            <dt className="text-faint">实际决策窗口</dt>
            <dd className="font-mono text-fg">
              {result.range.first_decision} → {result.range.last_decision}
            </dd>
          </div>
          <div className="flex justify-between gap-2 border-b border-line-soft/60 py-1">
            <dt className="text-faint">规则 / 参数版本</dt>
            <dd className="font-mono text-fg">
              {result.rule_version} · {result.param_version}
            </dd>
          </div>
        </dl>

        <section>
          <h4 className="mb-1.5 text-[12px] font-semibold text-fg">双模式（分开报、不混算）</h4>
          <MetricsTable
            rows={[
              { label: "阶段 cap/10", report: evaluation.modes.cap_tenth, tone: "run" },
              { label: "暴露 1.0 + veto/锁归零", report: evaluation.modes.overlay, tone: "ok" },
            ]}
          />
        </section>
        <section>
          <h4 className="mb-1.5 text-[12px] font-semibold text-fg">双基准</h4>
          <MetricsTable
            rows={[
              { label: "空仓（0%）", report: evaluation.baselines.empty },
              { label: "上证指数 100% 持有", report: evaluation.baselines.index_hold },
            ]}
          />
        </section>
        <YearTable detail={detail} />
        <CountDistribution detail={detail} />
        <div className="space-y-1 text-[10.5px] leading-relaxed text-faint">
          <p>{evaluation.methodology.return_basis}</p>
          <p>
            cap/10：{evaluation.methodology.modes.cap_tenth}；overlay：
            {evaluation.methodology.modes.overlay}。
          </p>
          <p>{evaluation.methodology.metrics}；{evaluation.methodology.year_grouping}。</p>
          <p>{evaluation.methodology.separate_reporting}。</p>
        </div>
      </div>
    </Panel>
  );
}

function ReplayRow({
  run,
  active,
  onSelect,
  cumulativeReturnPct,
}: {
  run: ReplayRun;
  active: boolean;
  onSelect: () => void;
  cumulativeReturnPct: number;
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
          <span className="font-mono text-[11.5px] text-fg">
            {run.from_date} → {run.to_date}
          </span>
          <Badge>#{run.id}</Badge>
          <span className="ml-auto font-mono text-[10.5px] text-faint">
            {formatDateTime(run.created_at)}
          </span>
        </span>
        <span className="mt-0.5 block truncate font-mono text-[10.5px] text-faint">
          cap/10 {fmtPct(cumulativeReturnPct, true)} · {run.pre_registration}
        </span>
      </button>
    </li>
  );
}

export function ReplayPanel() {
  const list = useReplayList(20);
  const create = useCreateReplay();
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const activeId = selectedId ?? list.data?.items[0]?.run.id ?? null;
  const detail = useReplayDetail(activeId);
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [preRegistration, setPreRegistration] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);

  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    const trimmed = preRegistration.trim();
    if (!trimmed) {
      setLocalError("请先填写事前登记：本次预期看到什么、什么算异常。");
      return;
    }
    if (trimmed.length > 2000) {
      setLocalError("事前登记不能超过 2000 个字符。");
      return;
    }
    if (from && to && from > to) {
      setLocalError("开始日期不能晚于结束日期。");
      return;
    }
    setLocalError(null);
    create.mutate(
      {
        from: from || undefined,
        to: to || undefined,
        pre_registration: trimmed,
      },
      {
        onSuccess: (created) => {
          setSelectedId(created.run.id);
        },
      },
    );
  };

  return (
    <div className="space-y-4">
      <Panel title="D40 纸面回放" hint="事前登记 + 确定性规则 + 上证 T+1 评估">
        <div className="mb-3 rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
          纸面回放 / 自洽性检验，不构成策略收益证明。回放只使用历史可用事实与上证指数日线，
          单独报 cap/10 与“暴露 1.0 + veto/锁归零”两种模式，并附空仓/指数持有双基准；
          不以跑赢指数作为规则接受标准，不承诺均值 alpha。
        </div>
        <form onSubmit={submit} className="space-y-2">
          <div className="flex flex-wrap items-end gap-2">
            <div>
              <label htmlFor="replay-from" className="mb-1 block text-[11px] text-faint">
                开始日期（可选）
              </label>
              <Input
                id="replay-from"
                type="date"
                value={from}
                onChange={(event) => setFrom(event.target.value)}
                className="w-[150px] font-mono"
              />
            </div>
            <div>
              <label htmlFor="replay-to" className="mb-1 block text-[11px] text-faint">
                结束日期（可选）
              </label>
              <Input
                id="replay-to"
                type="date"
                value={to}
                onChange={(event) => setTo(event.target.value)}
                className="w-[150px] font-mono"
              />
            </div>
          </div>
          <div>
            <label htmlFor="replay-pre" className="mb-1 block text-[11px] text-faint">
              事前登记（必填，先写预期看到什么、什么算异常）
            </label>
            <textarea
              id="replay-pre"
              value={preRegistration}
              onChange={(event) => setPreRegistration(event.target.value)}
              rows={2}
              maxLength={2000}
              placeholder="例：预期以防守/修复为主；若出现未来事实泄漏、口径混算或只展示有利窗口则视为异常。"
              className="w-full rounded-[3px] border border-line bg-panel px-2.5 py-1.5 text-[12px] text-fg placeholder:text-faint focus:border-primary focus:outline-none"
            />
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button type="submit" size="sm" disabled={create.isPending}>
              {create.isPending ? "回放中…" : "登记并运行回放"}
            </Button>
            <span className="text-[10.5px] text-faint">
              P2 Phase A：只向 decision_replays 追加记录并写审计；不改事实/规则/参数/门控，不下单。
            </span>
          </div>
        </form>
        {localError && <p className="mt-2 text-[11.5px] text-up">{localError}</p>}
      </Panel>

      {create.isError && (
        <Panel title="纸面回放失败">
          <ErrorLine error={create.error} />
        </Panel>
      )}

      {list.isError && (
        <Panel title="回放历史加载失败">
          <ErrorLine error={list.error} />
          <div className="mt-2">
            <Button size="sm" variant="ghost" onClick={() => void list.refetch()}>
              重试
            </Button>
          </div>
        </Panel>
      )}

      <div className="grid gap-4 xl:grid-cols-[320px_minmax(0,1fr)]">
        <Panel title="回放历史" hint={list.data ? `${list.data.total} 条` : undefined}>
          {list.isLoading ? (
            <div className="space-y-2">
              {Array.from({ length: 3 }).map((_, index) => (
                <Skeleton key={index} className="h-12 w-full" />
              ))}
            </div>
          ) : list.data && list.data.items.length === 0 ? (
            <EmptyState
              title="尚无回放登记"
              hint="填写事前登记并运行一次纸面回放；结果会追加保存，便于对照与导出前复核。"
            />
          ) : list.data ? (
            <ul className="space-y-1.5">
              {list.data.items.map((item) => (
                <ReplayRow
                  key={item.run.id}
                  run={item.run}
                  active={activeId === item.run.id}
                  onSelect={() => setSelectedId(item.run.id)}
                  cumulativeReturnPct={item.metrics.cap_tenth_cumulative_return_pct}
                />
              ))}
            </ul>
          ) : null}
        </Panel>
        <div className="min-w-0">
          {detail.isLoading && activeId !== null ? (
            <Panel title="回放结果">
              <div className="space-y-2">
                <Skeleton className="h-5 w-52" />
                <Skeleton className="h-24 w-full" />
                <Skeleton className="h-24 w-full" />
              </div>
            </Panel>
          ) : detail.isError ? (
            <Panel title="回放详情加载失败">
              <ErrorLine error={detail.error} />
            </Panel>
          ) : detail.data ? (
            <ReplayDetailView detail={detail.data} />
          ) : activeId === null && list.data ? (
            <Panel title="回放结果">
              <EmptyState
                title="登记并运行纸面回放"
                hint="回放只读历史 T1 事实与上证指数日线；结果用于自洽性检验与覆盖审计。"
              />
            </Panel>
          ) : null}
        </div>
      </div>
    </div>
  );
}
