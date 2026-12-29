import type {
  DecideRequest,
  Decision,
  Entry,
  ExplainRequest,
  LookupRequest,
  PiecesRequest,
  PiecesResult,
  SpanExplanation,
  TranslateMeta,
  TranslateRequest
} from "./types";

/**
 * 界面和模型之间的唯一接口。Demo 用样例数据实现它（src/demo/fakeEngine.ts），
 * 桌面版经 Tauri 后端去问真实模型（src/desktop/tauriEngine.ts）。
 */
export interface Engine {
  /** 整段翻译，译文分块经 onDelta 送回。 */
  translate(req: TranslateRequest, onDelta: (chunk: string) => void, signal: AbortSignal): Promise<TranslateMeta>;
  /** 图上的文字分段翻译，每次有进展都把到现在为止的结果交给 onProgress。没有这个方法就当一整段翻。 */
  translatePieces?(
    req: PiecesRequest,
    onProgress: (outputs: (string | undefined)[]) => void,
    signal: AbortSignal
  ): Promise<PiecesResult>;
  /** 查一个词或短语的词条。 */
  lookup(req: LookupRequest, signal: AbortSignal): Promise<Entry>;
  /** 解释原文里划选的一小段在整句里的意思。 */
  explain(req: ExplainRequest, signal: AbortSignal): Promise<SpanExplanation>;
  /** 问决策模型：这段输入是词条还是整段。没有这个方法就只按规则判断。 */
  decide?(req: DecideRequest, signal: AbortSignal): Promise<Decision>;
}

export type InputMode = "empty" | "entry" | "translate";

/** 规则一眼能定的给出结果，定不了的是 unsure。 */
export type QuickMode = "entry" | "translate" | "unsure";

const CJK = /[぀-ヿ㐀-鿿가-힯]/;
const CJK_SENTENCE_END = /[。！？!?；;]/;
const LATIN_SENTENCE_END = /[.!?]["'”’)\]]?$/;

/**
 * 只判断明摆着的情况：一个词是词条，多行或很长的是整段，带句末标点的短句是整段。
 * 中间那一段（两到八个词的短语、三到二十四个字的中文）规则容易判错，交给调用方再定。
 */
export function quickMode(raw: string): QuickMode {
  const text = raw.trim();
  if (text.includes("\n")) return "translate";
  if (CJK.test(text)) {
    const length = [...text].length;
    if (length <= 2) return "entry";
    if (length > 24 || CJK_SENTENCE_END.test(text)) return "translate";
    return "unsure";
  }
  const words = text.split(/\s+/);
  if (words.length === 1) return "entry";
  if (words.length > 8 || text.length > 80) return "translate";
  if (LATIN_SENTENCE_END.test(text)) return "translate";
  return "unsure";
}

/** 规则拿不准的那一段按长短猜：不超过 4 个词（中日韩文字不超过 6 个字）当词条。 */
export function guessMode(raw: string): "entry" | "translate" {
  const text = raw.trim();
  if (CJK.test(text)) return [...text].length <= 6 ? "entry" : "translate";
  const words = text.split(/\s+/);
  return words.length <= 4 && text.length <= 40 ? "entry" : "translate";
}

/** 只靠规则判断输入该当词条查还是整段翻译。 */
export function detectMode(raw: string): InputMode {
  if (!raw.trim()) return "empty";
  const quick = quickMode(raw);
  return quick === "unsure" ? guessMode(raw) : quick;
}

export function isAbort(err: unknown): boolean {
  return err instanceof DOMException && err.name === "AbortError";
}
