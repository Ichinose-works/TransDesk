import type { Entry, ModelInfo, ModelProfile, Provider, Settings, SpanExplanation } from "../types";

/** Demo 用的样例。全部是手写的，不来自任何模型。 */

export const SAMPLE_PARAGRAPH = {
  source:
    "The committee decided to table the proposal until the new figures come in, which effectively put the whole project on ice. Before the vote, the finance lead broke down the costs line by line, and it was clear the budget would not stretch that far. Nobody was happy about the delay, but most members agreed it was the sensible call.",
  translation:
    "委员会决定在新数据出来之前先搁置这项提案，这实际上让整个项目陷入了停滞。表决前，财务负责人逐项拆解了各项成本，预算显然撑不到那个程度。没有人对延期感到高兴，但多数委员都认同这是明智的抉择。",
  detected: "英语"
};

export interface SampleSpan {
  /** 原文里的这一小段，按字面匹配。 */
  source: string;
  /** 在 Demo 里用虚线标出来，提示这里有样例解释。 */
  hint?: boolean;
  data: Omit<SpanExplanation, "selected">;
}

export const SAMPLE_SPANS: SampleSpan[] = [
  {
    source: "table",
    hint: true,
    data: {
      meaning: "搁置",
      role: "动词 · 美式用法",
      note: "后面的 until the new figures come in 说明提案是往后放，句尾的 on ice 说的也是同一件事。英式英语里 table a proposal 意思相反，是把提案提出来讨论，读英国材料时要留意。",
      elsewhere: ["桌子", "表格", "（英）提交讨论"],
      target: "搁置",
      entryTerm: "table"
    }
  },
  {
    source: "table the proposal",
    data: {
      meaning: "搁置这项提案",
      role: "动宾短语",
      note: "table 在这里作动词，美式用法，指暂缓审议。整句是说提案先放一放，等新数据出来再议。",
      target: "搁置这项提案",
      entryTerm: "table"
    }
  },
  {
    source: "figures",
    hint: true,
    data: {
      meaning: "数据",
      role: "名词 · 复数",
      note: "new figures 指新一期的统计数字。这句说的是等数字出来再做决定，所以不是“人物”，也不是“身材”。",
      elsewhere: ["人物", "身材、体形", "图形、图表"],
      target: "数据"
    }
  },
  {
    source: "come in",
    hint: true,
    data: {
      meaning: "出来、报上来",
      role: "短语动词",
      note: "主语是 figures，指数据公布或送到，不是“走进来”这个动作。",
      elsewhere: ["进来", "（潮水）上涨", "（比赛中）取得某个名次"],
      target: "出来"
    }
  },
  {
    source: "the new figures come in",
    data: {
      meaning: "新数据出来",
      role: "从句",
      note: "figures 是统计数字，come in 指数字公布或报上来。",
      target: "新数据出来"
    }
  },
  {
    source: "effectively",
    hint: true,
    data: {
      meaning: "实际上",
      role: "副词",
      note: "这里说的是结果等同于项目停了下来，不是说“做得很有效”。effectively 放在动词前、表示“实质上等于”时都是这个意思。",
      elsewhere: ["有效地"],
      target: "实际上"
    }
  },
  {
    source: "on ice",
    hint: true,
    data: {
      meaning: "停滞、搁置",
      role: "习语",
      note: "put something on ice 是把事情暂时冻结，以后再说。和前半句的 table 相呼应。",
      elsewhere: ["（饮料）加冰", "在冰上（表演）"],
      target: "停滞"
    }
  },
  {
    source: "put the whole project on ice",
    data: {
      meaning: "让整个项目停了下来",
      role: "习语 put … on ice",
      note: "put something on ice 是暂时冻结。这里指提案一搁置，整个项目也跟着停下。",
      target: "让整个项目陷入了停滞"
    }
  },
  {
    source: "lead",
    hint: true,
    data: {
      meaning: "负责人",
      role: "名词",
      note: "finance lead 是财务这一块的负责人。lead 在这里读 /liːd/，是名词，不是动词“带领”，也不是金属“铅”（读 /led/）。",
      elsewhere: ["带领、领导", "领先", "铅"],
      target: "负责人"
    }
  },
  {
    source: "finance lead",
    data: {
      meaning: "财务负责人",
      role: "名词短语",
      note: "lead 作名词指某一块工作的负责人，finance lead 就是管财务的那个人。",
      target: "财务负责人"
    }
  },
  {
    source: "broke down",
    hint: true,
    data: {
      meaning: "逐项拆解",
      role: "短语动词 break down 的过去式",
      note: "宾语是 the costs，后面还有 line by line，所以是把成本拆开来逐项说明，不是“出故障”，也不是“情绪崩溃”。",
      elsewhere: ["出故障、抛锚", "（谈判）破裂", "情绪失控"],
      target: "拆解了",
      entryTerm: "break down"
    }
  },
  {
    source: "line by line",
    hint: true,
    data: {
      meaning: "逐项",
      role: "副词短语",
      note: "字面是一行一行，这里指照着预算表逐条过一遍。",
      target: "逐项"
    }
  },
  {
    source: "stretch",
    hint: true,
    data: {
      meaning: "撑得到、够用到",
      role: "动词",
      note: "主语是 the budget。说预算 stretch 到某个程度，是指钱够用到那里；would not stretch that far 就是不够。",
      elsewhere: ["拉伸、伸展", "延续（一段时间）"],
      target: "撑"
    }
  },
  {
    source: "call",
    hint: true,
    data: {
      meaning: "决定、抉择",
      role: "名词 · 口语",
      note: "the sensible call 是“明智的决定”。call 作名词指需要拿主意时做出的判断，和电话无关。",
      elsewhere: ["电话、通话", "呼喊", "（裁判的）判罚"],
      target: "抉择"
    }
  },
  {
    source: "sensible call",
    data: {
      meaning: "明智的抉择",
      role: "名词短语",
      note: "call 在这里是“决定”，sensible 是“合乎情理的、明智的”。",
      target: "明智的抉择"
    }
  }
];

export const SAMPLE_ENTRIES: Entry[] = [
  {
    term: "table",
    phonetic: "/ˈteɪb(ə)l/",
    senses: [
      {
        pos: "n.",
        gloss: "桌子；餐桌",
        example: { source: "We sat around the kitchen table.", translation: "我们围坐在厨房的桌子旁。" }
      },
      {
        pos: "n.",
        gloss: "表格；一览表",
        example: { source: "Table 2 shows the results by region.", translation: "表 2 按地区列出了结果。" }
      },
      {
        pos: "v.",
        label: "美",
        gloss: "搁置，暂缓审议（议案、提议）",
        example: {
          source: "The senate tabled the bill until the next session.",
          translation: "参议院把这项法案搁置到下一个会期。"
        }
      },
      {
        pos: "v.",
        label: "英",
        gloss: "把（议案、提议）提交讨论",
        example: { source: "The opposition tabled an amendment.", translation: "反对党提出了一项修正案。" }
      },
      {
        pos: "n.",
        gloss: "（比赛的）积分榜，排名表",
        example: { source: "They finished top of the table.", translation: "他们最终排在积分榜首位。" }
      }
    ],
    collocations: [
      { phrase: "on the table", gloss: "摆上台面，供讨论" },
      { phrase: "turn the tables", gloss: "扭转局面" },
      { phrase: "under the table", gloss: "私下里，暗中" },
      { phrase: "table of contents", gloss: "目录" }
    ],
    note: "作动词时美式和英式的意思正好相反，要看材料出自哪里。"
  },
  {
    term: "break down",
    phonetic: "/ˌbreɪk ˈdaʊn/",
    senses: [
      {
        pos: "phr. v.",
        gloss: "（机器、车辆）出故障，抛锚",
        example: { source: "The bus broke down on the motorway.", translation: "公共汽车在高速公路上抛锚了。" }
      },
      {
        pos: "phr. v.",
        gloss: "（谈判、关系）破裂",
        example: { source: "Talks broke down over pay.", translation: "谈判因为薪酬问题破裂了。" }
      },
      {
        pos: "phr. v.",
        gloss: "情绪失控，忍不住哭出来",
        example: {
          source: "She broke down when she heard the news.",
          translation: "听到消息，她一下子哭了出来。"
        }
      },
      {
        pos: "phr. v.",
        gloss: "把……拆开来说明；逐项列出",
        example: { source: "Let me break down the costs for you.", translation: "我来给你逐项说明这些费用。" }
      },
      {
        pos: "phr. v.",
        gloss: "（物质）分解",
        example: { source: "Enzymes break down proteins.", translation: "酶能分解蛋白质。" }
      }
    ],
    collocations: [
      { phrase: "break down barriers", gloss: "打破隔阂" },
      { phrase: "break it down", gloss: "拆开来讲" },
      { phrase: "breakdown (n.)", gloss: "故障；明细" }
    ],
    note: "带宾语时多是“拆解、分解”，不带宾语时多是“出故障、破裂、崩溃”。"
  }
];

export const SAMPLE_PROFILES: ModelProfile[] = [
  {
    id: "cloud-sample",
    name: "示例云端模型",
    provider: "openai",
    baseUrl: "https://api.example.com/v1",
    model: "sample-cloud-model",
    effort: "default",
    fast: false,
    connectionFile: "",
    keepAlive: "",
    context: 0,
    keyTarget: { provider: "openai", baseUrl: "https://api.example.com/v1" }
  },
  {
    id: "local-sample",
    name: "示例本地模型",
    provider: "ollama",
    baseUrl: "http://127.0.0.1:11434",
    model: "sample-local-model",
    effort: "none",
    fast: false,
    connectionFile: "",
    keepAlive: "",
    context: 0,
    keyTarget: null
  }
];

/** 虚构的型号，各种情况都有一个：正常的、固定版本、要停用的、生图的、没说明用途的。 */
export const SAMPLE_MODELS: Partial<Record<Provider, ModelInfo[]>> = {
  openai: [
    { id: "sample-cloud-model", text: true, created: 50 },
    { id: "sample-cloud-mini", text: true, created: 40 },
    { id: "sample-cloud-preview", created: 60 },
    { id: "sample-cloud-model-2026-10-01", text: true, created: 50 },
    { id: "sample-cloud-classic", text: true, created: 10, deprecated: true, retires: "2027-03-01" },
    { id: "sample-cloud-image", created: 45 }
  ],
  ollama: [{ id: "sample-local-model" }, { id: "sample-local-large" }, { id: "sample-embed" }]
};

export const SAMPLE_SETTINGS: Settings = {
  profiles: SAMPLE_PROFILES,
  activeProfileId: "cloud-sample",
  target: "auto",
  autoExplain: false,
  translateOnPaste: false,
  translateOnSummon: true,
  translateOnCapture: true,
  pasteOnSummon: true,
  hotkey: "Ctrl+Alt+X",
  layout: "wide",
  decision: { enabled: false, profileId: null },
  ocrHotkey: "Ctrl+Alt+Shift+X",
  ocrMergeLines: true,
  pictureView: false,
  redraw: { profileId: null, model: "" }
};

/** 模拟「先复制、再按快捷键」时剪贴板里的内容。 */
export const SAMPLE_CLIPBOARD = [
  { id: "paragraph", label: "一段英文", text: SAMPLE_PARAGRAPH.source },
  { id: "word", label: "单词 table", text: "table" },
  { id: "phrase", label: "短语 break down", text: "break down" }
];
