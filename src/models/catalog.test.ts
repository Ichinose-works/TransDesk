import { describe, expect, it } from "vitest";
import type { ModelInfo, Provider } from "../types";
import { catalog, hasFast, sameModel } from "./catalog";

const models = (...ids: string[]): ModelInfo[] => ids.map((id) => ({ id }));
const shown = (list: ModelInfo[], provider: Provider) =>
  catalog(list, provider)
    .filter((item) => item.folded === null)
    .map((item) => item.id);
const all = (list: ModelInfo[], provider: Provider) => catalog(list, provider).map((item) => item.id);

describe("catalog：默认只列适合翻译的，其余收起但不丢", () => {
  it("OpenAI 收起旧款和专用型号，没见过的新型号照常列出", () => {
    const list = models(
      "gpt-4o",
      "gpt-4o-newvariant",
      "future-preview",
      "text-embedding-3-large",
      "future-preview",
      "custom-chat"
    );
    expect(shown(list, "openai").sort()).toEqual(["custom-chat", "future-preview", "gpt-4o-newvariant"]);
    expect(all(list, "openai").sort()).toEqual([
      "custom-chat",
      "future-preview",
      "gpt-4o",
      "gpt-4o-newvariant",
      "text-embedding-3-large"
    ]);
  });

  it("通用名和固定版本都在时才收起固定版本", () => {
    const list = models("next", "next-2030-01-02", "solo-2030-01-02");
    expect(shown(list, "openai").sort()).toEqual(["next", "solo-2030-01-02"]);
  });

  it("Google 的 ID 原样保留，生图和语音的收起", () => {
    const list = models(
      "models/gemini-2.5-flash",
      "models/gemini-2.5-newvariant",
      "models/gemini-next-preview",
      "models/gemini-next-image",
      "models/gemini-next-tts"
    );
    expect(shown(list, "google").sort()).toEqual(["models/gemini-2.5-newvariant", "models/gemini-next-preview"]);
    expect(all(list, "google")).toHaveLength(5);
  });

  it("本机模型尊重自己的名字，只收起向量模型", () => {
    const list = models("gpt-4o", "local:latest", "local:latest", "nomic-embed-text:latest", "embedder-chat");
    expect(shown(list, "compatible")).toEqual(["embedder-chat", "gpt-4o", "local:latest"]);
    expect(shown(list, "ollama")).toEqual(["embedder-chat", "gpt-4o", "local:latest"]);
  });

  it("接口说了能不能生成文字就听接口的，没说的标成未确认", () => {
    const list: ModelInfo[] = [
      { id: "writer", text: true },
      { id: "prism-vNext", text: false },
      { id: "unannounced", text: null }
    ];
    const items = catalog(list, "google");
    expect(items.filter((item) => item.folded === null).map((item) => [item.id, item.unsure])).toEqual([
      ["writer", false],
      ["unannounced", true]
    ]);
  });

  it("接口说要停用的收起，并写明日期", () => {
    const [current, leaving] = catalog(
      [
        { id: "claude-b", text: true },
        { id: "claude-a", text: true, deprecated: true, retires: "2027-01-22" }
      ],
      "anthropic"
    );
    expect(current.folded).toBeNull();
    expect(leaving.folded).toBe("2027-01-22 停用");
  });

  it("新的排在前面", () => {
    const openai: ModelInfo[] = [
      { id: "gpt-6-a", created: 1 },
      { id: "gpt-7-a", created: 3 },
      { id: "gpt-6.5-a", created: 2 }
    ];
    expect(shown(openai, "openai")).toEqual(["gpt-7-a", "gpt-6.5-a", "gpt-6-a"]);
    expect(shown(models("gemma-9", "gemini-4-x", "gemini-10-x"), "google")).toEqual([
      "gemini-10-x",
      "gemini-4-x",
      "gemma-9"
    ]);
  });
});

describe("hasFast：没有 Fast 的型号按普通速度请求", () => {
  it("OpenAI 只排除没有 Fast 价的和微调的，新型号当作有", () => {
    const fast = (id: string) => hasFast("openai", id);
    expect(["gpt-6.2-astra", "gpt-9-new", "gpt-5.4-2026-03-05"].every(fast)).toBe(true);
    expect(["gpt-5.5-pro", "gpt-5.4-nano-2026-03-17", "ft:gpt-4.1:team::abc"].some(fast)).toBe(false);
  });

  it("Claude 只认列明的，别的发过去会报错", () => {
    expect(hasFast("anthropic", "claude-opus-5-5")).toBe(true);
    expect(["claude-opus-5", "claude-sonnet-5-5", "claude-haiku-5-5"].some((id) => hasFast("anthropic", id))).toBe(false);
  });
});

describe("sameModel：省略写法算同一个", () => {
  it("认 models/ 前缀和 :latest，不认别的差别", () => {
    expect(sameModel("models/gemini-x", "gemini-x")).toBe(true);
    expect(sameModel("qwen", "qwen:latest")).toBe(true);
    expect(sameModel("qwen:4b", "qwen:latest")).toBe(false);
  });
});
