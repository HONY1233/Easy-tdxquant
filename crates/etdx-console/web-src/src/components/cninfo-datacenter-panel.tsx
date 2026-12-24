import { useMemo, useState } from "react";
import { Panel, EmptyState, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/input";
import { notify } from "@/components/toast";
import {
  CNINFO_DATACENTER_DATASETS,
  useCninfoDataCenter,
  useCreateCninfoTask,
  useSyncCninfoDataCenter,
} from "@/api/cninfo";

const FIELD_LABELS: Record<string, string> = {
  enddate: "报告期",
  varydate: "变动日期",
  declaredate: "公告日期",
  f018D: "公告日期",
  f020D: "股权登记日",
  f023D: "除权除息日",
  f001V: "报告期",
  f007V: "分红方案",
  f001N: "股东户数",
  f009N: "较上期变化(%)",
  f002V: "变动原因",
  f021N: "已流通股份",
  f022N: "人民币普通股",
  f023N: "境内上市外资股",
  f024N: "境外上市外资股",
  f028N: "流通受限股份",
  f003N: "总股本",
  f001D: "报告期",
  f005N: "股东名称",
  f004N: "股份性质",
  f006V: "增减变动",
  f003D: "解禁日期",
  f008N: "每股净资产",
  f010N: "每股资本公积金",
  f053N: "净利润增长率(%)",
  f052N: "营业总收入增长率(%)",
  f067N: "加权净资产收益率(%)",
  f042N: "流动比率",
  f043N: "速动比率",
  f041N: "资产负债比率(%)",
  f029N: "流动资产周转率",
  f026N: "固定资产周转率",
  f025N: "总资产周转率",
  f011N: "营业利润率(%)",
  f017N: "净利润率(%)",
  f078N: "毛利率(%)",
  f016N: "总资产报酬率(%)",
  f056N: "总资产增长率(%)",
  f058N: "营业利润增长率(%)",
  f054N: "净资产增长率(%)",
};

function fieldLabel(key: string): string {
  return FIELD_LABELS[key] ?? key;
}

function renderValue(value: unknown): string {
  if (value === null || value === undefined) return "—";
  if (typeof value === "string") return value || "—";
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  if (Array.isArray(value)) return value.map(renderValue).join(" / ");
  return JSON.stringify(value);
}

export function CninfoDataCenterPanel({ code }: { code: string }) {
  const [dataset, setDataset] = useState("main_indicators");
  const [notice, setNotice] = useState<string | null>(null);
  const sync = useSyncCninfoDataCenter();
  const createTask = useCreateCninfoTask();
  const query = useCninfoDataCenter(code, dataset, false, code.trim().length > 0);
  const data = query.data;
  const items = data?.items ?? [];
  const columns = useMemo(() => {
    const keys: string[] = [];
    for (const item of items.slice(0, 12)) {
      for (const key of Object.keys(item.payload ?? {})) {
        if (!keys.includes(key)) keys.push(key);
      }
    }
    return keys.slice(0, 24);
  }, [items]);

  const handleRefresh = () => {
    if (!code.trim()) {
      notify("请先输入股票代码", "err");
      return;
    }
    sync.mutate(
      { code: code.trim(), dataset },
      {
        onSuccess: (result) => {
          const message = `已刷新 ${result.label}：${result.items.length} 条`;
          setNotice(message);
          notify(message, "ok");
        },
        onError: (error) => {
          const message = error instanceof Error ? error.message : String(error);
          notify(message, "err");
        },
      },
    );
  };

  const handleCreateTask = () => {
    if (!code.trim()) {
      notify("请先输入股票代码", "err");
      return;
    }
    createTask.mutate(
      { code: code.trim(), dataset: "datacenter", datacenter_dataset: dataset },
      {
        onSuccess: (result) => {
          const message = result.created
            ? `已创建每日 18:30 数据中心同步任务 #${result.id}`
            : result.message ?? `已存在数据中心同步任务 #${result.id}`;
          setNotice(message);
          notify(message, "ok");
        },
        onError: (error) => {
          const message = error instanceof Error ? error.message : String(error);
          notify(message, "err");
        },
      },
    );
  };

  return (
    <Panel
      title="数据中心"
      hint={
        data
          ? `${data.label} · ${data.source === "cache" ? "本地缓存" : "巨潮上游"} · ${data.sync?.record_count ?? items.length} 条`
          : "公司概况、主要指标、股东、股本、分红等公开数据"
      }
      actions={
        <div className="flex flex-wrap items-center gap-1.5">
          <Button size="sm" variant="outline" disabled={!code || sync.isPending} onClick={handleRefresh}>
            {sync.isPending ? "刷新中…" : "刷新数据"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={!code || createTask.isPending}
            onClick={handleCreateTask}
          >
            {createTask.isPending ? "创建中…" : "创建每日任务"}
          </Button>
        </div>
      }
    >
      <div className="mb-3 flex flex-wrap items-end gap-2">
        <label className="text-[11.5px] text-muted">
          数据集
          <Select
            aria-label="巨潮数据中心数据集"
            className="mt-1 h-8 w-44"
            value={dataset}
            onChange={(event) => {
              setDataset(event.target.value);
              setNotice(null);
            }}
          >
            {CNINFO_DATACENTER_DATASETS.map((item) => (
              <option key={item.key} value={item.key}>
                {item.label}
              </option>
            ))}
          </Select>
        </label>
        {data?.sync?.fetched_at && (
          <Badge>最近抓取 {data.sync.fetched_at.replace("T", " ").slice(0, 19)}</Badge>
        )}
        <span className="pb-1.5 text-[11px] text-faint">
          首次查看会按需请求巨潮，之后优先读本地；刷新会经过共享限流。
        </span>
      </div>
      {notice && <p className="mb-2 text-[11.5px] text-muted">{notice}</p>}
      <ErrorLine error={query.isError ? query.error : null} />
      {!code ? (
        <EmptyState title="先输入股票代码" hint="例如 000001 或 平安银行。" />
      ) : query.isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-8 w-full" />
          <Skeleton className="h-8 w-full" />
          <Skeleton className="h-8 w-full" />
        </div>
      ) : items.length === 0 ? (
        <EmptyState
          title="暂无该数据集记录"
          hint="可以切换数据集或点「刷新数据」；部分公司可能没有对应披露。"
        />
      ) : (
        <div className="space-y-3">
          {dataset === "company_info" || dataset === "introduction" ? (
            <div className="space-y-3">
              {items.map((item) => (
                <section
                  key={item.record_key}
                  className="rounded-[4px] border border-line-soft bg-panel p-3"
                >
                  <dl className="grid grid-cols-1 gap-x-5 gap-y-2 md:grid-cols-2 xl:grid-cols-3">
                    {Object.entries(item.payload ?? {}).map(([key, value]) => (
                      <div key={key} className="min-w-0">
                        <dt className="text-[10.5px] text-faint">{fieldLabel(key)}</dt>
                        <dd className="mt-0.5 break-words whitespace-pre-wrap text-[12px] text-fg">
                          {renderValue(value)}
                        </dd>
                      </div>
                    ))}
                  </dl>
                </section>
              ))}
            </div>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[760px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                    <th className="py-1.5 pr-3 font-normal">日期</th>
                    {columns.map((key) => (
                      <th key={key} className="py-1.5 pr-3 font-normal">
                        {fieldLabel(key)}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {items.map((item) => (
                    <tr key={item.record_key} className="border-b border-line-soft/50 align-top last:border-0">
                      <td className="py-2 pr-3 font-mono whitespace-nowrap text-muted">
                        {item.period || "—"}
                      </td>
                      {columns.map((key) => (
                        <td key={key} className="max-w-[220px] py-2 pr-3 text-muted">
                          <span className="block truncate" title={renderValue(item.payload?.[key])}>
                            {renderValue(item.payload?.[key])}
                          </span>
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      )}
    </Panel>
  );
}
