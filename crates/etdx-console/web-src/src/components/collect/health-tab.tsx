import { useState } from "react";
import { DatasetHealthPanel } from "@/components/dataset-health";
import { ErrorLine, Panel } from "@/components/panel";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { notify } from "@/components/toast";
import { useNewsSeed, useCoverage } from "@/api/monitor";
import { errorText } from "@/lib/errors";
import { formatCount, formatDateTime } from "@/lib/format";
import type { DatasetHealth, Task } from "@/lib/types";

function localDate(offsetDays = 0): string {
  const date = new Date();
  date.setDate(date.getDate() + offsetDays);
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${date.getFullYear()}-${month}-${day}`;
}

const COVERAGE_DATASETS = [
  { value: "kline.daily", label: "日 K 线（需代码）" },
  { value: "news.market", label: "市场快讯（全局）" },
  { value: "news.announcement", label: "公司公告（全局）" },
];

export function HealthTab({
  tasks,
  onRunTask,
  onGoTasks,
  onOpenData,
}: {
  tasks: Task[];
  onRunTask: (task: Task) => void;
  onGoTasks: () => void;
  onOpenData: () => void;
}) {
  const newsSeed = useNewsSeed();
  const [dataset, setDataset] = useState("kline.daily");
  const [code, setCode] = useState("sz000001");
  const [from, setFrom] = useState(() => localDate(-30));
  const [to, setTo] = useState(() => localDate(0));
  const [submitted, setSubmitted] = useState<{
    dataset: string;
    code: string;
    from: string;
    to: string;
  } | null>(null);
  const coverage = useCoverage(
    submitted?.dataset ?? null,
    submitted?.code ?? null,
    submitted?.from ?? "",
    submitted?.to ?? "",
    Boolean(submitted),
  );
  const needsCode = dataset.startsWith("kline") || dataset.includes("bar");

  const showCoverage = (row: DatasetHealth) => {
    setDataset(row.dataset);
    const nextCode = row.dataset.startsWith("kline") || row.dataset.includes("bar") ? code || "sz000001" : "";
    if (nextCode) setCode(nextCode);
    setSubmitted({
      dataset: row.dataset,
      code: row.dataset.startsWith("kline") || row.dataset.includes("bar") ? code || "sz000001" : "",
      from,
      to,
    });
  };

  const runHrefTask = submitted
    ? tasks.find((task) => task.dataset === submitted.dataset) ??
      tasks.find((task) => task.dataset.startsWith(submitted.dataset.split(".")[0] ?? submitted.dataset))
    : undefined;

  const seedNews = () => {
    newsSeed.mutate(undefined, {
      onSuccess: (result) =>
        notify(
          `已播种新闻任务：新建 ${result.created.length} 个，跳过 ${result.skipped.length} 个；新任务默认停用，请到任务页启用`,
          "ok",
        ),
      onError: (caught) => notify(errorText(caught), "err"),
    });
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <p className="text-[12px] text-muted">
          这里回答“数据还在更新吗”：按最后成功/尝试、水位延迟和连续失败判定，不单看上次状态。
        </p>
        <Button
          variant="outline"
          size="sm"
          className="ml-auto"
          disabled={newsSeed.isPending}
          onClick={seedNews}
        >
          {newsSeed.isPending ? "播种中…" : "播种新闻任务"}
        </Button>
      </div>

      <DatasetHealthPanel
        tasks={tasks}
        onRunTask={onRunTask}
        onShowCoverage={showCoverage}
        onOpenData={onOpenData}
      />

      <Panel title="覆盖率与缺口" hint="按工作日日历对比已存日期">
        <div className="flex flex-wrap items-end gap-2">
          <label className="text-[11px] text-faint">
            数据集
            <Select
              aria-label="覆盖率数据集"
              value={dataset}
              onChange={(event) => setDataset(event.target.value)}
              className="mt-1 block h-7 text-[12px]"
            >
              {COVERAGE_DATASETS.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.label}
                </option>
              ))}
              {!COVERAGE_DATASETS.some((item) => item.value === dataset) && (
                <option value={dataset}>{dataset}</option>
              )}
            </Select>
          </label>
          {needsCode && (
            <label className="text-[11px] text-faint">
              代码
              <Input
                aria-label="覆盖率代码"
                value={code}
                onChange={(event) => setCode(event.target.value)}
                placeholder="sz000001"
                className="mt-1 block h-7 w-28 font-mono text-[12px]"
              />
            </label>
          )}
          <label className="text-[11px] text-faint">
            从
            <Input
              aria-label="覆盖率开始日期"
              type="date"
              value={from}
              onChange={(event) => setFrom(event.target.value)}
              className="mt-1 block h-7 text-[12px]"
            />
          </label>
          <label className="text-[11px] text-faint">
            到
            <Input
              aria-label="覆盖率结束日期"
              type="date"
              value={to}
              onChange={(event) => setTo(event.target.value)}
              className="mt-1 block h-7 text-[12px]"
            />
          </label>
          <Button
            size="sm"
            disabled={!from || !to || (needsCode && !code.trim())}
            onClick={() =>
              setSubmitted({
                dataset,
                code: needsCode ? code.trim() : "",
                from,
                to,
              })
            }
          >
            查询覆盖
          </Button>
          <span className="text-[11px] text-faint">日历：工作日（workdays.range）</span>
        </div>

        <ErrorLine error={coverage.isError ? coverage.error : null} />
        {submitted && coverage.isLoading && (
          <p className="mt-3 text-[12px] text-muted">查询中…</p>
        )}
        {coverage.data && (
          <div className="mt-3 space-y-2">
            <p className="text-[12.5px] text-fg">
              {coverage.data.dataset}
              {coverage.data.code ? ` · ${coverage.data.code}` : ""} ·{" "}
              {coverage.data.from} → {coverage.data.to}：应有{" "}
              <span className="font-mono">{formatCount(coverage.data.expected)}</span> 个工作日，已有{" "}
              <span className="font-mono text-down">{formatCount(coverage.data.present)}</span>，缺失{" "}
              <span className="font-mono text-up">{formatCount(coverage.data.missing_count)}</span>
            </p>
            {coverage.data.missing.length === 0 ? (
              <p className="text-[12px] text-down">覆盖完整，没有缺失日期。</p>
            ) : (
              <div className="max-h-36 overflow-auto rounded-[3px] border border-line-soft p-2">
                <div className="flex flex-wrap gap-1">
                  {coverage.data.missing.map((day) => (
                    <span
                      key={day}
                      className="rounded-[3px] border border-up/30 bg-up/5 px-1.5 py-0.5 font-mono text-[11px] text-up"
                    >
                      {day}
                    </span>
                  ))}
                </div>
              </div>
            )}
            <div className="flex flex-wrap items-center gap-2">
              {runHrefTask ? (
                <Button
                  variant="outline"
                  size="sm"
                  disabled={!runHrefTask.enabled || runHrefTask.running}
                  title={
                    !runHrefTask.enabled
                      ? "对应任务已停用"
                      : runHrefTask.running
                        ? "对应任务正在运行"
                        : "立即运行对应任务补齐缺口"
                  }
                  onClick={() => onRunTask(runHrefTask)}
                >
                  运行补齐任务 #{runHrefTask.id}
                </Button>
              ) : (
                <Button variant="ghost" size="sm" onClick={onGoTasks}>
                  去任务页新建补齐任务
                </Button>
              )}
              <span className="text-[11px] text-faint">
                查询于 {formatDateTime(new Date().toISOString())}
              </span>
            </div>
          </div>
        )}
      </Panel>
    </div>
  );
}
