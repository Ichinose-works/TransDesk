/** 译成哪种语言。auto：外文译成中文，中文译成英文。 */
export type TargetLang = "auto" | "zh" | "en" | "ja";

/** 模型服务走哪种接口。ollama 是它自己的接口；compatible 是 OpenAI 兼容接口，LM Studio 和多数中转服务用它。 */
export type Provider = "openai" | "google" | "anthropic" | "ollama" | "compatible";

/** 思考强度。default 是不传这个参数，跟随模型自己的默认。 */
export type Effort = "default" | "none" | "low" | "medium" | "high";

/** 窗口版式：wide 左右两栏，compact 上下叠放。 */
export type Layout = "wide" | "compact";

/** 这次输入按什么处理。auto 由规则（和决策模型）判断。 */
export type ModeChoice = "auto" | "entry" | "translate";

/** 来自 Windows 凭据库的绑定信息。旧版没有记录密钥适用的接口和地址。 */
export interface KeyTarget {
  provider: Provider;
  baseUrl: string;
}

/** 一个模型服务。 */
export interface ModelProfile {
  id: string;
  name: string;
  provider: Provider;
  baseUrl: string;
  model: string;
  effort: Effort;
  /** 只对 OpenAI 和 Anthropic 有用：请求 Fast，出字更快，也更贵。型号有没有 Fast 见 usesFast。 */
  fast: boolean;
  /** 可选：一个含 base_url 和 api_key 的 JSON 文件。填了就从它读地址和密钥。 */
  connectionFile: string;
  /** 只对 Ollama 有用：用完以后模型在显存里留多久。空着跟随 Ollama 的设置。 */
  keepAlive: string;
  /** 只对 Ollama 有用：上下文长度，0 是按原文长短自动定。 */
  context: number;
  keyTarget: KeyTarget | "legacy" | null;
}

/** 拿不准是词条还是整段时，要不要问云端的决策模型。 */
export interface DecisionSettings {
  enabled: boolean;
  /** 用哪个服务的密钥去问，只能是 OpenAI 或 Google 的服务。 */
  profileId: string | null;
}

export interface Settings {
  profiles: ModelProfile[];
  activeProfileId: string;
  target: TargetLang;
  /** 在原文里划选后直接解释；关掉则划选后要点一下按钮。 */
  autoExplain: boolean;
  /** 粘贴文字，或者粘贴、拖入、打开图片后直接翻译；关掉则按 Enter 才翻译。 */
  translateOnPaste: boolean;
  /** 呼出带入剪贴板内容后直接翻译。 */
  translateOnSummon: boolean;
  /** 截图认完字后直接翻译。 */
  translateOnCapture: boolean;
  /** 快捷键呼出时带入剪贴板里的文字或图片。 */
  pasteOnSummon: boolean;
  hotkey: string;
  layout: Layout;
  decision: DecisionSettings;
  ocrHotkey: string;
  /** 识字结果里，把因为排版折开的行接成段。 */
  ocrMergeLines: boolean;
  /** 原文来自图片时，结果显示成换好文字的图，而不是一段文字。 */
  pictureView: boolean;
  redraw: RedrawSettings;
}

/** 用云端的图像模型把整张图重画一遍。没选服务就是不用。 */
export interface RedrawSettings {
  /** 只能是 OpenAI 或 Google 的服务。 */
  profileId: string | null;
  model: string;
}

export interface Range {
  start: number;
  end: number;
}

export interface TranslateRequest {
  text: string;
  target: TargetLang;
  model: ModelProfile;
}

export interface TranslateMeta {
  /** 识别出的原文语言，显示用。真实模型不单独返回这一项。 */
  detected?: string;
  /** 模型输出到了长度上限，译文可能没写完。 */
  truncated?: boolean;
  /** 图上有几段没译出来，留着原文。 */
  missing?: number;
  /** 模型没有分段回答，只有一整段译文，放不回图上。 */
  unplaced?: boolean;
}

export interface LookupRequest {
  term: string;
  target: TargetLang;
  model: ModelProfile;
}

export interface Sense {
  /** 词性，如 n.、v.、phr. */
  pos: string;
  /** 地区、语体等标注，如「美」「口语」。 */
  label?: string;
  gloss: string;
  example?: { source: string; translation: string };
}

/** 词条：查一个词或短语时的结果，至少给出多个义项。 */
export interface Entry {
  term: string;
  phonetic?: string;
  senses: Sense[];
  collocations?: { phrase: string; gloss: string }[];
  note?: string;
}

export interface ExplainRequest {
  /** 整段原文，作为上下文。 */
  text: string;
  /** 划选部分在原文里的位置。 */
  start: number;
  end: number;
  /** 已有的整段译文，用来对应出译文里的那一小段。 */
  translation: string;
  model: ModelProfile;
}

/** 划选部分在这句话里的意思。 */
export interface SpanExplanation {
  selected: string;
  meaning: string;
  /** 词性或用法。 */
  role?: string;
  /** 为什么在这里是这个意思。 */
  note: string;
  /** 这个词在别处常见的其他意思，用来对照。 */
  elsewhere?: string[];
  /** 译文里对应的那一小段，用来在译文里同步高亮。 */
  target?: string;
  /** 可以接着查完整词条的词。 */
  entryTerm?: string;
}

/** 图上的文字分段翻译。 */
export interface PiecesRequest {
  /** 空着的不翻，只占位置。 */
  pieces: string[];
  target: TargetLang;
  model: ModelProfile;
}

export interface PiecesResult {
  /** 和 pieces 一一对应，没译出来的是空的。 */
  outputs: (string | undefined)[];
  truncated: boolean;
}

export interface DecideRequest {
  text: string;
  /** 借哪个服务的密钥去问决策模型。 */
  model: ModelProfile;
}

/** 决策模型的回答。 */
export interface Decision {
  choice: "entry" | "translate";
  /** 0 到 1，模型对这个选择的把握。 */
  confidence: number;
  /** 决策模型的名字，显示用。 */
  label: string;
}

/** 服务列出来的一个模型。接口没说的留空。 */
export interface ModelInfo {
  /** 请求时原样发出去的名字。 */
  id: string;
  /** 给人看的名字。 */
  name?: string | null;
  /** 能不能生成文字。 */
  text?: boolean | null;
  /** 服务已经宣布要停用，以及停用的日期。 */
  deprecated?: boolean;
  retires?: string | null;
  /** 发布时间，Unix 秒。 */
  created?: number | null;
}

export interface ModelListing {
  /** 这份列表是哪个账号的，见 modelScope。 */
  scope: string;
  models: ModelInfo[];
}

/** 设置面板和模型选择器要用到、但不属于“问模型”的那些操作。Demo 和桌面版各有一份实现。 */
export interface SettingsServices {
  demo: boolean;
  saveKey(profile: ModelProfile, key: string): Promise<KeyTarget>;
  bindLegacyKey(profile: ModelProfile): Promise<KeyTarget>;
  deleteKey(profileId: string): Promise<void>;
  listModels(profile: ModelProfile): Promise<ModelListing>;
  /** 这个服务现在连的是哪个账号，不联网。地址或密钥变了，结果就变。 */
  modelScope(profile: ModelProfile): Promise<string>;
  ollamaStatus(profile: ModelProfile): Promise<OllamaStatus>;
}

export interface OllamaStatus {
  version: string;
  /** 装好的模型，大小是字节。 */
  models: { name: string; size: number }[];
  /** 正加载着的模型。vram 比 size 小，说明有一部分在内存里跑。 */
  loaded: { name: string; size: number; vram: number; context: number }[];
}

/** 原图里的一个四边形，从左上角起顺时针，坐标是像素。 */
export type Quad = [[number, number], [number, number], [number, number], [number, number]];

/** 一段文字（表格是一格）在图上占的地方，一行一个框。 */
export interface Area {
  quads: Quad[];
  vertical: boolean;
}

/** 从图上认出来的文字。 */
export interface OcrReading {
  /** 照图上的换行来。 */
  lines: string;
  /** 把因为排版折开的行接成段。 */
  paragraphs: string;
  /** 上面两份文字按换行和制表符切开，每一格在图上的位置。 */
  lineAreas: Area[];
  paragraphAreas: Area[];
  /** paragraphAreas 里有些是一句话折成的几行，这里把它们的序号串在一起。 */
  flows: number[][];
}

/** 本机识字。图片留在后端，一次只有一张。Demo 里没有。 */
export interface OcrService {
  /** 让用户在屏幕上框一块。截好以后另有事件通知，见 DesktopApp。 */
  capture(): Promise<void>;
  open(file: File): Promise<void>;
  openClipboard(): Promise<void>;
  /** 顺时针转 90 度。 */
  rotate(): Promise<void>;
  preview(): Promise<Blob>;
  read(signal: AbortSignal): Promise<OcrReading>;
  close(): Promise<void>;
}

/** 一段原文在图上的样子，长度是原图的像素。各项的意思见后端的 erase::Spot。 */
export interface Spot {
  x: number;
  y: number;
  width: number;
  height: number;
  angle: number;
  vertical: boolean;
  rows: number;
  line: number;
  pitch: number;
  glyphs: number;
  coverage: number;
  align: "left" | "center" | "right";
  left: number;
  right: number;
  below: number;
  ink: [number, number, number];
  paper: [number, number, number];
  outline: [number, number, number] | null;
  busy: boolean;
  quads: Quad[];
}

export interface CleanedPicture {
  width: number;
  height: number;
  spots: Spot[];
}

/** 在图片上直接换文字。用的是 OcrService 打开的那张图。Demo 里没有。 */
export interface PictureService {
  /** 擦掉这些地方的原文。擦好的图用 layer 取。 */
  clean(areas: Area[], signal: AbortSignal): Promise<CleanedPicture>;
  /** 用补图模型重画这些地方的背景，再用 layer 取。 */
  inpaint(areas: Area[], onProgress: (part: number) => void, signal: AbortSignal): Promise<void>;
  layer(name: "original" | "cleaned"): Promise<Blob>;
  /** 把整张图发给云端的图像模型，照着译文重画。 */
  redraw(model: ModelProfile, replacements: { source: string; translation: string }[], signal: AbortSignal): Promise<Blob>;
  copy(picture: Blob): Promise<void>;
  /** 让用户选地方存。取消了就返回 false。 */
  save(picture: Blob): Promise<boolean>;
  inpainter: {
    status(): Promise<{ ready: boolean; size: number }>;
    download(onProgress: (received: number) => void, signal: AbortSignal): Promise<void>;
    remove(): Promise<void>;
  };
}
