import { useEffect, useRef } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { DecisionDayResponse, RuleDecision } from "@/api/decision";
import { FACT_FIELDS } from "@/lib/decision";
import { formatDateTime } from "@/lib/format";
import { shortDigest } from "@/lib/decision";
import { DefinitionRow, FactRow } from "@/components/decision/shared";

export function EvidenceDrawer({
  decision,
  indexContext,
  evaluatedRows,
  excludedUnavailable,
  onClose,
}: {
  decision: RuleDecision;
  indexContext: DecisionDayResponse["index_context"];
  evaluatedRows: number;
  excludedUnavailable: number;
  onClose: () => void;
}) {
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const dialogRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        closeRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const dialog = dialogRef.current;
      if (!dialog) return;
      const focusables = Array.from(
        dialog.querySelectorAll<HTMLElement>(
          'button, [href], input, select, textarea, [tabindex]:not([tabindex="-1"])',
        ),
      ).filter((element) => !element.hasAttribute("disabled"));
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    dialogRef.current?.focus();
    return () => {
      window.removeEventListener("keydown", onKey);
      if (previous && typeof previous.focus === "function") previous.focus();
    };
  }, []);

  return (
    <div
      className="fixed inset-0 z-40 flex justify-end bg-black/50"
      onClick={onClose}
      role="presentation"
    >
      <div
        ref={dialogRef}
        tabIndex={-1}
        className="flex h-full w-[620px] max-w-[96vw] flex-col border-l border-line bg-panel outline-none"
        onClick={(event) => event.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label={`${decision.trade_date} 决策证据与事实`}
      >
        <header className="flex items-center gap-2 border-b border-line-soft px-4 py-2.5">
          <h2 className="text-[13px] font-semibold text-fg">{decision.trade_date} 证据与事实</h2>
          <Badge>{decision.phase.label}</Badge>
          <Badge>{decision.quadrant.label}</Badge>
          <Button variant="ghost" size="sm" className="ml-auto" onClick={onClose}>
            关闭
          </Button>
        </header>

        <div className="min-h-0 flex-1 space-y-4 overflow-auto px-4 py-3">
          <section>
            <h3 className="mb-1.5 text-[12px] font-semibold text-fg">输入事实快照</h3>
            <div className="grid grid-cols-2 gap-x-4 max-sm:grid-cols-1">
              {FACT_FIELDS.map((field) => (
                <FactRow
                  key={field.key}
                  field={field}
                  fact={decision.fact as unknown as Record<string, unknown>}
                />
              ))}
            </div>
            <dl className="mt-2">
              <DefinitionRow label="可用时间 available_at">{formatDateTime(decision.fact.available_at)}</DefinitionRow>
              <DefinitionRow label="采集时间 captured_at">{formatDateTime(decision.fact.captured_at)}</DefinitionRow>
              <DefinitionRow label="数据版本 data_version">
                <span className="font-mono">{decision.data_version}</span>
              </DefinitionRow>
              <DefinitionRow label="来源运行 source_run_ids">
                <span className="font-mono">{decision.fact.source_run_ids ?? "缺失"}</span>
              </DefinitionRow>
            </dl>
          </section>

          <section>
            <h3 className="mb-1.5 text-[12px] font-semibold text-fg">
              规则证据 <span className="font-normal text-faint">（{decision.evidence.length} 条）</span>
            </h3>
            <ul className="space-y-2">
              {decision.evidence.map((item, index) => (
                <li
                  key={`${item.rule_id}-${item.title}-${index}`}
                  className="rounded-[3px] border border-line-soft bg-raised/40 px-2.5 py-2"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-mono text-[11px] text-primary">{item.rule_id}</span>
                    <span className="text-[12px] text-fg">{item.title}</span>
                  </div>
                  <p className="mt-0.5 text-[11.5px] leading-relaxed text-muted">{item.summary}</p>
                  <div className="mt-1 flex flex-wrap gap-1">
                    {item.fields.map((field) => (
                      <span
                        key={field}
                        className="rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-faint"
                      >
                        {field}
                      </span>
                    ))}
                  </div>
                </li>
              ))}
            </ul>
          </section>

          <section>
            <h3 className="mb-1.5 text-[12px] font-semibold text-fg">
              跳过与未评估 <span className="font-normal text-faint">（{decision.skipped.length} 条）</span>
            </h3>
            {decision.skipped.length === 0 ? (
              <p className="text-[11.5px] text-muted">本次没有跳过的规则分支。</p>
            ) : (
              <ul className="space-y-1.5">
                {decision.skipped.map((item, index) => (
                  <li key={`${item.rule_id}-${item.code}-${index}`} className="text-[11.5px] leading-relaxed">
                    <span className="font-mono text-primary">{item.rule_id}</span>{" "}
                    <span className="font-mono text-[10.5px] text-faint">{item.code}</span>
                    <p className="text-muted">{item.detail}</p>
                  </li>
                ))}
              </ul>
            )}
          </section>

          <section>
            <h3 className="mb-1.5 text-[12px] font-semibold text-fg">切换留痕</h3>
            <dl>
              <DefinitionRow label="前一日相位">
                <span className="font-mono">{decision.transition.previous_phase ?? "—"}</span>
              </DefinitionRow>
              <DefinitionRow label="前一日象限">
                <span className="font-mono">{decision.transition.previous_quadrant ?? "—"}</span>
              </DefinitionRow>
              <DefinitionRow label="前一日 veto">
                <span className="font-mono">{decision.transition.previous_veto_tier ?? "—"}</span>
              </DefinitionRow>
              <DefinitionRow label="轴翻转证据">
                <span className="font-mono text-[11px]">
                  {decision.transition.axis_flip_evidence.length > 0
                    ? decision.transition.axis_flip_evidence.join(" · ")
                    : "无变化"}
                </span>
              </DefinitionRow>
            </dl>
          </section>

          <section>
            <h3 className="mb-1.5 text-[12px] font-semibold text-fg">技术标识与口径</h3>
            <dl>
              <DefinitionRow label="规则版本">
                <span className="font-mono">{decision.rule_version}</span>
              </DefinitionRow>
              <DefinitionRow label="参数版本">
                <span className="font-mono">{decision.param_version}</span>
              </DefinitionRow>
              <DefinitionRow label="决策时点">
                <span className="font-mono" title={decision.decision_time}>
                  {formatDateTime(decision.decision_time)}
                </span>
              </DefinitionRow>
              <DefinitionRow label="事实摘要">
                <span className="font-mono" title={decision.facts_digest}>
                  {shortDigest(decision.facts_digest)}
                </span>
              </DefinitionRow>
              <DefinitionRow label="决策摘要">
                <span className="font-mono" title={decision.decision_digest}>
                  {shortDigest(decision.decision_digest)}
                </span>
              </DefinitionRow>
              <DefinitionRow label="参与评估交易日">{decision.history_days}</DefinitionRow>
              <DefinitionRow label="本次载入 / 剔除不可用">
                {evaluatedRows} / {excludedUnavailable}
              </DefinitionRow>
              <DefinitionRow label="上证指数日线">
                <span className="font-mono">
                  {indexContext.code} · {indexContext.bars} 条 ·{" "}
                  {indexContext.available ? "可用" : "缺失（相关分支 skipped）"}
                </span>
              </DefinitionRow>
            </dl>
          </section>
        </div>
      </div>
    </div>
  );
}
