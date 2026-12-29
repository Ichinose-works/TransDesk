import { Channel, invoke } from "@tauri-apps/api/core";
import type { Engine } from "../engine";
import { usesFast } from "../models/catalog";
import { alone, readPieces, unchanged } from "../picture/pieces";
import type { Entry, ModelProfile, SpanExplanation } from "../types";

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

/** 调一个边写边送回文字的命令。 */
async function stream(
  command: string,
  args: Record<string, unknown>,
  onDelta: (chunk: string) => void,
  signal: AbortSignal
): Promise<{ text: string; truncated: boolean }> {
  let seen = "";
  let finished = false;
  const channel = new Channel<StreamEvent>();
  channel.onmessage = (event) => {
    if (finished || event.type !== "delta") return;
    seen += event.text;
    onDelta(event.text);
  };
  const done = await call<{ text: string; truncated: boolean }>(command, { ...args, onEvent: channel }, signal);
  finished = true;
  // 命令的返回可能比最后几块先到，这里把还没送到的尾巴补上。
  if (done.text.length > seen.length && done.text.startsWith(seen)) onDelta(done.text.slice(seen.length));
  return done;
}

/** 后端照 fast 发请求，不再看型号，所以在这里先对好。 */
const outgoing = (model: ModelProfile): ModelProfile => ({ ...model, fast: usesFast(model) });

/** 桌面版的引擎：请求都交给 Tauri 后端，密钥不经过界面。 */
export const tauriEngine: Engine = {
  async translate(req, onDelta, signal) {
    const { model, text, target } = req;
    const done = await stream("translate", { profile: outgoing(model), text, target }, onDelta, signal);
    return { truncated: done.truncated };
  },

  async translatePieces(req, onProgress, signal) {
    const { pieces, target } = req;
    const profile = outgoing(req.model);
    const outputs: (string | undefined)[] = pieces.map(() => undefined);
    const missing = () => pieces.flatMap((piece, index) => (piece !== "" && outputs[index] === undefined ? [index] : []));
    const ask = async (only: number[]) => {
      let raw = "";
      const collect = (done: boolean) => {
        for (const [index, text] of readPieces(raw, only, done)) outputs[index] = alone(pieces[index], text);
        onProgress([...outputs]);
      };
      const done = await stream(
        "translate_pieces",
        { profile, pieces, only, target },
        (chunk) => {
          raw += chunk;
          if (!signal.aborted) collect(false);
        },
        signal
      );
      raw = done.text;
      collect(true);
      return done.truncated;
    };
    const all = missing();
    if (all.length === 1) {
      // 只有一段就不用标号，照平常翻。
      const [only] = all;
      let text = "";
      const done = await stream("translate", { profile, text: pieces[only], target }, (chunk) => {
        text += chunk;
        outputs[only] = text.replace(/\s*\n\s*/g, " ").trim() || undefined;
        if (!signal.aborted) onProgress([...outputs]);
      }, signal);
      return { outputs, truncated: done.truncated };
    }
    let truncated = await ask(all);
    // 小模型偶尔会漏掉几段，或者把大半张图照抄一遍，只补问这些。一段也没有就不是漏，再问也一样。
    const same = all.filter((index) => /\p{L}/u.test(pieces[index]) && unchanged(pieces[index], outputs[index] ?? ""));
    const left = same.length > 2 && same.length * 2 > all.length ? [...missing(), ...same].sort((a, b) => a - b) : missing();
    if (!truncated && left.length > 0 && missing().length < all.length) truncated = await ask(left);
    return { outputs, truncated };
  },

  lookup(req, signal) {
    return call<Entry>("lookup", { profile: outgoing(req.model), term: req.term, target: req.target }, signal);
  },

  explain(req, signal) {
    return call<SpanExplanation>(
      "explain",
      { profile: outgoing(req.model), text: req.text, start: req.start, end: req.end, translation: req.translation },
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
