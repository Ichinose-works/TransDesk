import type { ModelInfo, ModelProfile, Provider } from "../types";

/**
 * 从服务返回的列表里挑出适合翻译的，其余收起。收起的仍能搜到、能选，请求用的 ID 一个字也不改。
 *
 * 停用与否优先看接口自己说的（OpenAI 的 shutdown_date、Anthropic 的 lifecycle）。
 * 下面的名单只补接口没说的，按具体型号写，没见过的新型号不会被它误伤。
 * 2026-12-28 核对：
 * https://developers.openai.com/api/docs/models/all
 * https://developers.openai.com/api/docs/deprecations
 * https://aistudio.google.com/docs/deprecations
 */
const OLD: Partial<Record<Provider, Set<string>>> = {
  openai: new Set([
    "gpt-4o",
    "gpt-4o-mini",
    "gpt-4.1",
    "gpt-4.1-mini",
    "gpt-4.5-preview",
    "gpt-5.1",
    "gpt-5.2",
    "gpt-5.2-pro",
    "gpt-5.4-nano"
  ]),
  google: new Set([
    "gemini-2.5-pro",
    "gemini-2.5-flash",
    "gemini-2.5-flash-lite",
    "gemini-3-flash-preview",
    "gemini-3.1-flash-lite",
    "gemini-3.5-flash",
    "gemini-3.7-flash",
    "gemini-4-argon"
  ])
};

/** Ollama 和各种兼容服务，区别于固定的三家云端：一般不设密钥，型号的名字也各起各的。 */
export function isOwnService(provider: Provider): boolean {
  return provider === "ollama" || provider === "compatible";
}

const EMBEDDING = /(^|[-_/])embed(ding)?s?([-_:]|$)/;

/** 名字里带这些词的做的是别的事：生图、语音、向量、判断等。只认完整的一节，不认半个词。 */
const SPECIAL: Partial<Record<Provider, RegExp>> = {
  openai:
    /(^|-)(image|audio|realtime|live|transcribe|whisper|tts|embedding|moderation|sora|dall-e|codex|cyber|daybreak|computer-use|deep-research)(-|$)/,
  google:
    /(^|-)(image|nano-banana|audio|live|transcribe|tts|embedding|robotics|computer-use|deep-research|omni|decision|imagen|veo|lyria|genie|antigravity|aqa)(-|$)/,
  // 名字各起各的，只认向量模型。
  ollama: EMBEDDING,
  compatible: EMBEDDING
};

/** 末尾是日期或版本号的固定版本，如 -2026-03-17、-20251001、-001。 */
const SNAPSHOT = /-(\d{4}-\d{2}-\d{2}|\d{8}|\d{2}-\d{4}|\d{2}-\d{2}|\d{4}|\d{3})$/;

const OPENAI_TEXT = /^(ft:)?(gpt-|o\d|chat)/;

/**
 * OpenAI 的 GPT 基本都有 Fast，只列价目表里没有 Fast 价的，微调的也没有。
 * Claude 没有 Fast 的型号会直接报错，所以反过来只列有的。Claude Opus 5 的 Fast 要单独申请，不算。
 * 2026-12-29 核对：
 * https://developers.openai.com/api/docs/pricing
 * https://platform.claude.com/docs/en/build-with-claude/fast-mode
 */
const OPENAI_NO_FAST = new Set(["gpt-5.5-pro", "gpt-5.4-pro", "gpt-5.4-nano", "gpt-5.2-pro", "chat-latest"]);
const CLAUDE_FAST = new Set(["claude-fable-5-2", "claude-mythos-5-2", "claude-opus-5-5"]);

export interface CatalogItem extends ModelInfo {
  /** 默认不列出来的原因；null 是正常列出。 */
  folded: string | null;
  /** 接口没说它能做什么，名字也看不出来。 */
  unsure: boolean;
}

const plain = (id: string) => id.trim().replace(/^models\//, "");

/** 两个写法是不是同一个模型：Google 的 models/ 前缀和 Ollama 的 :latest 都可以省。 */
export function sameModel(a: string, b: string): boolean {
  const [left, right] = [plain(a), plain(b)];
  return left === right || `${left}:latest` === right || left === `${right}:latest`;
}

export function hasFast(provider: Provider, model: string): boolean {
  const id = plain(model).toLowerCase().replace(SNAPSHOT, "");
  if (provider === "openai") return !id.startsWith("ft:") && !OPENAI_NO_FAST.has(id);
  return provider === "anthropic" && CLAUDE_FAST.has(id);
}

/** 这次请求要不要带 Fast。开着但型号没有的，按普通速度请求。 */
export function usesFast(profile: ModelProfile): boolean {
  return profile.fast && hasFast(profile.provider, profile.model);
}

function foldReason(model: ModelInfo, provider: Provider, ids: Set<string>): string | null {
  const id = plain(model.id).toLowerCase();
  if (model.text === false) return "不能翻译";
  if (SPECIAL[provider]?.test(id)) return "专用型号";
  if (model.deprecated) return model.retires ? `${model.retires} 停用` : "即将停用";
  // 本机的名字是用户自己起的，不猜新旧。
  if (isOwnService(provider)) return null;
  const base = id.replace(SNAPSHOT, "");
  if (OLD[provider]?.has(id) || OLD[provider]?.has(base)) return "较旧的型号";
  if (base !== id && ids.has(base)) return "固定版本";
  return null;
}

/** 新的在前。Anthropic 的接口本来就这么排，本机的按名字排方便找。 */
function order(models: ModelInfo[], provider: Provider): ModelInfo[] {
  if (provider === "anthropic") return models;
  const byName = (a: ModelInfo, b: ModelInfo) => a.id.localeCompare(b.id, "en", { numeric: true });
  if (isOwnService(provider)) return [...models].sort(byName);
  const family = (model: ModelInfo) => (provider === "google" && !plain(model.id).startsWith("gemini-") ? 1 : 0);
  return [...models].sort(
    (a, b) => family(a) - family(b) || (b.created ?? 0) - (a.created ?? 0) || byName(b, a)
  );
}

export function catalog(models: ModelInfo[], provider: Provider): CatalogItem[] {
  const unique = [...new Map(models.map((model) => [model.id, model])).values()];
  const ids = new Set(unique.map((model) => plain(model.id).toLowerCase()));
  return order(unique, provider).map((model) => {
    const folded = foldReason(model, provider, ids);
    const silent = model.text === undefined || model.text === null;
    const unsure =
      folded === null &&
      silent &&
      (provider === "google" || (provider === "openai" && !OPENAI_TEXT.test(plain(model.id).toLowerCase())));
    return { ...model, folded, unsure };
  });
}
