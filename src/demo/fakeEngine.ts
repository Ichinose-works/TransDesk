import type { Engine } from "../engine";
import type { Range } from "../types";
import { SAMPLE_ENTRIES, SAMPLE_PARAGRAPH, SAMPLE_SPANS, type SampleSpan } from "./sampleData";

/** Demo 没有对应样例时抛出。界面据此说明「这里接上模型后才有结果」。 */
export class NoSampleError extends Error {
  constructor() {
    super("Demo 里没有这段内容的样例");
    this.name = "NoSampleError";
  }
}

function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new DOMException("Aborted", "AbortError"));
      return;
    }
    const timer = setTimeout(resolve, ms);
    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        reject(new DOMException("Aborted", "AbortError"));
      },
      { once: true }
    );
  });
}

const normalize = (text: string) => text.trim().replace(/\s+/g, " ");

/** 把译文切成一到三个字的小块，模拟流式输出。 */
function chunks(text: string): string[] {
  const sizes = [2, 1, 3, 2, 2, 1, 3];
  const out: string[] = [];
  let at = 0;
  for (let i = 0; at < text.length; i += 1) {
    const size = sizes[i % sizes.length];
    out.push(text.slice(at, at + size));
    at += size;
  }
  return out;
}

function overlapRatio(a: Range, b: Range): number {
  const overlap = Math.min(a.end, b.end) - Math.max(a.start, b.start);
  if (overlap <= 0) return 0;
  const union = Math.max(a.end, b.end) - Math.min(a.start, b.start);
  return overlap / union;
}

function locate(text: string, span: SampleSpan): Range | null {
  const start = text.indexOf(span.source);
  return start < 0 ? null : { start, end: start + span.source.length };
}

function matchSpan(text: string, selected: Range): SampleSpan | null {
  let best: { span: SampleSpan; score: number } | null = null;
  for (const span of SAMPLE_SPANS) {
    const range = locate(text, span);
    if (!range) continue;
    const score = overlapRatio(range, selected);
    if (score >= 0.6 && (!best || score > best.score)) best = { span, score };
  }
  return best?.span ?? null;
}

/** Demo 专用：原文里哪些位置有样例解释，用来画虚线提示。 */
export function sampleHints(text: string): Range[] {
  if (normalize(text) !== normalize(SAMPLE_PARAGRAPH.source)) return [];
  return SAMPLE_SPANS.filter((span) => span.hint)
    .map((span) => locate(text, span))
    .filter((range): range is Range => range !== null);
}

export const fakeEngine: Engine = {
  async translate(req, onDelta, signal) {
    const local = req.model.provider === "compatible";
    if (normalize(req.text) !== normalize(SAMPLE_PARAGRAPH.source)) {
      await sleep(400, signal);
      throw new NoSampleError();
    }
    await sleep(local ? 900 : 400, signal);
    for (const chunk of chunks(SAMPLE_PARAGRAPH.translation)) {
      onDelta(chunk);
      await sleep(local ? 75 : 34, signal);
    }
    return { detected: SAMPLE_PARAGRAPH.detected };
  },

  async lookup(req, signal) {
    await sleep(req.model.provider === "compatible" ? 1100 : 550, signal);
    const term = normalize(req.term).toLowerCase();
    const entry = SAMPLE_ENTRIES.find((item) => item.term === term);
    if (!entry) throw new NoSampleError();
    return entry;
  },

  async explain(req, signal) {
    await sleep(req.model.provider === "compatible" ? 800 : 420, signal);
    const span = matchSpan(req.text, { start: req.start, end: req.end });
    if (!span) throw new NoSampleError();
    return { selected: req.text.slice(req.start, req.end), ...span.data };
  }
};
