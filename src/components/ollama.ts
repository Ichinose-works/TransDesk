import type { OllamaStatus } from "../types";

const GB = 1024 ** 3;

const size = (bytes: number) => `${(bytes / GB).toFixed(1)} GB`;

/** 默认地址的端口。用来认出“其实是 Ollama，但走着兼容接口”的服务。 */
export function looksLikeOllama(baseUrl: string): boolean {
  return /:11434(\/|$)/.test(baseUrl.trim());
}

/** 还没选模型时先填哪个：已经加载着的优先；否则挑能用的里面最小的，加载快。太小的译不好，不先选它。 */
export function suggestModel(status: OllamaStatus): string | null {
  if (status.loaded.length > 0) return status.loaded[0].name;
  const bySize = [...status.models].sort((a, b) => a.size - b.size);
  const pick = bySize.find((model) => model.size >= 2 * GB) ?? bySize[bySize.length - 1];
  return pick?.name ?? null;
}

export function describeStatus(status: OllamaStatus): string {
  if (status.models.length === 0) {
    return `已连上 Ollama ${status.version}，还没有装模型。在终端运行 ollama pull 加模型名下载。`;
  }
  const loaded = status.loaded.map((model) => {
    const inMemory = model.size - model.vram;
    const where =
      inMemory > 0.05 * model.size ? `显存 ${size(model.vram)}、内存 ${size(inMemory)}，会比较慢` : `显存 ${size(model.vram)}`;
    return `${model.name}（${where}，上下文 ${model.context}）`;
  });
  const now = loaded.length > 0 ? `现在加载着 ${loaded.join("、")}。` : "";
  return `已连上 Ollama ${status.version}，装了 ${status.models.length} 个模型。${now}`;
}
