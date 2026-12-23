import { useState } from "react";
import type { FormEvent } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useAskDecision } from "@/api/decision";
import type { DecisionAskIntent } from "@/api/decision";
import { AiProviderBar } from "@/components/decision/ai-provider-bar";
import { shortDigest } from "@/lib/decision";

const EXAMPLES = [
  "今天决策是什么？",
  "为什么被否决？",
  "有哪些证据缺口？",
  "硬门状态如何？",
  "R-M-04 是什么？",
] as const;

function intentLabel(intent: DecisionAskIntent): string {
  switch (intent) {
    case "decision":
      return "决策摘要";
    case "veto":
      return "方向 Veto";
    case "gaps":
      return "证据缺口";
    case "gates":
      return "硬门状态";
    case "rule":
      return "规则解释";
    case "unsupported":
      return "不在支持范围";
    case "llm":
      return "外部模型问答";
  }
}

function intentTone(intent: DecisionAskIntent): "default" | "ok" | "err" | "run" | "warn" {
  switch (intent) {
    case "unsupported":
      return "warn";
    case "rule":
    case "decision":
    case "llm":
      return "run";
    default:
      return "default";
  }
}

function citationLabel(raw: string): string {
  if (raw.startsWith("rule:")) return `规则 ${raw.slice(5)}`;
  if (raw.startsWith("field:")) return `字段 ${raw.slice(6)}`;
  if (raw.startsWith("gate:")) return `硬门 ${raw.slice(5)}`;
  if (raw.startsWith("hint:")) return `提示 ${raw.slice(5)}`;
  if (raw.startsWith("skipped:")) return `跳过 ${raw.slice(8)}`;
  if (raw.startsWith("news:")) return `新闻 #${raw.slice(5)}`;
  if (raw.startsWith("market:")) return `市场 ${raw.slice(7)}`;
  if (raw === "manual:red_lines") return "人工红线（未编码）";
  return raw;
}

export function AskPanel({ date }: { date: string }) {
  const ask = useAskDecision();
  const [question, setQuestion] = useState("");
  const [useExternalModel, setUseExternalModel] = useState(false);
  const [includeNews, setIncludeNews] = useState(false);
  const [includeMarket, setIncludeMarket] = useState(false);
  const trimmed = question.trim();
  const answer = ask.data;

  const submitQuestion = (text: string) => {
    const value = text.trim();
    if (!value) return;
    ask.mutate({
      question: value,
      ...(date ? { date } : {}),
      ...(useExternalModel
        ? {
            provider: "openai_compatible",
            ...(includeNews ? { include_news: true } : {}),
            ...(includeMarket ? { include_market: true } : {}),
          }
        : {}),
    });
  };

  const onSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    submitQuestion(question);
  };

  return (
    <Panel
      title={useExternalModel ? "外部模型只读问答" : "本地受限只读问答"}
      hint={useExternalModel ? "可选 · OpenAI 兼容 · 引用/政策校验" : "P3 · 固定意图 · 不调用外部模型"}
    >
      <div className="mb-3 rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
        {useExternalModel
          ? "外部模型只读问答：仅在「设置 → LLM 增强」启用并配置完成后调用；只提供本地规则上下文，输出必须通过引用与政策校验，不改事实/规则/门控，不构成投资建议，不下单。"
          : "只解析固定意图并引用规则目录/已落库决策；不调用外部模型，不改事实、规则、参数或门控，不构成投资建议，不下单。未识别的问题会明确返回“不在支持范围”，不会猜测。"}
      </div>

      <form onSubmit={onSubmit} className="space-y-1.5">
        <label htmlFor="decision-ask" className="block text-[11px] text-faint">
          问题（支持日期、规则编号、决策/Veto/缺口/硬门）
        </label>
        <div className="flex flex-wrap items-center gap-2">
          <Input
            id="decision-ask"
            value={question}
            onChange={(event) => setQuestion(event.target.value)}
            maxLength={500}
            placeholder="例如：2026-04-02 为什么被否决？"
            aria-describedby="decision-ask-hint"
            className="min-w-0 flex-1"
          />
          <Button type="submit" size="sm" disabled={ask.isPending || !trimmed}>
            {ask.isPending ? "回答中…" : "提问"}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => {
              setQuestion("");
              ask.reset();
            }}
            disabled={ask.isPending || (!question && !answer)}
          >
            清空
          </Button>
          <label className="flex items-center gap-1.5 text-[11px] text-muted">
            <input
              type="checkbox"
              checked={useExternalModel}
              onChange={(event) => setUseExternalModel(event.target.checked)}
              disabled={ask.isPending}
            />
            使用外部模型
          </label>
          <label className="flex items-center gap-1.5 text-[11px] text-muted">
            <input
              type="checkbox"
              checked={includeNews}
              onChange={(event) => setIncludeNews(event.target.checked)}
              disabled={ask.isPending || !useExternalModel}
            />
            附本地新闻
          </label>
          <label className="flex items-center gap-1.5 text-[11px] text-muted">
            <input
              type="checkbox"
              checked={includeMarket}
              onChange={(event) => setIncludeMarket(event.target.checked)}
              disabled={ask.isPending || !useExternalModel}
            />
            附市场缓存
          </label>
        </div>
        <AiProviderBar />
        <p id="decision-ask-hint" className="text-[10.5px] text-faint">
          问题中的日期优先；未写日期时{date ? `使用当前选择日 ${date}` : "取最新交易日"}。新闻/市场缓存只读本地已有数据，不触发新的上游请求。
        </p>
      </form>

      <div className="mt-2 flex flex-wrap items-center gap-1.5">
        <span className="text-[10.5px] text-faint">示例：</span>
        {EXAMPLES.map((example) => (
          <button
            key={example}
            type="button"
            disabled={ask.isPending}
            onClick={() => {
              setQuestion(example);
              submitQuestion(example);
            }}
            className="rounded-[2px] border border-line-soft px-1.5 py-0.5 text-[11px] text-muted transition-colors hover:border-line hover:text-fg disabled:opacity-50"
          >
            {example}
          </button>
        ))}
      </div>

      {ask.isError && (
        <div className="mt-3">
          <ErrorLine error={ask.error} />
        </div>
      )}

      {answer && (
        <div className="mt-3 rounded-[3px] border border-line-soft bg-raised/25 px-3 py-2.5">
          <div className="flex flex-wrap items-center gap-2">
            <Badge tone={intentTone(answer.intent)}>{intentLabel(answer.intent)}</Badge>
            {answer.trade_date && (
              <span className="font-mono text-[11px] text-muted">{answer.trade_date}</span>
            )}
            <span className="ml-auto font-mono text-[10.5px] text-faint">
              read_only=true · external_model={String(answer.policy.external_model)} · orders=false
            </span>
          </div>
          <pre className="mt-2 font-sans text-[12px] leading-relaxed whitespace-pre-wrap text-fg">
            {answer.answer}
          </pre>
          {answer.citations.length > 0 && (
            <div className="mt-2 flex flex-wrap gap-1">
              {answer.citations.map((citation) => (
                <span
                  key={citation}
                  title={citation}
                  className="inline-flex rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-muted"
                >
                  {citationLabel(citation)}
                </span>
              ))}
            </div>
          )}
          <p className="mt-2 text-[10.5px] leading-relaxed text-faint">{answer.disclaimer}</p>
          {answer.decision_digest && (
            <p className="mt-1 font-mono text-[10px] text-faint">
              决策摘要{" "}
              <span title={answer.decision_digest}>{shortDigest(answer.decision_digest)}</span> ·{" "}
              {answer.rule_version} / {answer.param_version}
            </p>
          )}
        </div>
      )}
    </Panel>
  );
}
