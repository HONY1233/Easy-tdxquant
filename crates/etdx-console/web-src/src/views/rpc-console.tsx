import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { ErrorLine, PageHeader, Panel } from "@/components/panel";
import { Button } from "@/components/ui/button";
import { Input, Label, Textarea } from "@/components/ui/input";
import { rpcCall } from "@/api/platform";
import { notify } from "@/components/toast";

// RPC 探索台：直接调数据面的行情方法，不落库。
// 用途是核对"库里这一行是不是它当时抓到的样子"，所以只给方法与参数，不做业务封装。

const PRESETS: { method: string; params: string }[] = [
  { method: "quotes.get_snapshots", params: '{\n  "codes": ["sz000001", "sh600000"]\n}' },
  { method: "bars.get", params: '{\n  "code": "sz000001",\n  "period": "day",\n  "count": 10\n}' },
  { method: "minutes.today", params: '{\n  "code": "sz000001"\n}' },
  { method: "trades.today", params: '{\n  "code": "sz000001"\n}' },
  { method: "codes.a_shares", params: "{}" },
  { method: "corporate.capital_changes", params: '{\n  "code": "sz000001"\n}' },
];

export function RpcConsole() {
  const [method, setMethod] = useState(PRESETS[0].method);
  const [params, setParams] = useState(PRESETS[0].params);
  const [raw, setRaw] = useState("");

  const mutation = useMutation({
    mutationFn: ({ method, params }: { method: string; params: Record<string, unknown> }) =>
      rpcCall(method, params),
    onSuccess: (result) => {
      setRaw(JSON.stringify(result, null, 2));
      notify("调用成功", "ok");
    },
    onError: (error) => {
      setRaw("");
      notify(String(error), "err");
    },
  });

  const send = () => {
    let parsed: unknown;
    try {
      parsed = params.trim() ? JSON.parse(params) : {};
    } catch {
      notify("params 不是合法 JSON", "err");
      return;
    }
    if (!method.trim()) {
      notify("需要填写方法名", "err");
      return;
    }
    mutation.mutate({ method: method.trim(), params: (parsed ?? {}) as Record<string, unknown> });
  };

  return (
    <div className="space-y-4">
      <PageHeader eyebrow="14 / RPC 控制台" title="RPC 探索台" note="直接调用数据面方法，不落库；用于核对原始返回，不做业务封装。" />
      <div className="grid grid-cols-2 gap-3 max-xl:grid-cols-1">
      <Panel bodyClassName="p-3">
        <div className="space-y-2.5">
          <div>
            <Label>方法</Label>
            <Input value={method} onChange={(event) => setMethod(event.target.value)} placeholder="quotes.get_snapshots" />
          </div>
          <div>
            <Label>参数（JSON）</Label>
            <Textarea
              rows={8}
              value={params}
              spellCheck={false}
              onChange={(event) => setParams(event.target.value)}
              className="w-full"
            />
          </div>
          <div className="flex items-center gap-2">
            <Button size="sm" onClick={send} disabled={mutation.isPending}>
              {mutation.isPending ? "调用中…" : "发送"}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                setParams("{}");
              }}
            >
              清空参数
            </Button>
            <span className="ml-auto text-[11px] text-faint">
              {mutation.isPending ? "调用中" : mutation.isSuccess ? "已返回" : "不落库"}
            </span>
          </div>
          <div>
            <ErrorLine error={mutation.isError ? mutation.error : null} />
          </div>
          <div>
            <p className="mb-1 text-[11px] text-faint">常用方法</p>
            <div className="flex flex-wrap gap-1.5">
              {PRESETS.map((preset) => (
                <button
                  key={preset.method}
                  onClick={() => {
                    setMethod(preset.method);
                    setParams(preset.params);
                  }}
                  className="rounded-[3px] border border-line-soft px-2 py-0.5 font-mono text-[11px] text-muted hover:border-line hover:text-fg"
                >
                  {preset.method}
                </button>
              ))}
            </div>
          </div>
        </div>
      </Panel>

      <Panel
        title="响应"
        hint={mutation.isSuccess ? "原始 JSON" : undefined}
        actions={
          raw ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                void navigator.clipboard.writeText(raw);
                notify("已复制响应", "ok");
              }}
            >
              复制
            </Button>
          ) : undefined
        }
        bodyClassName="p-0"
      >
        <pre className="max-h-[560px] min-h-40 overflow-auto p-3 font-mono text-[11.5px] leading-relaxed break-all whitespace-pre-wrap text-fg">
          {mutation.isPending ? "等待响应…" : raw || "还没有调用。左侧选一个方法，点「发送」。"}
        </pre>
      </Panel>
    </div>
    </div>
  );
}
