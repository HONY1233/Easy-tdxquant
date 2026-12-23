import { useEffect, useState } from "react";
import { cn } from "@/components/ui/utils";

// 极简回执条：动作与回执同名（「立即运行」→「已触发运行」）。
// 不引入 toast 依赖——单文件交付，少一个库就少一份体积。

type Tone = "ok" | "err" | "info";

interface Notice {
  id: number;
  text: string;
  tone: Tone;
}

let nextId = 1;
const listeners = new Set<(notice: Notice) => void>();

export function notify(text: string, tone: Tone = "info") {
  const notice = { id: nextId++, text, tone };
  for (const listener of listeners) listener(notice);
}

function useNotice(): Notice | null {
  const [notice, setNotice] = useState<Notice | null>(null);
  useEffect(() => {
    let timer: number | null = null;
    const listener = (incoming: Notice) => {
      setNotice(incoming);
      if (timer !== null) window.clearTimeout(timer);
      timer = window.setTimeout(() => setNotice(null), 4000);
    };
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
      if (timer !== null) window.clearTimeout(timer);
    };
  }, []);
  return notice;
}

const TONES: Record<Tone, string> = {
  ok: "border-down/50 bg-raised text-down",
  err: "border-up/50 bg-raised text-up",
  info: "border-line text-fg",
};

export function NoticeBar() {
  const notice = useNotice();
  if (!notice) return null;
  return (
    <div
      className={cn(
        "fixed right-5 bottom-5 z-50 max-w-md rounded-[4px] border bg-raised px-3 py-2 text-[12.5px] shadow-lg",
        TONES[notice.tone],
      )}
      role="status"
    >
      {notice.text}
    </div>
  );
}
