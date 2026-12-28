import { Channel, invoke } from "@tauri-apps/api/core";
import type { Engine } from "../engine";
import type { Entry, SpanExplanation } from "../types";

type StreamEvent = { type: "delta"; text: string };

let counter = 0;
const nextId = () => `req-${Date.now().toString(36)}-${(counter += 1)}`;

const aborted = () => new DOMException("Aborted", "AbortError");

/**
 * 调一个后端命令。界面取消时通知后端断开那次请求，
 * 并且不管后端回了什么，都按“已取消”收尾。
 */
export async function call<T>(command: string, args: Record<string, unknown>, signal: AbortSignal): Promise<T> {
  if (signal.aborted) throw aborted();
  const id = nextId();
  const onAbort = () => {
    void invoke("cancel_request", { id });
  };
  signal.addEventListener("abort", onAbort, { once: true });
  try {
    const result = await invoke<T>(command, { id, ...args });
    if (signal.aborted) throw aborted();
    return result;
  } catch (err) {
    if (signal.aborted) throw aborted();
    throw err;
  } finally {
    signal.removeEventListener("abort", onAbort);
  }
}

/** 桌面版的引擎：请求都交给 Tauri 后端，密钥不经过界面。 */
export const tauriEngine: Engine = {
  async translate(req, onDelta, signal) {
    let seen = "";
    let finished = false;
    const channel = new Channel<StreamEvent>();
    channel.onmessage = (event) => {
      if (finished || event.type !== "delta") return;
      seen += event.text;
      onDelta(event.text);
    };
    const done = await call<{ text: string; truncated: boolean }>(
      "translate",
      { profile: req.model, text: req.text, target: req.target, onEvent: channel },
      signal
    );
    finished = true;
    // 命令的返回可能比最后几块先到，这里把还没送到的尾巴补上。
    if (done.text.length > seen.length && done.text.startsWith(seen)) onDelta(done.text.slice(seen.length));
    return { truncated: done.truncated };
  },

  lookup(req, signal) {
    return call<Entry>("lookup", { profile: req.model, term: req.term, target: req.target }, signal);
  },

  explain(req, signal) {
    return call<SpanExplanation>(
      "explain",
      { profile: req.model, text: req.text, start: req.start, end: req.end, translation: req.translation },
      signal
    );
  },

  async decide(req, signal) {
    const result = await call<{ choice: "entry" | "translate" | "other"; confidence: number; model: string }>(
      "decide_mode",
      { profile: req.model, text: req.text },
      signal
    );
    return {
      choice: result.choice === "entry" ? "entry" : "translate",
      confidence: result.confidence,
      label: result.model
    };
  }
};
