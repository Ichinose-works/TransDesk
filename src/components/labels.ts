import type { Effort, ModelProfile, Provider, TargetLang } from "../types";

export const TARGET_OPTIONS: { value: TargetLang; short: string; long: string }[] = [
  { value: "auto", short: "自动", long: "自动（外文译成中文，中文译成英文）" },
  { value: "zh", short: "中文", long: "中文" },
  { value: "en", short: "英文", long: "英文" },
  { value: "ja", short: "日文", long: "日文" }
];

export interface ProviderPreset {
  provider: Provider;
  label: string;
  /** 新建这类服务时预填的名称、地址、模型名和思考强度。 */
  name: string;
  baseUrl: string;
  model: string;
  effort: Effort;
  keyHint: string;
}

/**
 * 四种接口各自的预填值。模型名只是起点，填好密钥后可以刷新出服务实际提供的列表。
 * 翻译不需要深想，云端三家的思考强度都预填“低”，免得等很久才出字。
 */
export const PROVIDER_PRESETS: ProviderPreset[] = [
  {
    provider: "openai",
    label: "OpenAI",
    name: "OpenAI",
    baseUrl: "https://api.openai.com/v1",
    model: "gpt-6.2-astra",
    effort: "low",
    keyHint: "粘贴 OpenAI 的密钥"
  },
  {
    provider: "google",
    label: "Google Gemini",
    name: "Google",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta",
    model: "gemini-4-hydrogen",
    effort: "low",
    keyHint: "粘贴 Gemini 的密钥"
  },
  {
    provider: "anthropic",
    label: "Anthropic Claude",
    name: "Anthropic",
    baseUrl: "https://api.anthropic.com/v1",
    model: "claude-opus-5-5",
    effort: "low",
    keyHint: "粘贴 Anthropic 的密钥"
  },
  {
    provider: "compatible",
    label: "OpenAI 兼容（Ollama 等）",
    name: "本地 Ollama",
    baseUrl: "http://127.0.0.1:11434/v1",
    model: "",
    effort: "none",
    keyHint: "本机服务一般不用填"
  }
];

export function presetFor(provider: Provider): ProviderPreset {
  return PROVIDER_PRESETS.find((preset) => preset.provider === provider) ?? PROVIDER_PRESETS[0];
}

export const EFFORT_OPTIONS: { value: Effort; label: string }[] = [
  { value: "default", label: "跟随模型默认" },
  { value: "none", label: "关闭或最低" },
  { value: "low", label: "低" },
  { value: "medium", label: "中" },
  { value: "high", label: "高" }
];

/** 第一次运行时的服务列表：四种接口各一个，都还没有密钥。 */
export function defaultProfiles(): ModelProfile[] {
  return PROVIDER_PRESETS.map((preset) => ({
    id: preset.provider === "compatible" ? "ollama" : preset.provider,
    name: preset.name,
    provider: preset.provider,
    baseUrl: preset.baseUrl,
    model: preset.model,
    effort: preset.effort,
    connectionFile: "",
    hasKey: false
  }));
}

/** 云端三家没有密钥就用不了；本机服务一般不设密钥。 */
export function lacksKey(profile: ModelProfile): boolean {
  return profile.provider !== "compatible" && !profile.hasKey;
}

export function profileLabel(profile: ModelProfile): string {
  return profile.model ? `${profile.name} · ${profile.model}` : profile.name;
}

/** 决策模型只有 OpenAI 和 Google 有，名字是各家固定的。 */
export function decisionModelName(provider: Provider): string | null {
  if (provider === "openai") return "gpt-6-luna";
  if (provider === "google") return "gemini-decision-1";
  return null;
}
