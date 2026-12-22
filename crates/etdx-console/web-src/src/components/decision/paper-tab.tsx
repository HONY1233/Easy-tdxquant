import { useEffect, useState } from "react";
import type { FormEvent } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { notify } from "@/components/toast";
import {
  useCreatePaperPosition,
  useDecisionPaper,
  useDeletePaperPosition,
  useUpdatePaperPosition,
} from "@/api/decision";
import type { PaperPosition, PaperSummary } from "@/api/decision";
import { dataStatusLabel, formatCap, shortDigest } from "@/lib/decision";

function summaryStatusLabel(status: PaperSummary["status"]): string {
  switch (status) {
    case "empty":
      return "空组合";
    case "within_cap":
      return "未超规则 cap";
    case "over_cap":
      return "超过规则 cap";
    case "cap_unknown":
      return "cap UNKNOWN";
  }
}

function summaryStatusTone(status: PaperSummary["status"]): "default" | "ok" | "err" | "warn" {
  if (status === "within_cap") return "ok";
  if (status === "over_cap") return "err";
  if (status === "cap_unknown") return "warn";
  return "default";
}

function formatWeight(value: number): string {
  return Number.isInteger(value) ? `${value}` : value.toFixed(2);
}

function positionTitle(position: PaperPosition): string {
  return position.name.trim() || position.code;
}

export function PaperTab({
  date,
  onDateChange,
}: {
  date: string;
  onDateChange: (next: string) => void;
}) {
  const paper = useDecisionPaper(date || undefined);
  const create = useCreatePaperPosition();
  const update = useUpdatePaperPosition();
  const remove = useDeletePaperPosition();

  const [editingId, setEditingId] = useState<number | null>(null);
  const [pendingDeleteId, setPendingDeleteId] = useState<number | null>(null);
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [theme, setTheme] = useState("");
  const [weight, setWeight] = useState("");
  const [note, setNote] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);

  const resetForm = () => {
    setEditingId(null);
    setCode("");
    setName("");
    setTheme("");
    setWeight("");
    setNote("");
    setLocalError(null);
  };

  useEffect(() => {
    resetForm();
    setPendingDeleteId(null);
  }, [date]);

  const startEdit = (position: PaperPosition) => {
    setEditingId(position.id);
    setCode(position.code);
    setName(position.name);
    setTheme(position.theme);
    setWeight(String(position.weight_pct));
    setNote(position.note);
    setLocalError(null);
    setPendingDeleteId(null);
  };

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmedCode = code.trim();
    if (!trimmedCode) {
      setLocalError("证券代码不能为空");
      return;
    }
    const weightValue = Number(weight);
    if (!Number.isFinite(weightValue) || weightValue <= 0 || weightValue > 100) {
      setLocalError("权重必须为 0–100 之间的正数");
      return;
    }
    if (!paper.data) {
      setLocalError("尚未加载到有效交易日，无法保存纸面仓位");
      return;
    }
    setLocalError(null);
    const fields = {
      code: trimmedCode,
      name: name.trim(),
      theme: theme.trim(),
      weight_pct: weightValue,
      note: note.trim(),
    };
    if (editingId === null) {
      create.mutate(
        { trade_date: paper.data.trade_date, ...fields },
        {
          onSuccess: () => {
            resetForm();
            notify("纸面仓位已添加", "ok");
          },
        },
      );
    } else {
      update.mutate(
        { id: editingId, ...fields },
        {
          onSuccess: () => {
            resetForm();
            notify("纸面仓位已保存", "ok");
          },
        },
      );
    }
  };

  const confirmDelete = (id: number) => {
    remove.mutate(id, {
      onSuccess: () => {
        setPendingDeleteId(null);
        if (editingId === id) resetForm();
        notify("纸面仓位已删除", "ok");
      },
    });
  };

  const data = paper.data;
  const busy = create.isPending || update.isPending || remove.isPending;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end gap-2 rounded-[4px] border border-line-soft bg-panel px-3.5 py-2.5">
        <div>
          <label htmlFor="decision-paper-date" className="mb-1 block text-[11px] text-faint">
            交易日
          </label>
          <Input
            id="decision-paper-date"
            type="date"
            value={date}
            onChange={(event) => onDateChange(event.target.value)}
            className="w-[150px] font-mono"
          />
        </div>
        <Button variant="ghost" size="sm" onClick={() => onDateChange("")} disabled={!date}>
          最新
        </Button>
        <Button variant="ghost" size="sm" onClick={() => void paper.refetch()} disabled={paper.isFetching}>
          {paper.isFetching ? "刷新中…" : "刷新"}
        </Button>
        <p className="ml-auto text-[11px] text-faint">
          纸面仓位按交易日独立保存；只对照当日确定性规则动作 cap，不影响决策输出。
        </p>
      </div>

      {paper.isLoading && (
        <div className="grid gap-4 lg:grid-cols-2">
          <Panel title="纸面组合检查">
            <Skeleton className="h-24 w-full" />
          </Panel>
          <Panel title="纸面仓位">
            <Skeleton className="h-24 w-full" />
          </Panel>
        </div>
      )}

      {paper.isError && (
        <Panel title="无法读取纸面组合">
          <ErrorLine error={paper.error} />
          <div className="mt-2">
            <Button size="sm" variant="ghost" onClick={() => void paper.refetch()}>
              重试
            </Button>
          </div>
          <p className="mt-2 text-[11.5px] leading-relaxed text-faint">
            纸面组合依赖当日市场日事实与可用性校验；无数据时不会显示模拟决策。
          </p>
        </Panel>
      )}

      {data && (
        <>
          <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
            {data.policy.boundary}
          </div>

          <div className="grid gap-4 xl:grid-cols-[minmax(0,0.9fr)_minmax(0,1.1fr)]">
            <div className="space-y-4">
              <Panel
                title="当日规则上下文"
                hint={`${data.decision_context.trade_date} · ${data.decision_context.rule_version}`}
                actions={
                  <Badge tone={data.decision_context.phase.status === "unknown" ? "warn" : "run"}>
                    {data.decision_context.phase.label}
                    {data.decision_context.phase.band ? ` · ${data.decision_context.phase.band}` : ""}
                  </Badge>
                }
              >
                <p className="text-[11.5px] text-muted">
                  数据状态：
                  <span className="text-fg">{dataStatusLabel(data.decision_context.data_status)}</span>
                  {" · "}方向 <span className="text-fg">{data.decision_context.direction.label}</span>
                  {" · "}位置 <span className="text-fg">{data.decision_context.position.label}</span>
                  {" · "}象限 <span className="text-fg">{data.decision_context.quadrant.label}</span>
                </p>
                <p className="mt-1 text-[11.5px] text-muted">
                  方向 Veto：
                  <span className="text-fg">{data.decision_context.veto.label}</span>
                  {" · "}动作流 <span className="text-fg">{data.decision_context.action.flow_label}</span>
                  {" · "}规则总仓上限{" "}
                  <span className="font-mono text-fg">
                    {formatCap(data.decision_context.action.cap_pct)}
                  </span>
                </p>
                <p className="mt-2 text-[11.5px] text-muted">
                  允许动作：
                  <span className="text-fg">
                    {data.decision_context.action.allowed.join("、") || "无"}
                  </span>
                  {" · "}禁止动作：
                  <span className="text-fg">
                    {data.decision_context.action.forbidden.join("、") || "无"}
                  </span>
                </p>
                <p className="mt-2 font-mono text-[10.5px] text-faint">
                  决策摘要{" "}
                  <span title={data.decision_context.decision_digest}>
                    {shortDigest(data.decision_context.decision_digest)}
                  </span>{" "}
                  · {data.decision_context.param_version}
                </p>
              </Panel>

              <Panel
                title="纸面组合检查"
                hint={`${data.summary.position_count} 个仓位 · 合计 ${formatWeight(data.summary.total_weight_pct)}%`}
                actions={
                  <Badge tone={summaryStatusTone(data.summary.status)}>
                    {summaryStatusLabel(data.summary.status)}
                  </Badge>
                }
              >
                <dl className="grid gap-x-6 gap-y-1 text-[11.5px] sm:grid-cols-2">
                  <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
                    <dt className="text-faint">纸面总权重</dt>
                    <dd className="font-mono text-fg">{formatWeight(data.summary.total_weight_pct)}%</dd>
                  </div>
                  <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
                    <dt className="text-faint">规则总仓上限</dt>
                    <dd className="font-mono text-fg">
                      {formatCap(data.summary.rule_cap_tenth)}
                      {data.summary.rule_cap_pct !== null
                        ? ` · ${formatWeight(data.summary.rule_cap_pct)}%`
                        : ""}
                    </dd>
                  </div>
                  {data.summary.status === "over_cap" && (
                    <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
                      <dt className="text-faint">超出 cap</dt>
                      <dd className="font-mono text-up">{formatWeight(data.summary.over_by_pct)}%</dd>
                    </div>
                  )}
                </dl>

                {data.summary.checks.length > 0 ? (
                  <ul className="mt-2 space-y-1.5">
                    {data.summary.checks.map((check, index) => (
                      <li
                        key={`${check.code}-${index}`}
                        className={`rounded-[3px] border px-2.5 py-1.5 text-[11.5px] leading-relaxed ${
                          check.severity === "critical"
                            ? "border-up/40 bg-up/5 text-up"
                            : "border-primary-dim bg-primary/5 text-primary"
                        }`}
                      >
                        <span className="font-mono text-[10.5px]">{check.code}</span>{" "}
                        {check.message}
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="mt-2 text-[11.5px] text-muted">
                    {data.summary.status === "empty"
                      ? "尚未添加纸面仓位。"
                      : "未发现总权重超 cap 或单票展示上限提醒。"}
                  </p>
                )}
                <p className="mt-2 text-[10.5px] leading-relaxed text-faint">{data.disclaimer}</p>
              </Panel>
            </div>

            <div className="space-y-4">
              <Panel
                title={editingId === null ? "添加纸面仓位" : `编辑纸面仓位 #${editingId}`}
                hint="权重单位：占总资金百分比（0–100）"
              >
                <form onSubmit={submit} className="space-y-2">
                  <div className="grid gap-2 sm:grid-cols-2">
                    <div>
                      <label htmlFor="paper-code" className="mb-1 block text-[11px] text-faint">
                        证券代码
                      </label>
                      <Input
                        id="paper-code"
                        value={code}
                        onChange={(event) => setCode(event.target.value)}
                        placeholder="600519 或 sh600519"
                        maxLength={16}
                        className="w-full font-mono"
                      />
                    </div>
                    <div>
                      <label htmlFor="paper-weight" className="mb-1 block text-[11px] text-faint">
                        权重（%）
                      </label>
                      <Input
                        id="paper-weight"
                        type="number"
                        min="0.01"
                        max="100"
                        step="0.01"
                        value={weight}
                        onChange={(event) => setWeight(event.target.value)}
                        placeholder="例如 20"
                        className="w-full font-mono"
                      />
                    </div>
                    <div>
                      <label htmlFor="paper-name" className="mb-1 block text-[11px] text-faint">
                        名称（可选）
                      </label>
                      <Input
                        id="paper-name"
                        value={name}
                        onChange={(event) => setName(event.target.value)}
                        maxLength={64}
                        placeholder="贵州茅台"
                        className="w-full"
                      />
                    </div>
                    <div>
                      <label htmlFor="paper-theme" className="mb-1 block text-[11px] text-faint">
                        题材（可选）
                      </label>
                      <Input
                        id="paper-theme"
                        value={theme}
                        onChange={(event) => setTheme(event.target.value)}
                        maxLength={64}
                        placeholder="白酒"
                        className="w-full"
                      />
                    </div>
                  </div>
                  <div>
                    <label htmlFor="paper-note" className="mb-1 block text-[11px] text-faint">
                      备注（可选，≤500 字）
                    </label>
                    <Input
                      id="paper-note"
                      value={note}
                      onChange={(event) => setNote(event.target.value)}
                      maxLength={500}
                      placeholder="纸面观察或人工记录"
                      className="w-full"
                    />
                  </div>
                  {localError && <p className="text-[11.5px] text-up">{localError}</p>}
                  <ErrorLine error={create.error ?? update.error ?? remove.error} />
                  <div className="flex flex-wrap gap-2">
                    <Button type="submit" size="sm" disabled={busy}>
                      {busy ? "保存中…" : editingId === null ? "添加纸面仓位" : "保存修改"}
                    </Button>
                    {editingId !== null && (
                      <Button type="button" size="sm" variant="ghost" onClick={resetForm} disabled={busy}>
                        取消编辑
                      </Button>
                    )}
                  </div>
                </form>
              </Panel>

              <Panel
                title="纸面仓位"
                hint={`${data.positions.length} 条 · 仅本地草稿记录`}
                className="overflow-hidden"
                bodyClassName="p-0"
              >
                {data.positions.length === 0 ? (
                  <EmptyState
                    title="该交易日还没有纸面仓位"
                    hint="使用左侧表单添加代码与权重；纸面记录不会影响规则、门控或采集任务。"
                  />
                ) : (
                  <div className="overflow-x-auto">
                    <table className="w-full border-collapse text-[12px]">
                      <thead>
                        <tr className="border-b border-line">
                          <th className="px-3 py-2 text-left text-[11px] font-medium text-faint">代码 / 名称</th>
                          <th className="px-2 py-2 text-left text-[11px] font-medium text-faint">题材</th>
                          <th className="px-2 py-2 text-right text-[11px] font-medium text-faint">权重</th>
                          <th className="px-2 py-2 text-left text-[11px] font-medium text-faint">备注</th>
                          <th className="px-3 py-2 text-right text-[11px] font-medium text-faint">操作</th>
                        </tr>
                      </thead>
                      <tbody>
                        {data.positions.map((position) => (
                          <tr key={position.id} className="border-b border-line-soft/60 align-top last:border-b-0">
                            <td className="px-3 py-2">
                              <p className="text-[12px] text-fg">{positionTitle(position)}</p>
                              <p className="font-mono text-[10.5px] text-faint">{position.code}</p>
                            </td>
                            <td className="px-2 py-2 text-[11.5px] text-muted">{position.theme || "—"}</td>
                            <td className="px-2 py-2 text-right font-mono text-[12px] text-fg">
                              {formatWeight(position.weight_pct)}%
                            </td>
                            <td className="max-w-[180px] px-2 py-2 text-[11px] text-muted">
                              {position.note || "—"}
                            </td>
                            <td className="px-3 py-2 text-right">
                              {pendingDeleteId === position.id ? (
                                <span className="inline-flex flex-wrap justify-end gap-1.5">
                                  <Button
                                    size="sm"
                                    variant="danger"
                                    onClick={() => confirmDelete(position.id)}
                                    disabled={busy}
                                  >
                                    确认删除
                                  </Button>
                                  <Button
                                    size="sm"
                                    variant="ghost"
                                    onClick={() => setPendingDeleteId(null)}
                                    disabled={busy}
                                  >
                                    取消
                                  </Button>
                                </span>
                              ) : (
                                <span className="inline-flex flex-wrap justify-end gap-1.5">
                                  <Button
                                    size="sm"
                                    variant="ghost"
                                    onClick={() => startEdit(position)}
                                    disabled={busy}
                                  >
                                    编辑
                                  </Button>
                                  <Button
                                    size="sm"
                                    variant="ghost"
                                    onClick={() => setPendingDeleteId(position.id)}
                                    disabled={busy}
                                  >
                                    删除
                                  </Button>
                                </span>
                              )}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )}
              </Panel>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
