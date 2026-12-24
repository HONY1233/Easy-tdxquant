import { useSearchParams } from "react-router";
import { PageHeader } from "@/components/panel";
import { LayerSplit } from "@/components/layer-split";
import { useWorkbenchGates } from "@/api/workbench";
import { Badge } from "@/components/ui/badge";
import { TabBar } from "@/components/tabs";
import { TodayTab } from "@/components/decision/today-tab";
import { ResearchTab } from "@/components/decision/research-tab";
import { HistoryTab } from "@/components/decision/history-tab";
import { PaperTab } from "@/components/decision/paper-tab";
import { RulesTab } from "@/components/decision/rules-tab";
import { DataTab } from "@/components/decision/data-tab";

const TABS = [
  { id: "today", label: "今日" },
  { id: "research", label: "研判" },
  { id: "history", label: "历史" },
  { id: "paper", label: "组合" },
  { id: "rules", label: "规则" },
  { id: "data", label: "数据" },
] as const;

type DecisionTab = (typeof TABS)[number]["id"];

function normalizeTab(value: string | null): DecisionTab {
  return TABS.some((tab) => tab.id === value) ? (value as DecisionTab) : "today";
}

function normalizeDate(value: string | null): string {
  const trimmed = (value ?? "").trim();
  return /^\d{4}-\d{2}-\d{2}$/.test(trimmed) ? trimmed : "";
}

export function DecisionView() {
  const [params, setParams] = useSearchParams();
  const gates = useWorkbenchGates();
  const tab = normalizeTab(params.get("tab"));
  const date = normalizeDate(params.get("date"));
  const g3 = gates.data?.gates.find((gate) => gate.id === "G3");

  const updateParams = (mutate: (next: URLSearchParams) => void) => {
    const next = new URLSearchParams(params);
    mutate(next);
    setParams(next);
  };

  const setTab = (next: DecisionTab) => {
    updateParams((search) => {
      if (next === "today") search.delete("tab");
      else search.set("tab", next);
    });
  };

  const setDate = (next: string) => {
    updateParams((search) => {
      if (next) search.set("date", next);
      else search.delete("date");
    });
  };

  const openDay = (next: string) => {
    updateParams((search) => {
      search.set("date", next);
      search.delete("tab");
    });
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="03 / 决策台"
        title="交易决策台"
        note="规则先算：市场事实 → 确定性规则（D39 M4 / R-E / D38 / 硬门）。今日页附本地受限只读问答与规则事件提醒；研判为本地离线解释稿（append-only），附本地确定性盘后/盘前简报；历史页附 D40 纸面回放与导出；组合页为本地手工纸面仓位与规则 cap 对照；数据页支持收盘后网关手动/定时汇总、历史区间回填与本地 JSON 导入 T1 事实/sh000001 指数日线；不接外部模型改规则、不改参数、不下单。"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Badge tone="run">P0 规则 · P1 研判 · P2 回放/简报 · P3 问答/提醒/纸面组合</Badge>
            <Badge>规则先行</Badge>
          </div>
        }
      />

      <TabBar
        tabs={TABS}
        value={tab}
        onChange={setTab}
        label="决策台分区"
        idPrefix="decision"
      />

      {g3 && g3.status !== "ready" && (
        <div
          role="status"
          className="flex flex-wrap items-center gap-2 rounded-[4px] border border-warn/35 bg-warn/10 px-3 py-2 text-[11.5px] text-warn"
        >
          <Badge tone={g3.status === "blocked" ? "err" : "warn"}>
            G3 {g3.status === "gated" ? "等待上游" : g3.status === "blocked" ? "阻塞" : "部分就绪"}
          </Badge>
          <span className="min-w-0 flex-1">
            规则判定：{g3.readiness}
            {g3.gap ? ` · ${g3.gap}` : ""}
          </span>
          <a href="#/overview" className="shrink-0 text-primary hover:underline">
            查看 G1–G5 门控 →
          </a>
        </div>
      )}

      <div
        role="tabpanel"
        id={`decision-panel-${tab}`}
        aria-labelledby={`decision-tab-${tab}`}
      >
        {tab === "today" && (
          <TodayTab
            date={date}
            onDateChange={setDate}
            onGoData={() => setTab("data")}
            onGoHistory={() => setTab("history")}
          />
        )}
        {tab === "research" && (
          <LayerSplit layer="explanation" title="P1 研判与简报" provider="LLM 可选">
            <ResearchTab date={date} onDateChange={setDate} />
          </LayerSplit>
        )}
        {tab === "history" && <HistoryTab onOpenDate={openDay} />}
        {tab === "paper" && <PaperTab date={date} onDateChange={setDate} />}
        {tab === "rules" && <RulesTab />}
        {tab === "data" && <DataTab />}
      </div>
    </div>
  );
}
