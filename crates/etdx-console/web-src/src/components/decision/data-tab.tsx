import { ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useDecisionReadiness } from "@/api/decision";
import { FACT_FIELDS, fieldLabel } from "@/lib/decision";
import { formatDateTime } from "@/lib/format";
import { DefinitionRow } from "@/components/decision/shared";
import { FactsBackfillPanel } from "@/components/decision/facts-backfill-panel";
import { FactsImportPanel } from "@/components/decision/facts-import-panel";
import { FactsSyncPanel } from "@/components/decision/facts-sync-panel";
import { LayerFactsPanel } from "@/components/decision/layer-facts-panel";
import { LayerRulesPanel } from "@/components/decision/layer-rules-panel";

export function DataTab() {
  const readiness = useDecisionReadiness();
  const data = readiness.data;

  if (readiness.isLoading) {
    return (
      <div className="space-y-4">
        <Panel>
          <div className="space-y-2">
            <Skeleton className="h-6 w-56" />
            <Skeleton className="h-24 w-full" />
          </div>
        </Panel>
        <Panel>
          <Skeleton className="h-40 w-full" />
        </Panel>
      </div>
    );
  }

  if (readiness.isError || !data) {
    return (
      <Panel title="数据就绪状态无法加载">
        <ErrorLine error={readiness.isError ? readiness.error : "就绪状态为空"} />
      </Panel>
    );
  }

  return (
    <div className="space-y-4">
      <Panel
        title="决策输入就绪"
        hint={`${data.rule_version} · ${data.param_version}`}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Badge tone={data.ready ? "ok" : "warn"}>{data.ready ? "T1 事实就绪" : "T1 事实未就绪"}</Badge>
            <Badge tone={data.full_gate_ready ? "ok" : "warn"}>
              {data.full_gate_ready ? "硬门输入完整" : "硬门输入不完整"}
            </Badge>
            <Button size="sm" variant="ghost" onClick={() => void readiness.refetch()} disabled={readiness.isFetching}>
              {readiness.isFetching ? "刷新中…" : "刷新"}
            </Button>
          </div>
        }
      >
        <div className="grid gap-4 lg:grid-cols-2">
          <div className="rounded-[3px] border border-line-soft bg-raised/40 p-3">
            <div className="flex items-center gap-2">
              <h3 className="text-[12.5px] font-semibold text-fg">T1 市场日事实</h3>
              <span className="font-mono text-[10.5px] text-faint">market_daily_fact</span>
            </div>
            <dl className="mt-2">
              <DefinitionRow label="已落库交易日">{data.market_fact.count}</DefinitionRow>
              <DefinitionRow label="最新交易日">
                <span className="font-mono">{data.market_fact.latest_trade_date ?? "—"}</span>
              </DefinitionRow>
              <DefinitionRow label="最新可用时间">
                <span className="font-mono">
                  {data.market_fact.latest_available_at
                    ? formatDateTime(data.market_fact.latest_available_at)
                    : "—"}
                </span>
              </DefinitionRow>
              <DefinitionRow label="最新日核心字段">
                <Badge tone={data.market_fact.latest_core_complete ? "ok" : "warn"}>
                  {data.market_fact.latest_core_complete ? "完整" : "缺失"}
                </Badge>
              </DefinitionRow>
            </dl>
            {data.market_fact.missing_core_fields.length > 0 && (
              <p className="mt-2 text-[11.5px] leading-relaxed text-primary">
                缺失核心字段：
                {data.market_fact.missing_core_fields.map((field) => fieldLabel(field)).join("、")}
              </p>
            )}
            <p className="mt-2 text-[11.5px] leading-relaxed text-muted">{data.market_fact.note}</p>
          </div>

          <div className="rounded-[3px] border border-line-soft bg-raised/40 p-3">
            <div className="flex items-center gap-2">
              <h3 className="text-[12.5px] font-semibold text-fg">指数上下文</h3>
              <span className="font-mono text-[10.5px] text-faint">kline_bars · {data.index_context.code}</span>
            </div>
            <dl className="mt-2">
              <DefinitionRow label="日线条数">{data.index_context.bars}</DefinitionRow>
              <DefinitionRow label="最新交易日">
                <span className="font-mono">{data.index_context.latest_trade_date ?? "—"}</span>
              </DefinitionRow>
              <DefinitionRow label="是否可用">
                <Badge tone={data.index_context.available ? "ok" : "warn"}>
                  {data.index_context.available ? "可用" : "缺失"}
                </Badge>
              </DefinitionRow>
            </dl>
            <p className="mt-2 text-[11.5px] leading-relaxed text-muted">{data.index_context.note}</p>
          </div>
        </div>
      </Panel>

      <FactsSyncPanel />

      <FactsBackfillPanel />

      <FactsImportPanel />

      <LayerFactsPanel />

      <LayerRulesPanel />

      <div className="grid gap-4 lg:grid-cols-2">
        <Panel title="未编码 / 挂起项" hint="明确展示，不伪装已生效">
          <ul className="space-y-2">
            {data.pending.map((item) => (
              <li key={item.rule_id} className="border-b border-line-soft/60 pb-2 last:border-b-0 last:pb-0">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-mono text-[11.5px] text-primary">{item.rule_id}</span>
                  <Badge tone={item.status === "suspended" ? "warn" : item.status === "manual" ? "warn" : "default"}>
                    {item.status === "suspended"
                      ? "挂起"
                      : item.status === "manual"
                        ? "人工核对"
                        : "未启用"}
                  </Badge>
                </div>
                <p className="mt-0.5 text-[11.5px] leading-relaxed text-muted">{item.note}</p>
              </li>
            ))}
          </ul>
        </Panel>

        <Panel title="当前边界" hint="P0 只读市场层">
          <ul className="space-y-1.5">
            {data.limitations.map((item) => (
              <li key={item} className="text-[11.5px] leading-relaxed text-muted">
                · {item}
              </li>
            ))}
          </ul>
          <div className="mt-3 flex flex-wrap gap-2 border-t border-line-soft pt-2.5">
            <a
              href="#/collect"
              className="inline-flex h-7 items-center rounded-[3px] border border-line bg-raised px-2.5 text-xs text-fg hover:border-muted"
            >
              去采集工作台
            </a>
            <a
              href="#/data"
              className="inline-flex h-7 items-center rounded-[3px] border border-line bg-raised px-2.5 text-xs text-fg hover:border-muted"
            >
              我的数据
            </a>
          </div>
        </Panel>
      </div>

      <Panel title="P0 事实字段口径" hint="只读；缺失字段不补零、不推测">
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-[12px]">
            <thead>
              <tr className="border-b border-line">
                <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">字段</th>
                <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">名称</th>
                <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">单位</th>
                <th className="px-2 py-1.5 text-left text-[11px] font-medium text-faint">口径 / 用途</th>
              </tr>
            </thead>
            <tbody>
              {FACT_FIELDS.map((field) => {
                const missing = data.market_fact.missing_core_fields.includes(field.key);
                return (
                  <tr key={field.key} className="border-b border-line-soft/60 last:border-b-0">
                    <td className="px-2 py-1.5 font-mono text-[11px] text-fg">
                      {field.key}
                      {missing && <span className="ml-1.5 text-primary">缺失</span>}
                    </td>
                    <td className="px-2 py-1.5 text-fg">{field.label}</td>
                    <td className="px-2 py-1.5 text-muted">{field.unit}</td>
                    <td className="px-2 py-1.5 text-[11.5px] text-muted">{field.note}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        <p className="mt-2 text-[11px] text-faint">
          事实可用时间字段 available_at 必须早于或等于交易日 15:00（Asia/Shanghai，存储为 UTC 07:00）才会参与当日决策；指数日线目前取自 kline_bars 中 {data.index_context.code} 的日线。
        </p>
      </Panel>
    </div>
  );
}
