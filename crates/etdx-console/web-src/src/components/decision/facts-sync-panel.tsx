import { ErrorLine, Panel } from "@/components/panel";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/input";
import { StatusSwitch } from "@/components/status";
import { notify } from "@/components/toast";
import { useSyncDecisionFacts } from "@/api/decision";
import { settingValue, useSettings, useUpdateSettings } from "@/api/settings";
import { fieldLabel, formatFactValue } from "@/lib/decision";

function settingHour(value: unknown, fallback: number): number {
  const parsed = Number(value);
  return Number.isInteger(parsed) && parsed >= 0 && parsed <= 23 ? parsed : fallback;
}

export function FactsSyncPanel() {
  const mutation = useSyncDecisionFacts();
  const settings = useSettings();
  const updateSettings = useUpdateSettings();
  const result = mutation.data;
  const syncEnabled = Boolean(settingValue(settings.data, "decision.fact.sync_enabled"));
  const syncHour = settingHour(settingValue(settings.data, "decision.fact.sync_hour"), 16);

  const saveSetting = (key: string, value: unknown, label: string) => {
    updateSettings.mutate(
      { [key]: value },
      {
        onSuccess: () => notify(`${label}已保存`, "ok"),
        onError: () => notify(`${label}保存失败`, "err"),
      },
    );
  };

  return (
    <Panel
      title="网关汇总 T1 事实"
      hint="收盘后自动汇总 · 写事实/指数日线与审计"
      actions={
        <Button
          size="sm"
          onClick={() => mutation.mutate()}
          disabled={mutation.isPending}
        >
          {mutation.isPending ? "汇总中…" : "汇总最新交易日"}
        </Button>
      }
    >
      <p className="text-[11.5px] leading-relaxed text-muted">
        仅在交易日 15:05（Asia/Shanghai）之后或非交易时段可用：从本地网关读取涨跌停明细、上证指数日线、A
        股列表、停牌列表、快照与昨日涨停股日线，按 D27/D36 口径计算最新收盘交易日并原子写入
        market_daily_fact 与指数日线。交易时段会被拒绝；缺失或不完整字段留空并展示诊断，不补零、不猜测。
      </p>
      <p className="mt-1 text-[11px] leading-relaxed text-faint">
        不改规则/参数/门控、不调用外部模型、不下单；汇总结果与本地导入都需要人工复核数据口径。
      </p>

      <div className="mt-3 space-y-2 rounded-[3px] border border-line-soft px-3 py-2">
        <div className="flex flex-wrap items-center gap-2">
          <div className="min-w-0 flex-1">
            <p className="text-[12px] text-fg">自动盘后汇总</p>
            <p className="text-[10.5px] text-faint">
              工作日 {String(syncHour).padStart(2, "0")}:00 后按上海时间自动汇总；已有当日网关事实则跳过。
              默认关闭。
            </p>
          </div>
          <Select
            value={String(syncHour)}
            disabled={updateSettings.isPending || !syncEnabled}
            aria-label="自动汇总时间"
            className="h-7 text-[12px]"
            onChange={(event) =>
              saveSetting(
                "decision.fact.sync_hour",
                Number(event.target.value),
                "自动汇总时间",
              )
            }
          >
            {Array.from({ length: 9 }, (_, index) => index + 15).map((hour) => (
              <option key={hour} value={hour}>
                {String(hour).padStart(2, "0")}:00
              </option>
            ))}
          </Select>
          <StatusSwitch
            checked={syncEnabled}
            disabled={updateSettings.isPending || settings.isLoading}
            aria-label="启用自动盘后汇总"
            onCheckedChange={(enabled) =>
              saveSetting("decision.fact.sync_enabled", enabled, "自动盘后汇总")
            }
          />
        </div>
        <p className="text-[10.5px] leading-relaxed text-faint">
          按 Asia/Shanghai 时间检查；仅跳过周末，不含交易所节假日历；交易时段会被门控拒绝，
          失败不写库并在下次检查重试。
        </p>
        {updateSettings.isError && <ErrorLine error={updateSettings.error} />}
      </div>

      <ErrorLine error={mutation.error} />

      {result && (
        <div
          role="status"
          className="mt-3 rounded-[3px] border border-line-soft bg-raised/40 p-2.5 text-[11.5px] leading-relaxed text-muted"
        >
          <p className="font-medium text-fg">
            已汇总 {result.trade_date}（上一交易日 {result.previous_trade_date}）·
            {result.facts_created > 0 ? "新增" : "更新"}事实 · 指数日线{" "}
            {result.index_bars_imported} 条
          </p>
          <p className="mt-1">
            上证涨跌幅 {formatFactValue("index_pct", result.fact.index_pct)} · 涨停{" "}
            {result.fact.limit_up_count ?? "缺失"} 家 / 炸板 {result.fact.broken_count ?? "缺失"}{" "}
            家 / 跌停 {result.fact.limit_down_count ?? "缺失"} 家
          </p>
          <p className="mt-1">
            样本：A 股 {result.inputs.universe.a_shares}、停牌 {result.inputs.universe.suspended}、
            快照 {result.inputs.universe.snapshots}；昨日涨停候选{" "}
            {result.inputs.ladder.yesterday_limit_up_candidates}（一字{" "}
            {result.inputs.ladder.yesterday_yizi_detected}，未判定{" "}
            {result.inputs.ladder.yesterday_yizi_unknown}）。
          </p>
          {result.inputs.universe.missing_snapshots > 0 ||
          result.inputs.universe.unusable_snapshots > 0 ? (
            <p className="mt-1 text-primary">
              快照缺失 {result.inputs.universe.missing_snapshots}、无效{" "}
              {result.inputs.universe.unusable_snapshots}。
            </p>
          ) : null}
          {result.missing_core_fields.length > 0 && (
            <p className="mt-1 text-primary">
              缺失核心字段：
              {result.missing_core_fields.map((field) => fieldLabel(field)).join("、")}
            </p>
          )}
          {result.diagnostics.length > 0 && (
            <div className="mt-1 text-primary">
              {result.diagnostics.map((line, index) => (
                <p key={`${index}-${line}`}>诊断：{line}</p>
              ))}
            </div>
          )}
          <p className="mt-1 text-faint">{result.disclaimer}</p>
        </div>
      )}
    </Panel>
  );
}
