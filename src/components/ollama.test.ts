import { describe, expect, it } from "vitest";
import type { OllamaStatus } from "../types";
import { describeStatus, looksLikeOllama, suggestModel } from "./ollama";

const GB = 1024 ** 3;
const status = (part: Partial<OllamaStatus>): OllamaStatus => ({ version: "1.0", models: [], loaded: [], ...part });

describe("suggestModel：还没选模型时先填哪个", () => {
  const models = [
    { name: "big", size: 34 * GB },
    { name: "tiny", size: 0.3 * GB },
    { name: "medium", size: 6 * GB }
  ];

  it("挑够用的里面最小的", () => {
    expect(suggestModel(status({ models }))).toBe("medium");
    expect(suggestModel(status({ models: [models[1]] }))).toBe("tiny");
    expect(suggestModel(status({}))).toBeNull();
  });

  it("有正加载着的就用它", () => {
    const loaded = [{ name: "big", size: 34 * GB, vram: 34 * GB, context: 8192 }];
    expect(suggestModel(status({ models, loaded }))).toBe("big");
  });
});

describe("describeStatus", () => {
  it("一部分放不进显存时提醒会慢", () => {
    const models = [{ name: "big", size: 34 * GB }];
    const loaded = (vram: number) => [{ name: "big", size: 34 * GB, vram: vram * GB, context: 8192 }];
    expect(describeStatus(status({ models, loaded: loaded(14) }))).toContain("内存 20.0 GB，会比较慢");
    expect(describeStatus(status({ models, loaded: loaded(34) }))).not.toContain("慢");
  });
});

describe("looksLikeOllama", () => {
  it("按默认端口认", () => {
    expect(looksLikeOllama("http://127.0.0.1:11434/v1")).toBe(true);
    expect(looksLikeOllama("http://192.0.2.7:11434")).toBe(true);
    expect(looksLikeOllama("http://127.0.0.1:1234/v1")).toBe(false);
  });
});
