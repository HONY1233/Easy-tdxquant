import { useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useLayerRules, type LayerRuleResult } from "@/api/decision";

function statusMeta(status: string): {
  label: string;
  tone: "default" | "ok" | "warn" | "err" | "run";
} {
  switch (status) {
    case "computed":
      return { label: "已计算", tone: "run" };
    case "triggered":
      return { label: "命中", tone: "warn" };
    case "clear":
      return { label: "未命中", tone: "ok" };
    case "unknown":
      return { label: "UNKNOWN", tone: "warn" };
    case "disabled":
      return { label: "默认关闭", tone: "default" };
    case "not_enabled":
      return { label: "未启用", tone: "default" };
    default:
      return { label: status || "未知", tone: "default" };
  }
}

function RuleRow({ rule }: { rule: LayerRuleResult }) {
  const meta = statusMeta(rule.status);
  return (
    <div className="rounded-[3px] border border-line-soft bg-raised/30 p-2.5">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-[11.5px] text-primary">{rule.rule_id}</span>
        <span className="text-[12px] font-medium text-fg">{rule.name}</span>
        <Badge tone={meta.tone}>{meta.label}</Badge>
        <span className="ml-auto font-mono text-[10px] text-faint">{rule.layer}</span>
      </div>
      <p className="mt-1 text-[11.5px] leading-relaxed text-muted">{rule.summary}</p>
      {rule.missing_inputs.length > 0 && (
        <p className="mt-1 text-[10.5px] leading-relaxed text-primary">
          缺失输入：{rule.missing_inputs.join("、")}
        </p>
      )}
      {rule.missing_definitions.length > 0 && (
        <p className="mt-0.5 text-[10.5px] leading-relaxed text-faint">
          缺失定义：{rule.missing_definitions.join("；")}
        </p>
      )}
      <details className="mt-1.5">
        <summary className="cursor-pointer text-[10.5px] text-faint">查看证据</summary>
        <pre className="mt-1 max-h-64 overflow-auto whitespace-pre-wrap rounded-[3px] border border-line-soft bg-bg p-2 font-mono text-[10px] leading-relaxed text-muted">
          {JSON.stringify(rule.output, null, 2)}
        </pre>
      </details>
    </div>
  );
}

export function LayerRulesPanel() {
  const [date, setDate] = useState("");
  const validDate = /^\d{4}-\d{2}-\d{2}$/.test(date) ? date : "";
  const rules = useLayerRules(validDate || undefined);
  const data = rules.data;

  return (
    <Panel
      title="T2–T4 规则诊断"
      hint="正式诊断 v1 · 仅展示观察与证据，不参与动作许可"
      actions={<Badge tone="warn">正式诊断 v1 · 未接入动作许可</Badge>}
    >
      <p className="text-[11.5px] leading-relaxed text-muted">
        R-L-01~04 / R-T-01~04 / R-S-01~02 按版本化 v1 参数做确定性诊断，所有结果只读、不改变动作许可/门控/参数，不调用外部模型、不下单。字段缺失或历史不足返回 UNKNOWN 并列出缺失输入，绝不视为通过；R-S-03~07 依赖计划/白名单/行情/持仓输入，v1 未启用。
      </p>

      <div className="mt-3 flex flex-wrap items-end gap-3 rounded-[3px] border border-line-soft px-3 py-2.5">
        <label className="flex flex-col gap-1 text-[10.5px] text-faint">
          规则诊断日期
          <Input
            type="date"
            aria-label="规则诊断日期"
            value={date}
            className="h-7 text-[12px]"
            onChange={(event) => setDate(event.target.value)}
          />
        </label>
        <span className="pb-1 text-[10.5px] text-faint">留空显示最新分层事实日</span>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => void rules.refetch()}
          disabled={rules.isFetching}
        >
          {rules.isFetching ? "刷新中…" : "刷新"}
        </Button>
      </div>

      <ErrorLine error={rules.error} />
      {data && (
        <div role="status" className="mt-2 space-y-2 rounded-[3px] border border-line-soft bg-raised/40 p-2.5 text-[11.5px] leading-relaxed text-muted">
          <p className="font-medium text-fg">
            交易日 {data.trade_date} · {data.rules.length} 条规则 · {data.rule_version} /{" "}
            {data.param_version}
          </p>
          <p className="text-faint">
            输入：题材 {data.inputs.themes} / 个股涨停 {data.inputs.stock_limits} / 百日新高板块{" "}
            {data.inputs.new_high_leaders} · 市场上下文{" "}
            {data.inputs.market_context_available ? "可用" : "缺失"}
          </p>
          {data.missing_inputs.length > 0 && (
            <p className="text-primary">全局缺失输入：{data.missing_inputs.join("、")}</p>
          )}
          <div className="space-y-2">
            {data.rules.map((rule) => (
              <RuleRow key={rule.rule_id} rule={rule} />
            ))}
          </div>
          <p className="text-faint">{data.disclaimer}</p>
        </div>
      )}
    </Panel>
  );
}
