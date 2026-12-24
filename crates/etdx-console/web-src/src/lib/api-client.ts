// fetch 封装：错误归一化。控制台无登录体系（只监听本机回环），401 不再特殊处理。
// 所有端点都走这里，保证行为一致。

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
    readonly hint?: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

export class OfflineError extends Error {
  constructor() {
    super("控制台服务没有响应");
    this.name = "OfflineError";
  }
}

async function request<T>(path: string, options: RequestInit = {}): Promise<T> {
  let response: Response;
  try {
    response = await fetch(path, { credentials: "same-origin", ...options });
  } catch {
    throw new OfflineError();
  }
  const text = await response.text();
  const body: unknown = text ? JSON.parse(text) : null;
  if (!response.ok) {
    throw new ApiError(
      extractErrorMessage(body) || response.statusText,
      response.status,
      extractHint(body),
    );
  }
  return body as T;
}

function errorField(body: unknown, field: string): string {
  if (body === null || typeof body !== "object" || !("error" in body)) return "";
  const error = (body as { error: unknown }).error;
  if (typeof error === "string") return field === "message" ? error : "";
  if (error && typeof error === "object" && field in error) {
    return String((error as Record<string, unknown>)[field] ?? "");
  }
  return "";
}

function extractErrorMessage(body: unknown): string {
  return errorField(body, "message");
}

/** 后端给的下一步建议；没有就算了，前端不猜。 */
function extractHint(body: unknown): string | undefined {
  const hint = errorField(body, "hint");
  return hint || undefined;
}

export function get<T>(path: string): Promise<T> {
  return request<T>(path);
}

export function post<T>(path: string, body?: unknown): Promise<T> {
  return request<T>(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
}

export function put<T>(path: string, body: unknown): Promise<T> {
  return request<T>(path, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

export function del<T>(path: string): Promise<T> {
  return request<T>(path, { method: "DELETE" });
}

/** DELETE with a JSON body (e.g. sector alias removal; never put aliases in the path). */
export function delWithBody<T>(path: string, body: unknown): Promise<T> {
  return request<T>(path, {
    method: "DELETE",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

export interface SseHandlers {
  onEvent: (event: string, data: unknown) => void;
}

/** POST an SSE response and dispatch each complete event as it arrives. */
export async function postSse(
  path: string,
  body: unknown,
  handlers: SseHandlers,
): Promise<void> {
  let response: Response;
  try {
    response = await fetch(path, {
      method: "POST",
      credentials: "same-origin",
      headers: {
        "Content-Type": "application/json",
        Accept: "text/event-stream",
      },
      body: JSON.stringify(body),
    });
  } catch {
    throw new OfflineError();
  }
  if (!response.ok) {
    const text = await response.text();
    let parsed: unknown = null;
    try {
      parsed = text ? JSON.parse(text) : null;
    } catch {
      parsed = null;
    }
    throw new ApiError(
      extractErrorMessage(parsed) || response.statusText,
      response.status,
      extractHint(parsed),
    );
  }
  if (!response.body) {
    throw new ApiError("响应不支持流式读取", 500);
  }
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let eventName = "message";
  let dataLines: string[] = [];
  const dispatch = () => {
    if (dataLines.length === 0) {
      eventName = "message";
      return;
    }
    const raw = dataLines.join("\n");
    let data: unknown = raw;
    try {
      data = JSON.parse(raw);
    } catch {
      data = raw;
    }
    eventName = eventName || "message";
    handlers.onEvent(eventName, data);
    eventName = "message";
    dataLines = [];
  };
  const feedLine = (rawLine: string) => {
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    if (line === "") {
      dispatch();
      return;
    }
    if (line.startsWith(":")) return;
    const separator = line.indexOf(":");
    const field = separator < 0 ? line : line.slice(0, separator);
    let value = separator < 0 ? "" : line.slice(separator + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    if (field === "event") eventName = value;
    else if (field === "data") dataLines.push(value);
  };
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      let newline = buffer.indexOf("\n");
      while (newline >= 0) {
        feedLine(buffer.slice(0, newline));
        buffer = buffer.slice(newline + 1);
        newline = buffer.indexOf("\n");
      }
    }
    buffer += decoder.decode();
    if (buffer.length > 0) feedLine(buffer);
    dispatch();
  } catch (error) {
    if (error instanceof ApiError) throw error;
    throw new ApiError("流式连接中断", 500);
  }
}
