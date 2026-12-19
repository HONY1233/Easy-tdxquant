// jsdom 里跑真实 WebSocket 的兼容层。
//
// 为什么必须换实现，而不是包一层：jsdom 会用自己的 `Event` 覆盖全局 `Event`，
// 而 Node 内置（undici）的 WebSocket 内部 `new Event(...)` 拿到的是 jsdom 的
// `Event`，它自己的 `dispatchEvent` 却来自 Node 的 EventTarget，于是**它拒绝自己
// 刚刚造出来的对象**：
//
//   TypeError: The "event" argument must be an instance of Event.
//   Received an instance of Event
//
// 这个冲突发生在 undici 内部，外部包一层回调也拦不住。
//
// 因此这里改用 `ws` 包：它的 API 是纯回调（`on("open")` 之类），完全不经过
// EventTarget / Event 体系，天然没有这个问题。useQuoteStream 只用到
// onopen / onmessage / onclose / onerror 四个属性和 send / close，映射很直接。
//
// 这是**测试支撑代码**。生产代码里的 WebSocket 行为没有被替换，被替换的只是
// jsdom 环境里那个跑不通的实现。
import WS from "ws";

export class LiveWebSocket {
  static instances: LiveWebSocket[] = [];

  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: ((event: { code?: number }) => void) | null = null;
  onerror: (() => void) | null = null;

  readonly url: string;
  readonly sent: string[] = [];
  /** 服务端给出的关闭码，用于断言关闭是干净的（1006 = 没有 Close 帧）。 */
  closeCode: number | undefined;

  #socket: WS;

  constructor(url: string) {
    this.url = url;
    this.#socket = new WS(url);
    LiveWebSocket.instances.push(this);

    this.#socket.on("open", () => this.onopen?.());
    this.#socket.on("message", (data: WS.RawData) => {
      // 只传 data：hook 只读这一个字段，别把事件对象漏进 jsdom 的领域。
      this.onmessage?.({ data: data.toString() });
    });
    this.#socket.on("close", (code: number) => {
      this.closeCode = code;
      this.onclose?.({ code });
    });
    this.#socket.on("error", () => this.onerror?.());
  }

  send(data: string) {
    this.sent.push(data);
    this.#socket.send(data);
  }

  close() {
    this.#socket.close();
  }

  static reset() {
    LiveWebSocket.instances = [];
  }
}
