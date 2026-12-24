import { useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useDecisionDay } from "@/api/decision";
import type { DirectionSignal, RuleDecision } from "@/api/decision";
import {
  dataStatusLabel,
  fieldLabel,
  formatCap,
  formatFactValue,
  formatRatio,
  shortDigest,
  vetoTone,
} from "@/lib/decision";
import { formatDateTime } from "@/lib/format";
import {
  Chips,
  DefinitionRow,
  GateRow,
  HintRow,
  PanelSkeleton,
  StatusStrip,
} from "@/components/decision/shared";
import { EvidenceDrawer } from "@/components/decision/evidence-drawer";
import { LayerSplit } from "@/components/layer-split";
import { AskPanel } from "@/components/decision/ask-panel";
import { AlertsPanel } from "@/components/decision/alerts-panel";
import { NewsPanel } from "@/components/decision/news-panel";
import { StockFactsPanel } from "@/components/decision/stock-facts-panel";

function signalValue(signal: DirectionSignal): string {
  if (signal.value === null || signal.value === undefined) return "缺失";
  if (signal.field === "big_loss_count_change") {
    return `${signal.value > 0 ? "+" : ""}${signal.value} 家`;
  }
  return `${signal.value > 0 ? "+" : ""}${signal.value.toFixed(2)}%`;
}

function DirectionPanel({ decision }: { decision: RuleDecision }) {
  const { direction } = decision;
  return (
    <Panel
      title="方向轴"
      hint="R-E-01 · ≥2/3 正向"
      actions={
        <Badge tone={direction.code === "PROFIT" ? "run" : direction.code === "LOSS" ? "err" : "warn"}>
          {direction.label}
        </Badge>
      }
    >
      <ul className="space-y-1.5">
        {direction.signals.map((signal) => (
          <li
            key={signal.field}
            className="flex items-baseline justify-between gap-2 border-b border-line-soft/60 pb-1 last:border-b-0 last:pb-0"
          >
            <div className="min-w-0">
              <p className="text-[12px] text-fg">{signal.label}</p>
              <p className="font-mono text-[10.5px] text-faint">{signal.field}</p>
            </div>
            <div className="shrink-0 text-right">
              <p className="font-mono text-[12px] text-fg">{signalValue(signal)}</p>
              <p
                className={
                  signal.positive === true
                    ? "text-[11px] text-primary"
                    : signal.positive === false
                      ? "text-[11px] text-muted"
                      : "text-[11px] text-faint"
                }
              >
                {signal.positive === true ? "正向" : signal.positive === false ? "非正向" : "缺失"}
              </p>
            </div>
          </li>
        ))}
      </ul>
      <div className="mt-2 space-y-1">
        <p className="text-[11.5px] text-muted">
          正向计数：{" "}
          <span className="font-mono text-fg">
            {direction.positive_count === null ? "—" : `${direction.positive_count}/3`}
          </span>
        </p>
        <p className="text-[11.5px] text-muted">{direction.reason}</p>
        <p className="text-[11.5px] text-muted">
          <span className={direction.strong_signal ? "text-up" : "text-faint"}>
            {direction.strong_signal ? "强信号成立" : "强信号未成立"}
          </span>
          ：{direction.strong_reason}
        </p>
      </div>
    </Panel>
  );
}

function PositionPanel({ decision }: { decision: RuleDecision }) {
  const { position } = decision;
  return (
    <Panel
      title="位置轴"
      hint="R-E-02 · 相对峰值"
      actions={<Badge tone={position.code === "UNKNOWN" ? "warn" : "default"}>{position.label}</Badge>}
    >
      <div className="flex items-baseline gap-2">
        <span className="font-mono text-[24px] leading-none font-semibold text-fg">
          {position.ratio === null ? "—" : formatRatio(position.ratio)}
        </span>
        <span className="text-[11.5px] text-muted">当前 / 锚点以来峰值</span>
      </div>
      <dl className="mt-2">
        <DefinitionRow label="当前最高板">
          <span className="font-mono">{formatFactValue("max_ladder_height", position.current)}</span>
        </DefinitionRow>
        <DefinitionRow label="锚点以来峰值">
          <span className="font-mono">{formatFactValue("max_ladder_height", position.peak)}</span>
        </DefinitionRow>
        <DefinitionRow label="冰点锚点日">
          <span className="font-mono">{position.anchor_date ?? "—"}</span>
        </DefinitionRow>
        <DefinitionRow label="高位阈值">
          <span className="font-mono">≥ {position.threshold}</span>
        </DefinitionRow>
      </dl>
      <p className="mt-2 text-[11.5px] leading-relaxed text-muted">{position.reason}</p>
    </Panel>
  );
}

function QuadrantPanel({ decision }: { decision: RuleDecision }) {
  const { quadrant } = decision;
  return (
    <Panel
      title="象限"
      hint="R-E-03"
      actions={<Badge tone={quadrant.code === "UNKNOWN" ? "warn" : "run"}>{quadrant.label}</Badge>}
    >
      <p className="text-[20px] leading-tight font-semibold text-fg">{quadrant.label}</p>
      <p className="mt-0.5 font-mono text-[11px] text-faint">{quadrant.code}</p>
      <p className="mt-2 text-[11.5px] leading-relaxed text-muted">{quadrant.reason}</p>
      <div className="mt-3 border-t border-line-soft pt-2 text-[11.5px] text-muted">
        方向：<span className="text-fg">{decision.direction.label}</span> · 位置：
        <span className="text-fg">{decision.position.label}</span>
      </div>
    </Panel>
  );
}

function PhasePanel({ decision }: { decision: RuleDecision }) {
  const { phase } = decision;
  return (
    <Panel
      title="阶段与预算"
      hint={`M4 · 滚动 ${phase.stage_window} 日`}
      actions={
        <Badge tone={phase.status === "unknown" ? "warn" : "run"}>
          {phase.label}
          {phase.band ? ` · ${phase.band}` : ""}
        </Badge>
      }
    >
      <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
        <span className="text-[20px] leading-tight font-semibold text-fg">{phase.label}</span>
        <span className="font-mono text-[11px] text-faint">{phase.code}</span>
        <span className="ml-auto font-mono text-[11.5px] text-muted">
          {phase.band ? `${phase.band} ${phase.band_label} · 总仓上限 ${formatCap(phase.cap_pct)}` : "总仓约束 UNKNOWN"}
        </span>
      </div>
      <dl className="mt-2">
        <DefinitionRow label="hi60（当前/60日峰值 ≥0.8）">
          <span className="font-mono">
            {phase.hi60 === null ? "未知" : phase.hi60 ? "是" : "否"}
          </span>
        </DefinitionRow>
        <DefinitionRow label="阶段说明">{phase.reason}</DefinitionRow>
      </dl>
      {phase.status === "unknown" && (
        <p className="mt-2 rounded-[3px] border border-primary-dim bg-primary/5 px-2 py-1.5 text-[11.5px] text-primary">
          PRE 阶段约束 UNKNOWN：只减不增，暂不给出新增许可。
        </p>
      )}
    </Panel>
  );
}

function ActionsPanel({ decision }: { decision: RuleDecision }) {
  const { action, constraints } = decision;
  const partial = action.status !== "computed" || action.unknown_reason.length > 0;
  return (
    <Panel
      title="允许与禁止动作"
      hint="R-E-04 · 阶段 allow ∧ ¬veto ∧ ¬硬门"
      actions={
        <Badge tone={partial ? "warn" : "default"}>{partial ? "含未知/跳过约束" : "确定性合成"}</Badge>
      }
    >
      <div className="grid gap-4 md:grid-cols-[minmax(0,1fr)_230px]">
        <div className="min-w-0 space-y-3">
          <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
            <span className="text-[22px] leading-tight font-semibold text-fg">{action.flow_label}</span>
            <span className="rounded-[3px] border border-line px-2 py-0.5 font-mono text-[11.5px] text-muted">
              总仓上限 {formatCap(action.cap_pct)}
            </span>
            <span className="font-mono text-[10.5px] text-faint">flow={action.flow}</span>
          </div>
          <p className="text-[11.5px] leading-relaxed text-muted">{action.reason}</p>

          <div>
            <p className="mb-1 text-[11px] tracking-wide text-faint">允许动作</p>
            <Chips items={action.allowed} tone="allowed" empty="无允许动作" />
          </div>
          <div>
            <p className="mb-1 text-[11px] tracking-wide text-faint">禁止动作</p>
            <Chips items={action.forbidden} tone="forbidden" empty="无" />
          </div>
          <div>
            <p className="mb-1 text-[11px] tracking-wide text-faint">阶段原始 allow（合取前）</p>
            <Chips items={action.stage_allow} tone="default" empty="无" />
          </div>
          {action.unknown_reason.length > 0 && (
            <ul className="space-y-1 rounded-[3px] border border-primary-dim bg-primary/5 px-2.5 py-1.5">
              {action.unknown_reason.map((reason) => (
                <li key={reason} className="text-[11.5px] leading-relaxed text-primary">
                  · {reason}
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="rounded-[3px] border border-line-soft bg-raised/40 p-2.5">
          <p className="mb-1.5 text-[11px] tracking-wide text-faint">预算与持仓约束</p>
          <dl>
            <DefinitionRow label="总仓上限">
              <span className="font-mono">{formatCap(constraints.total_cap_pct)}</span>
            </DefinitionRow>
            <DefinitionRow label="单票上限">
              <span className="font-mono">{constraints.single_stock_cap_pct}%</span>
            </DefinitionRow>
            <DefinitionRow label="单票连板上限">
              <span className="font-mono">{constraints.single_stock_board_cap_pct}%</span>
            </DefinitionRow>
            <DefinitionRow label="持仓只数">
              <span className="font-mono">
                {constraints.holdings_min}–{constraints.holdings_max} 只
              </span>
            </DefinitionRow>
            <DefinitionRow label="同题材不叠加">
              <span>{constraints.same_theme_no_stack ? "是" : "否"}</span>
            </DefinitionRow>
          </dl>
          <p className="mt-1.5 text-[10.5px] leading-relaxed text-faint">
            单票/持仓约束为展示常量，尚未接入仓位计算。
          </p>
        </div>
      </div>
    </Panel>
  );
}

function VetoPanel({ decision }: { decision: RuleDecision }) {
  const { veto } = decision;
  return (
    <Panel
      title="方向 Veto"
      hint="D38 · 只依方向"
      actions={<Badge tone={vetoTone(veto.tier)}>{veto.label}</Badge>}
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[12px] text-fg">否决动作</span>
        <Chips items={veto.actions} tone="veto" empty="不否决动作" />
      </div>
      <p className="mt-2 text-[11.5px] leading-relaxed text-muted">{veto.reason}</p>
      <p className="mt-1 text-[11.5px] text-muted">
        强信号：<span className={veto.strong_signal ? "text-up" : "text-faint"}>{veto.strong_signal ? "成立" : "未成立"}</span>
      </p>
    </Panel>
  );
}

export function TodayTab({
  date,
  onDateChange,
  onGoData,
  onGoHistory,
}: {
  date: string;
  onDateChange: (next: string) => void;
  onGoData: () => void;
  onGoHistory: () => void;
}) {
  const day = useDecisionDay(date || undefined);
  const [drawerOpen, setDrawerOpen] = useState(false);

  const data = day.data;
  const decision = data?.decision;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end gap-2.5 rounded-[4px] border border-line bg-panel px-4 py-3">
        <div>
          <label htmlFor="decision-date" className="mb-1 block text-[11px] text-faint">
            交易日
          </label>
          <Input
            id="decision-date"
            type="date"
            value={date}
            onChange={(event) => onDateChange(event.target.value)}
            aria-describedby="decision-date-hint"
            className="w-[150px] font-mono"
          />
        </div>
        <Button variant="ghost" size="sm" onClick={() => onDateChange("")} disabled={!date}>
          最新
        </Button>
        <Button variant="ghost" size="sm" onClick={() => void day.refetch()} disabled={day.isFetching}>
          {day.isFetching ? "刷新中…" : "刷新"}
        </Button>
        <p id="decision-date-hint" className="ml-auto text-[11px] text-faint">
          {date ? `显式指定 ${date}；仅使用当时已可用事实` : `未指定时取最新交易日${decision ? `：${decision.trade_date}` : ""}`}
        </p>
      </div>

      <LayerSplit layer="explanation" title="只读问答" provider="本地 / 可选 LLM">
        <AskPanel date={date} />
      </LayerSplit>

      <StockFactsPanel date={date} />

      {day.isLoading && (
        <div className="space-y-4">
          <PanelSkeleton lines={4} />
          <div className="grid gap-4 lg:grid-cols-3">
            <PanelSkeleton lines={5} />
            <PanelSkeleton lines={5} />
            <PanelSkeleton lines={5} />
          </div>
        </div>
      )}

      {day.isError && (
        <Panel title="无法生成决策">
          <ErrorLine error={day.error} />
          <div className="mt-3 flex flex-wrap gap-2">
            <Button size="sm" variant="ghost" onClick={() => void day.refetch()}>
              重试
            </Button>
            <Button size="sm" variant="ghost" onClick={onGoData}>
              查看数据就绪
            </Button>
          </div>
          <p className="mt-2 text-[11.5px] leading-relaxed text-faint">
            决策台只读取已落库事实；没有数据时不会用模拟值生成结论。
          </p>
        </Panel>
      )}

      {decision && data && (
        <LayerSplit layer="rule" title="P0 确定性规则输出">
        <>
          <div className="flex flex-wrap items-center gap-2 text-[11.5px] text-muted">
            <span className="font-mono text-faint">{decision.trade_date}</span>
            <Badge tone={decision.data_status === "complete" ? "ok" : "warn"}>
              {dataStatusLabel(decision.data_status)}
            </Badge>
            {decision.phase.band && <Badge>{`${decision.phase.band} ${decision.phase.band_label ?? ""}`}</Badge>}
            <span className="font-mono text-[10.5px] text-faint">
              {decision.rule_version} · {decision.param_version}
            </span>
            <span className="ml-auto text-[11px] text-faint">
              决策时点 {formatDateTime(decision.decision_time)} · 可用时间 {formatDateTime(decision.as_of)}
            </span>
          </div>

          {(decision.data_status === "partial" || decision.missing_fields.length > 0) && (
            <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
              缺失字段（不默认补零，相关规则按 UNKNOWN / skipped 处理）：
              {decision.missing_fields.map((field) => fieldLabel(field)).join("、") || "—"}
            </div>
          )}

          <StatusStrip decision={decision} />

          <AlertsPanel date={date || decision.trade_date} />

          <NewsPanel date={decision.trade_date} />

          <div className="grid gap-4 xl:grid-cols-[1.2fr_0.8fr]">
            <div className="min-w-0 space-y-4">
              <ActionsPanel decision={decision} />
              <DirectionPanel decision={decision} />
              <div className="grid gap-4 md:grid-cols-2">
                <PositionPanel decision={decision} />
                <QuadrantPanel decision={decision} />
              </div>
            </div>

            <div className="min-w-0 space-y-4">
              <PhasePanel decision={decision} />
              <VetoPanel decision={decision} />
              <Panel
                title="硬门检查"
                hint="H-HEAT-01 / R-M-04"
                actions={<Badge tone="warn">跳过 ≠ 通过</Badge>}
              >
                <ul>
                  {decision.gates.map((gate) => (
                    <GateRow key={gate.rule_id} gate={gate} />
                  ))}
                </ul>
              </Panel>
              <Panel title="描述层提示" hint="不改变动作许可（D35）">
                <ul>
                  {decision.hints.map((hint) => (
                    <HintRow key={hint.rule_id} hint={hint} />
                  ))}
                </ul>
              </Panel>
            </div>
          </div>

          <Panel
            title="证据与审计"
            hint={`${decision.evidence.length} 条规则证据 · ${decision.skipped.length} 条跳过`}
            actions={
              <div className="flex flex-wrap gap-2">
                <Button size="sm" variant="ghost" onClick={onGoHistory}>
                  查看历史
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setDrawerOpen(true)}>
                  查看证据与事实
                </Button>
              </div>
            }
          >
            <div className="grid gap-x-6 gap-y-1 text-[11.5px] text-muted md:grid-cols-2">
              <p>
                规则版本：<span className="font-mono text-fg">{decision.rule_version}</span> · 参数版本：
                <span className="font-mono text-fg">{decision.param_version}</span>
              </p>
              <p>
                事实摘要：<span className="font-mono text-fg" title={decision.facts_digest}>{shortDigest(decision.facts_digest)}</span>
              </p>
              <p>
                决策摘要：<span className="font-mono text-fg" title={decision.decision_digest}>{shortDigest(decision.decision_digest)}</span>
              </p>
              <p>
                上证指数日线：
                <span className="font-mono text-fg">
                  {data.index_context.available ? `${data.index_context.bars} 条可用` : "缺失（相关分支 skipped）"}
                </span>
              </p>
              <p>
                评估交易日：<span className="font-mono text-fg">{decision.history_days}</span> · 本次载入/剔除不可用：
                <span className="font-mono text-fg">
                  {data.evaluated_rows}/{data.excluded_unavailable}
                </span>
              </p>
              <p>
                状态切换：
                <span className="font-mono text-fg">
                  {decision.transition.changed
                    ? decision.transition.axis_flip_evidence.join(" · ")
                    : "与前一日无变化"}
                </span>
              </p>
            </div>
            {decision.skipped.length > 0 && (
              <ul className="mt-3 space-y-1 border-t border-line-soft pt-2">
                {decision.skipped.slice(0, 4).map((item, index) => (
                  <li key={`${item.rule_id}-${item.code}-${index}`} className="text-[11.5px] leading-relaxed text-muted">
                    <span className="font-mono text-primary">{item.rule_id}</span>{" "}
                    <span className="font-mono text-[10.5px] text-faint">{item.code}</span> · {item.detail}
                  </li>
                ))}
                {decision.skipped.length > 4 && (
                  <li className="text-[11px] text-faint">还有 {decision.skipped.length - 4} 条，见证据抽屉。</li>
                )}
              </ul>
            )}
          </Panel>

          {drawerOpen && (
            <EvidenceDrawer
              decision={decision}
              indexContext={data.index_context}
              evaluatedRows={data.evaluated_rows}
              excludedUnavailable={data.excluded_unavailable}
              onClose={() => setDrawerOpen(false)}
            />
          )}
        </>
        </LayerSplit>
      )}
    </div>
  );
}
