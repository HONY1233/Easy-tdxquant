import { useState } from "react";
import { Panel, EmptyState, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { notify } from "@/components/toast";
import { useCninfoProfile, useCreateCninfoTask, useRefreshCninfoProfile } from "@/api/cninfo";

function Field({ label, value }: { label: string; value?: string | null }) {
  return (
    <div className="min-w-0">
      <dt className="text-[10.5px] text-faint">{label}</dt>
      <dd className="mt-0.5 break-words text-[12px] text-fg">{value?.trim() ? value : "—"}</dd>
    </div>
  );
}

export function CninfoProfilePanel({ code }: { code: string }) {
  const [notice, setNotice] = useState<string | null>(null);
  const createTask = useCreateCninfoTask();
  const refreshProfile = useRefreshCninfoProfile();
  const query = useCninfoProfile(code, false, code.trim().length > 0);
  const profile = query.data?.profile;

  const handleRefresh = () => {
    if (!code.trim()) {
      notify("请先输入股票代码", "err");
      return;
    }
    refreshProfile.mutate(code.trim(), {
      onSuccess: (result) => {
        const message = `已刷新公司资料：${result.profile.full_name || result.profile.name}`;
        setNotice(message);
        notify(message, "ok");
      },
      onError: (error) => {
        const message = error instanceof Error ? error.message : String(error);
        notify(message, "err");
      },
    });
  };

  const handleCreateTask = () => {
    if (!code.trim()) {
      notify("请先输入股票代码", "err");
      return;
    }
    createTask.mutate(
      { code: code.trim(), dataset: "profile" },
      {
        onSuccess: (result) => {
          const message = result.created
            ? `已创建每日 18:30 公司资料同步任务 #${result.id}`
            : result.message ?? `已存在公司资料同步任务 #${result.id}`;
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
      title="公司资料"
      hint={
        query.data
          ? `${query.data.company?.name ?? profile?.name ?? code} · ${query.data.source === "cache" ? "本地缓存" : "巨潮上游"}`
          : "公司概况、主营业务与联系方式"
      }
      actions={
        <div className="flex flex-wrap items-center gap-1.5">
          <Button size="sm" variant="outline" disabled={!code || refreshProfile.isPending} onClick={handleRefresh}>
            {refreshProfile.isPending ? "刷新中…" : "刷新资料"}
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
      ) : !profile ? (
        <EmptyState title="暂无公司资料" hint="点「刷新资料」从巨潮上游获取并写回本地。" />
      ) : (
        <div className="space-y-4">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="text-[15px] font-medium text-fg">{profile.full_name || profile.name}</h3>
            <Badge>{profile.code}</Badge>
            {profile.stock_type && <Badge>{profile.stock_type}</Badge>}
            {profile.market && <Badge>{profile.market}</Badge>}
            {profile.industry && <Badge>{profile.industry}</Badge>}
          </div>
          <dl className="grid grid-cols-2 gap-x-5 gap-y-3 md:grid-cols-3 xl:grid-cols-4">
            <Field label="证券简称" value={profile.short_name || profile.name} />
            <Field label="注册地址" value={profile.address} />
            <Field label="办公地址" value={profile.office_address} />
            <Field label="联系电话" value={profile.phone} />
            <Field label="电子邮箱" value={profile.email} />
            <Field label="公司网址" value={profile.website} />
            <Field label="注册资本" value={profile.registered_capital} />
            <Field label="成立日期" value={profile.founded_at} />
            <Field label="上市日期" value={profile.listed_at} />
            <Field label="法定代表人" value={profile.legal_representative} />
            <Field label="董事长" value={profile.chairman} />
            <Field label="实际控制人" value={profile.controller} />
            <Field label="所属概念" value={profile.concepts} />
          </dl>
          <div className="grid gap-3 md:grid-cols-2">
            <section className="rounded-[4px] border border-line-soft bg-panel p-3">
              <h4 className="text-[11.5px] font-medium text-fg">主营业务</h4>
              <p className="mt-1 whitespace-pre-wrap text-[12px] leading-relaxed text-muted">
                {profile.main_business || "—"}
              </p>
            </section>
            <section className="rounded-[4px] border border-line-soft bg-panel p-3">
              <h4 className="text-[11.5px] font-medium text-fg">经营范围</h4>
              <p className="mt-1 max-h-48 overflow-y-auto whitespace-pre-wrap text-[12px] leading-relaxed text-muted">
                {profile.business_scope || "—"}
              </p>
            </section>
          </div>
          <section className="rounded-[4px] border border-line-soft bg-panel p-3">
            <h4 className="text-[11.5px] font-medium text-fg">公司简介</h4>
            <p className="mt-1 max-h-80 overflow-y-auto whitespace-pre-wrap text-[12px] leading-relaxed text-muted">
              {profile.company_intro || "—"}
            </p>
          </section>
        </div>
      )}
    </Panel>
  );
}
