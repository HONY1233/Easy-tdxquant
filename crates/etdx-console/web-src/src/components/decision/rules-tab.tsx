import { ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { useDecisionRules } from "@/api/decision";
import {
  formatCap,
  groupRulesByStatus,
  ruleStatusLabel,
  ruleStatusTone,
} from "@/lib/decision";

const PARAM_LABELS: Record<string, string> = {
  stage_window: "阶段滚动窗口（交易日）",
  pos_h60_threshold: "M4 hi60 阈值",
  position_threshold: "R-E-02 位置阈值",
  high_broken_rate_pct: "H-HEAT-01 炸板率阈值（%）",
  breadth_min: "广度阈值 / 亏钱效应下限",
  ice_zt_max: "冰点候选涨停数上限",
  cluster_gap_days: "冰点簇合并间隔（交易日）",
  break_confirm_days: "指数连续跌破天数",
  kp_confirm_lag: "KP 严格完成滞后（交易日）",
};

const STATUS_ORDER = ["active", "descriptive", "suspended", "not_enabled"];

export function RulesTab() {
  const rules = useDecisionRules();
  const data = rules.data;

  if (rules.isLoading) {
    return (
      <div className="space-y-4">
        <Panel>
          <div className="space-y-2">
            <Skeleton className="h-5 w-60" />
            <Skeleton className="h-24 w-full" />
          </div>
        </Panel>
        <Panel>
          <div className="space-y-2">
            {Array.from({ length: 6 }).map((_, index) => (
              <Skeleton key={index} className="h-10 w-full" />
            ))}
          </div>
        </Panel>
      </div>
    );
  }

  if (rules.isError || !data) {
    return (
      <Panel title="规则目录无法加载">
        <ErrorLine error={rules.isError ? rules.error : "规则目录为空"} />
      </Panel>
    );
  }

  const groups = groupRulesByStatus(data.rules);

  return (
    <div className="space-y-4">
      <Panel title="规则版本与参数" hint="服务端编译参数；本页只展示，不提供在线修改">
        <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
          <Badge tone="run">{data.rule_version}</Badge>
          <Badge>{data.param_version}</Badge>
          <span className="text-muted">确定性规则先算；AI 解释层在后续阶段接入，不得改参数、越门控或下单。</span>
        </div>
        <dl className="mt-3 grid gap-x-6 gap-y-1 sm:grid-cols-2 xl:grid-cols-3">
          {Object.entries(data.params).map(([key, value]) => (
            <div key={key} className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
              <dt className="text-[11.5px] text-muted">
                {PARAM_LABELS[key] ?? key}
                <span className="ml-1 font-mono text-[10.5px] text-faint">{key}</span>
              </dt>
              <dd className="font-mono text-[12px] text-fg">{value}</dd>
            </div>
          ))}
        </dl>
      </Panel>

      {STATUS_ORDER.map((status) => {
        const entries = groups[status] ?? [];
        if (entries.length === 0) return null;
        return (
          <Panel
            key={status}
            title={`${ruleStatusLabel(status)}规则`}
            hint={`${entries.length} 条`}
            actions={<Badge tone={ruleStatusTone(status)}>{ruleStatusLabel(status)}</Badge>}
          >
            <ul className="space-y-2.5">
              {entries.map((rule) => (
                <li key={rule.rule_id} className="border-b border-line-soft/60 pb-2.5 last:border-b-0 last:pb-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-mono text-[11.5px] text-primary">{rule.rule_id}</span>
                    <span className="text-[12.5px] font-medium text-fg">{rule.name}</span>
                    <span className="rounded-[2px] border border-line-soft px-1.5 text-[10.5px] text-faint">{rule.layer}</span>
                    <span className="ml-auto">
                      <Badge tone={ruleStatusTone(rule.status)}>{ruleStatusLabel(rule.status)}</Badge>
                    </span>
                  </div>
                  <p className="mt-1 text-[12px] leading-relaxed text-muted">{rule.summary}</p>
                  <p className="mt-0.5 text-[11.5px] leading-relaxed text-faint">
                    缺失/未知处理：{rule.missing_behavior}
                  </p>
                </li>
              ))}
            </ul>
          </Panel>
        );
      })}

      <div className="grid gap-4 lg:grid-cols-2">
        <Panel title="阶段预算表" hint="D39 M4 四相位状态机">
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line">
                  <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">相位</th>
                  <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">状态</th>
                  <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">Band</th>
                  <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">总仓上限</th>
                  <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">说明</th>
                </tr>
              </thead>
              <tbody>
                {data.phase_bands.map((row) => (
                  <tr key={row.phase} className="border-b border-line-soft/60 align-top last:border-b-0">
                    <td className="px-2 py-1.5 whitespace-nowrap text-fg">
                      {row.label} <span className="font-mono text-[10.5px] text-faint">{row.phase}</span>
                    </td>
                    <td className="px-2 py-1.5">
                      <Badge tone={row.status === "unknown" ? "warn" : "default"}>
                        {row.status === "unknown" ? "UNKNOWN" : "生效"}
                      </Badge>
                    </td>
                    <td className="px-2 py-1.5 font-mono text-fg">
                      {row.band ?? "—"} {row.band_label ? `· ${row.band_label}` : ""}
                    </td>
                    <td className="px-2 py-1.5 font-mono text-fg">
                      {formatCap(row.cap_pct)}
                    </td>
                    <td className="px-2 py-1.5 text-[11.5px] text-muted">{row.note}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {data.stage_allow && (
            <div className="mt-3 border-t border-line-soft pt-2.5">
              <p className="text-[11px] tracking-wide text-faint">阶段原始 allow（合取前，P0 保守口径）</p>
              <dl className="mt-1 space-y-1">
                {Object.entries(data.stage_allow).map(([phaseCode, actions]) => (
                  <div key={phaseCode} className="flex flex-wrap items-baseline gap-2 text-[11.5px]">
                    <dt className="w-16 shrink-0 font-mono text-primary">{phaseCode}</dt>
                    <dd className="flex flex-wrap gap-1">
                      {actions.length === 0 ? (
                        <span className="text-faint">空（只减不增 / 暂不给出许可）</span>
                      ) : (
                        actions.map((action) => (
                          <span key={action} className="inline-flex rounded-[3px] border border-line px-1.5 text-[11px] leading-5 text-muted">
                            {action}
                          </span>
                        ))
                      )}
                    </dd>
                  </div>
                ))}
              </dl>
              {data.gate_policy && (
                <ul className="mt-2 space-y-0.5 text-[11px] leading-relaxed text-faint">
                  {Object.entries(data.gate_policy).map(([key, text]) => (
                    <li key={key}>
                      <span className="font-mono text-[10.5px]">{key}</span> · {text}
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}
          <div className="mt-3 space-y-1.5 text-[11.5px] leading-relaxed text-muted">
            <p>
              未启用 band：
              {data.disabled_bands.map((band) => (
                <span key={band} className="mr-1.5 inline-flex rounded-[2px] border border-line px-1.5 font-mono text-[10.5px] text-faint">
                  {band}
                </span>
              ))}
            </p>
            {data.description_labels.map((item) => (
              <p key={item.id}>
                <span className="font-mono text-[10.5px] text-faint">{item.id}</span> · {item.note}
              </p>
            ))}
          </div>
        </Panel>

        <Panel title="人工红线与未启用项" hint="不伪造通过或告警">
          <ul className="space-y-2">
            {data.manual_red_lines.map((item) => (
              <li key={item.id} className="flex items-start gap-2 border-b border-line-soft/60 pb-2 last:border-b-0 last:pb-0">
                <Badge tone="warn">人工核对</Badge>
                <div className="min-w-0">
                  <p className="text-[12px] text-fg">{item.id}</p>
                  <p className="text-[11.5px] leading-relaxed text-muted">{item.note}</p>
                </div>
              </li>
            ))}
          </ul>
          <ul className="mt-3 space-y-1.5 border-t border-line-soft pt-2.5">
            {data.not_enabled.map((item) => (
              <li key={item.group} className="text-[11.5px] leading-relaxed">
                <span className="text-fg">{item.group}</span>
                <p className="text-muted">{item.note}</p>
              </li>
            ))}
          </ul>
        </Panel>
      </div>

      <Panel title="约束与边界" hint="只读决策台">
        <ul className="space-y-1.5">
          {data.notes.map((note) => (
            <li key={note} className="text-[11.5px] leading-relaxed text-muted">
              · {note}
            </li>
          ))}
        </ul>
        <p className="mt-2 border-t border-line-soft pt-2 text-[11.5px] leading-relaxed text-faint">
          {String(data.constraints.note ?? "")}
        </p>
      </Panel>
    </div>
  );
}
