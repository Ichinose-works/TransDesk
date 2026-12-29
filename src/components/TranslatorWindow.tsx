import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  ArrowLeft,
  Check,
  Columns2,
  Copy,
  Crop,
  Eraser,
  ImageUp,
  Languages,
  Rows2,
  Settings as SettingsIcon,
  Square,
  X
} from "lucide-react";
import { guessMode, isAbort, quickMode, type Engine } from "../engine";
import { areasOf, assemble, piecesOf, type Piece } from "../picture/pieces";
import type {
  Entry,
  ModeChoice,
  ModelProfile,
  OcrReading,
  OcrService,
  PictureService,
  Range,
  Settings,
  SettingsServices,
  SpanExplanation,
  TargetLang,
  TranslateMeta
} from "../types";
import { EntryCard } from "./EntryCard";
import { ExplainCard, type ExplainView } from "./ExplainCard";
import { ModelPicker } from "./ModelPicker";
import { PictureActions, PictureResult } from "./PictureResult";
import { SettingsPanel } from "./SettingsPanel";
import { SourceEditor } from "./SourceEditor";
import { SourceImageBar } from "./SourceImageBar";
import { useInpainter } from "./useInpainter";
import { usePicture, type RunPicture } from "./usePicture";
import { useSourceImage, type ReadOptions } from "./useSourceImage";
import { ModelLists } from "../models/modelLists";
import { REDRAW_MODELS, TARGET_OPTIONS, hasKey, lacksKey, profileLabel } from "./labels";

type Mode = "entry" | "translate";

/** 这次是怎么定成词条或整段的，显示在状态栏里。 */
type Verdict =
  | { by: "manual" }
  /** 从解释卡片点过来查完整词条。 */
  | { by: "jump" }
  /** note 是状态栏里的一句话；detail 是决策模型没答上来的原因，显示在结果下面。 */
  | { by: "rule"; note?: string; detail?: string }
  | { by: "model"; confidence: number; label: string };

type Run =
  | { kind: "idle"; note?: string }
  | { kind: "deciding" }
  | {
      kind: "translate";
      status: "streaming" | "done" | "stopped";
      output: string;
      model: ModelProfile;
      verdict: Verdict;
      meta?: TranslateMeta;
      seconds?: number;
      /** 原文来自图片时，每段译文该放回图上的哪里。 */
      picture?: RunPicture;
    }
  | {
      kind: "entry";
      status: "loading" | "done";
      term: string;
      model: ModelProfile;
      verdict: Verdict;
      entry?: Entry;
      seconds?: number;
    }
  | { kind: "failed"; mode: Mode; demo: boolean; message?: string };

type Explain =
  | { status: "loading"; range: Range }
  | { status: "done"; range: Range; data: SpanExplanation }
  | { status: "missing"; range: Range; demo: boolean; message?: string };

/** 从整段里跳去查词条之前的现场，用来返回。 */
interface Snapshot {
  text: string;
  run: Run;
  explain: Explain | null;
  /** 那一段是从哪张图上认的。 */
  image: ReadOptions | null;
}

interface StartOptions {
  returnTo?: Snapshot | null;
  /** 这一次强制按哪种处理，不传就用界面上选的。 */
  choice?: ModeChoice;
  /** 从解释卡片跳来查词条：直接按词条，不算手动选的。 */
  jump?: boolean;
  /** 原文是从哪次识字来的，null 是和图片无关。不传就看原文框上方现在那张图。 */
  reading?: OcrReading | null;
}

interface Props {
  engine: Engine;
  settings: Settings;
  onSettingsChange(next: Settings): void;
  services: SettingsServices;
  /** 快捷键呼出时带进来的文字。id 变了就是新的一次呼出。 */
  incoming: { id: number; text: string } | null;
  /** 本机识字，只有桌面版有。 */
  ocr?: OcrService;
  /** 从窗口外面来的图：刚截的，或者呼出时剪贴板里的。id 变了就是新的一次。 */
  picture?: IncomingPicture | null;
  /** 在图片上直接换文字，只有桌面版有。 */
  pictures?: PictureService;
  onHide(): void;
  /** 把译文写进剪贴板。 */
  onCopy(text: string): Promise<void>;
  /** 桌面版里标题栏可以拖动窗口。 */
  desktop?: boolean;
  /** 需要让作者看到的提示，比如快捷键注册不了。 */
  notice?: string | null;
  /** Demo 专用：原文里哪些位置有样例解释。 */
  hintsFor?: (text: string) => Range[];
  /** Demo 专用：这个错误是不是「没有样例」。 */
  isDemoGap?: (err: unknown) => boolean;
}

/** 图本身在后端。problem 是没截成的原因。 */
export type IncomingPicture = { id: number } & (
  | { from: "capture"; problem: string | null }
  | { from: "clipboard"; fingerprint: string }
);

/** 带入的内容超过这么多字就不直接翻译，等作者确认。 */
const AUTO_RUN_LIMIT = 8000;
/** 决策模型的把握低于这个数就不听它的，按规则来。 */
const DECISION_THRESHOLD = 0.6;

const MODE_OPTIONS: { value: ModeChoice; label: string; title: string }[] = [
  { value: "auto", label: "自动", title: "自动判断是词条还是整段" },
  { value: "entry", label: "词条", title: "当一个词或短语来查" },
  { value: "translate", label: "整段", title: "当一段话来翻译" }
];

function trimRange(text: string, range: Range): Range {
  let { start, end } = range;
  while (start < end && /\s/.test(text[start])) start += 1;
  while (end > start && /\s/.test(text[end - 1])) end -= 1;
  return { start, end };
}

function withMark(text: string, fragment: string | undefined): ReactNode {
  if (!fragment) return text;
  const at = text.indexOf(fragment);
  if (at < 0) return text;
  return (
    <>
      {text.slice(0, at)}
      <mark>{fragment}</mark>
      {text.slice(at + fragment.length)}
    </>
  );
}

function errorMessage(err: unknown): string | undefined {
  if (typeof err === "string") return err;
  if (err instanceof Error && err.message) return err.message;
  return undefined;
}

function verdictText(verdict: Verdict, mode: Mode): string {
  const name = mode === "entry" ? "词条" : "整段";
  if (verdict.by === "manual") return `手动选的${name}`;
  if (verdict.by === "jump") return "从解释里查的词条";
  if (verdict.by === "model") {
    return `${verdict.label} 判为${name}，把握 ${Math.round(verdict.confidence * 100)}%`;
  }
  return verdict.note ? `${verdict.note}，按规则当${name}` : `按规则当${name}`;
}

/** 剪贴板或拖动里带的图片文件。复制表格时文字和图片会一起给，那时按文字粘贴。 */
function imageFiles(data: DataTransfer | null): File[] {
  if (!data || data.types.includes("text/plain")) return [];
  return [...data.files];
}

const seconds = (from: number) => Math.round((performance.now() - from) / 100) / 10;

export function TranslatorWindow(props: Props) {
  const {
    engine,
    settings,
    onSettingsChange,
    services,
    incoming,
    ocr,
    picture,
    pictures,
    onHide,
    onCopy,
    desktop,
    notice,
    hintsFor,
    isDemoGap
  } = props;

  const [text, setText] = useState("");
  const [run, setRun] = useState<Run>({ kind: "idle" });
  const [stale, setStale] = useState(false);
  const [explain, setExplain] = useState<Explain | null>(null);
  const [pending, setPending] = useState<Range | null>(null);
  const [back, setBack] = useState<Snapshot | null>(null);
  const [choice, setChoice] = useState<ModeChoice>("auto");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [copied, setCopied] = useState<"source" | "output" | null>(null);
  // Demo 说好了刷新就没，列表也只放内存里。
  const [lists] = useState(() => new ModelLists(services, () => (services.demo ? null : window.localStorage)));

  // 关掉设置后，存密钥的结果仍可能回来。只改最新设置里的绑定，别覆盖刚选的型号。
  const latestSettings = useRef(settings);
  latestSettings.current = settings;
  const editSettings = (change: (current: Settings) => Settings) => {
    latestSettings.current = change(latestSettings.current);
    onSettingsChange(latestSettings.current);
  };

  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const runCtrl = useRef<AbortController | null>(null);
  const explainCtrl = useRef<AbortController | null>(null);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [comparing, setComparing] = useState(false);
  const inpainter = useInpainter(pictures);

  const model: ModelProfile | undefined =
    settings.profiles.find((profile) => profile.id === settings.activeProfileId) ?? settings.profiles[0];

  // 先看一眼存着的列表，当前型号要是不在里面，不用点开也能看到提醒。改设置的时候不看，等关掉再说。
  useEffect(() => {
    if (model && !settingsOpen && !lacksKey(model)) void lists.restore(model);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lists, model?.id, settingsOpen]);

  /** 换服务和型号。只管之后的请求，正在进行的那次用的还是它开始时的模型。 */
  const pickModel = (profileId: string, name: string) => {
    onSettingsChange({
      ...settings,
      activeProfileId: profileId,
      profiles: settings.profiles.map((profile) => (profile.id === profileId ? { ...profile, model: name } : profile))
    });
    // 接着按 Enter 就能翻译。
    inputRef.current?.focus();
  };

  /** 决策模型借用的那个服务；没开、没选或没有密钥就是 null。 */
  const decider = useMemo(() => {
    if (!settings.decision.enabled || !engine.decide) return null;
    const profile = settings.profiles.find((item) => item.id === settings.decision.profileId);
    if (!profile || !hasKey(profile)) return null;
    return profile.provider === "openai" || profile.provider === "google" ? profile : null;
  }, [engine, settings.decision, settings.profiles]);

  const abortAll = () => {
    runCtrl.current?.abort();
    explainCtrl.current?.abort();
  };

  useEffect(() => abortAll, []);

  // 桌面版：窗口被叫到前面时，如果焦点不在任何控件上，就放进输入框，可以直接打字。
  useEffect(() => {
    if (!desktop || settingsOpen) return;
    const onFocus = () => {
      if (document.activeElement === document.body) inputRef.current?.focus();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [desktop, settingsOpen]);

  /** 定下这次按词条还是整段处理。规则拿不准、又开了决策模型时才去问它。 */
  const resolveMode = async (
    raw: string,
    picked: ModeChoice,
    signal: AbortSignal
  ): Promise<{ mode: Mode; verdict: Verdict } | null> => {
    if (picked !== "auto") return { mode: picked, verdict: { by: "manual" } };
    const quick = quickMode(raw);
    if (quick !== "unsure") return { mode: quick, verdict: { by: "rule" } };
    if (!decider || !engine.decide) return { mode: guessMode(raw), verdict: { by: "rule" } };

    setRun({ kind: "deciding" });
    try {
      const decision = await engine.decide({ text: raw.trim(), model: decider }, signal);
      if (signal.aborted) return null;
      if (decision.confidence >= DECISION_THRESHOLD) {
        return {
          mode: decision.choice,
          verdict: { by: "model", confidence: decision.confidence, label: decision.label }
        };
      }
      const percent = Math.round(decision.confidence * 100);
      return { mode: guessMode(raw), verdict: { by: "rule", note: `${decision.label} 拿不准（把握 ${percent}%）` } };
    } catch (err) {
      if (isAbort(err) || signal.aborted) return null;
      return {
        mode: guessMode(raw),
        verdict: { by: "rule", note: "决策模型没答上来", detail: errorMessage(err) ?? "没有说明原因" }
      };
    }
  };

  const cut = (raw: string, reading: OcrReading | null | undefined) =>
    engine.translatePieces && reading ? piecesOf(raw, reading, settings.ocrMergeLines) : null;
  /** 图上不止一处文字，或者就是要看译图，自动模式下都不当查词。 */
  const isPicture = (pieces: Piece[] | null) => pieces !== null && (pieces.length > 1 || settings.pictureView);

  const start = async (raw: string, options: StartOptions = {}) => {
    // 从词条里另起了一次，不再回到图上的那段。
    if (imageAway && !options.returnTo) source.drop();
    abortAll();
    setStale(false);
    setExplain(null);
    setPending(null);
    setBack(options.returnTo ?? null);
    setCopied(null);

    if (!raw.trim()) {
      setRun({ kind: "idle" });
      return;
    }
    if (!model) {
      setRun({ kind: "failed", mode: "translate", demo: false, message: "还没有模型服务，先到设置里添加一个。" });
      return;
    }

    const ctrl = new AbortController();
    runCtrl.current = ctrl;
    const began = performance.now();

    const picked = options.choice ?? choice;
    const reading =
      options.reading !== undefined ? options.reading : !imageAway && image?.status === "done" ? image.reading : null;
    const pieces = options.jump ? null : cut(raw, reading);

    const resolved = options.jump
      ? { mode: "entry" as Mode, verdict: { by: "jump" } as Verdict }
      : picked === "auto" && isPicture(pieces)
        ? { mode: "translate" as Mode, verdict: { by: "rule" } as Verdict }
        : await resolveMode(raw, picked, ctrl.signal);
    if (!resolved || ctrl.signal.aborted) return;
    const { mode, verdict } = resolved;

    const fail = (err: unknown) => {
      if (isAbort(err) || ctrl.signal.aborted) return;
      const demo = isDemoGap?.(err) ?? false;
      setRun({ kind: "failed", mode, demo, message: demo ? undefined : errorMessage(err) });
    };

    if (mode === "entry") {
      const term = raw.trim();
      setRun({ kind: "entry", status: "loading", term, model, verdict });
      engine
        .lookup({ term, target: settings.target, model }, ctrl.signal)
        .then((entry) => {
          if (ctrl.signal.aborted) return;
          setRun({ kind: "entry", status: "done", term, model, verdict, entry, seconds: seconds(began) });
        })
        .catch(fail);
      return;
    }

    const { target } = settings;
    setRun({ kind: "translate", status: "streaming", output: "", model, verdict });
    const update = (change: (output: string) => string, placed?: RunPicture) => {
      if (ctrl.signal.aborted) return;
      setRun((prev) =>
        prev.kind === "translate" && prev.status === "streaming"
          ? { ...prev, output: change(prev.output), picture: placed }
          : prev
      );
    };
    const translateWhole = () =>
      engine.translate({ text: raw, target, model }, (chunk) => update((output) => output + chunk), ctrl.signal);

    /** 图上的文字一段一段地翻，译文既拼成整段，也记着各自的位置。 */
    const translatePicture = async (): Promise<TranslateMeta> => {
      if (!engine.translatePieces || !reading || !pieces) return translateWhole();
      const areas = areasOf(reading, settings.ocrMergeLines);
      const place = (outputs: (string | undefined)[], shown = outputs) =>
        update(() => assemble(raw, pieces, shown), { areas, pieces, outputs });
      const sources = pieces.map((piece) => piece.source);
      place(sources.map(() => undefined));
      const { outputs, truncated } = await engine.translatePieces({ pieces: sources, target, model }, place, ctrl.signal);
      if (outputs.every((output) => output === undefined)) {
        // 模型没听懂要分段，译文放不回图上，至少把文字翻出来。
        update(() => "");
        return { ...(await translateWhole()), unplaced: true };
      }
      place(outputs, outputs.map((output, index) => output ?? sources[index]));
      return { truncated, missing: outputs.filter((output, index) => output === undefined && sources[index] !== "").length };
    };

    (pieces ? translatePicture() : translateWhole())
      .then((meta) => {
        if (ctrl.signal.aborted) return;
        setRun((prev) => (prev.kind === "translate" ? { ...prev, status: "done", meta, seconds: seconds(began) } : prev));
      })
      .catch(fail);
  };

  // 呼出事件在渲染之外到达，经 ref 拿到最新的状态和函数。
  const latest = useRef({ start, text, run, stale });
  latest.current = { start, text, run, stale };

  /** 停下手上的，右边清空，等着按 Enter。 */
  const rest = (note?: string) => {
    abortAll();
    setStale(false);
    setExplain(null);
    setPending(null);
    setBack(null);
    setRun({ kind: "idle", note });
  };

  /** 原文框换成带进来的内容，再看要不要直接翻译。reading 是从图上认出来的，不是就传 null。 */
  const bringIn = (value: string, translate: boolean, reading: OcrReading | null = null) => {
    setChoice("auto");
    setText(value);
    if (!translate) rest();
    else if (value.length > AUTO_RUN_LIMIT) {
      rest(`带入的内容有 ${value.length} 个字，比较长。确认要翻译就按 Enter。`);
    } else void latest.current.start(value, { choice: "auto", reading });
  };

  const source = useSourceImage(ocr, (reading, options) => {
    bringIn(settings.ocrMergeLines ? reading.paragraphs : reading.lines, options.translate, reading);
    inputRef.current?.focus();
  });
  const { image } = source;
  /** 正在看词条，图是之前那一段的。词条开着时新来的图不算。 */
  const imageAway = back !== null && image !== null && image.options === back.image;

  /** 粘贴、拖入或打开的图片。 */
  const openImages = (files: File[]) => {
    if (!ocr || files.length === 0) return;
    setSettingsOpen(false);
    void source.read(() => ocr.open(files[0]), {
      translate: settings.translateOnPaste,
      note: files.length > 1 ? `一次认一张，先认了“${files[0].name}”。` : undefined
    });
  };

  const incomingId = incoming?.id;
  useEffect(() => {
    if (!incoming) return;
    setSettingsOpen(false);
    inputRef.current?.focus();
    const now = latest.current;
    // 剪贴板里还是上次那段，而且结果还在，就不重复请求。
    if (incoming.text === now.text && now.run.kind !== "idle" && now.run.kind !== "failed" && !now.stale) return;
    source.drop();
    bringIn(incoming.text, settings.translateOnSummon);
    // 只在新的一次呼出时触发。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [incomingId]);

  const pictureId = picture?.id;
  useEffect(() => {
    if (!ocr || !picture) return;
    setSettingsOpen(false);
    if (picture.from === "clipboard") {
      const { fingerprint } = picture;
      // 剪贴板里还是上次那张，就不重来。
      if (image?.options.fingerprint === fingerprint) return;
      void source.read(ocr.openClipboard, { translate: settings.translateOnSummon, fingerprint });
      return;
    }
    const { problem } = picture;
    void source.read(problem === null ? null : () => Promise.reject(problem), {
      translate: settings.translateOnCapture
    });
    // 只在来了新的一张时触发。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pictureId]);

  // 图片粘贴或拖到窗口的任何地方都算。
  const openLatest = useRef(openImages);
  openLatest.current = openImages;
  useEffect(() => {
    if (!ocr) return;
    const onPaste = (event: ClipboardEvent) => {
      const files = imageFiles(event.clipboardData);
      if (files.length === 0) return;
      event.preventDefault();
      event.stopPropagation();
      openLatest.current(files);
    };
    const holdsFiles = (event: DragEvent) => event.dataTransfer?.types.includes("Files") ?? false;
    // 不拦下来的话，网页会自己跳去打开那个文件。
    const onDragOver = (event: DragEvent) => {
      if (holdsFiles(event)) event.preventDefault();
    };
    const onDrop = (event: DragEvent) => {
      if (!holdsFiles(event)) return;
      event.preventDefault();
      openLatest.current([...(event.dataTransfer?.files ?? [])]);
    };
    document.addEventListener("paste", onPaste, true);
    document.addEventListener("dragover", onDragOver);
    document.addEventListener("drop", onDrop);
    return () => {
      document.removeEventListener("paste", onPaste, true);
      document.removeEventListener("dragover", onDragOver);
      document.removeEventListener("drop", onDrop);
    };
  }, [ocr]);

  /** 换一种换行。改过的字留在原来那一份里。 */
  const rewrap = (merged: boolean) => {
    if (!image?.reading) return;
    const reading = { ...image.reading, [merged ? "lines" : "paragraphs"]: text };
    source.keep(reading);
    onSettingsChange({ ...settings, ocrMergeLines: merged });
    changeText(merged ? reading.paragraphs : reading.lines);
  };

  const stop = () => {
    runCtrl.current?.abort();
    setRun((prev) => {
      if (prev.kind === "translate" && prev.status === "streaming") return { ...prev, status: "stopped" };
      if (prev.kind === "deciding" || (prev.kind === "entry" && prev.status === "loading")) return { kind: "idle" };
      return prev;
    });
  };

  const clear = () => {
    rest();
    setText("");
    source.drop();
    setChoice("auto");
    inputRef.current?.focus();
  };

  const changeText = (value: string) => {
    setText(value);
    if (value.trim() === "") source.drop();
    explainCtrl.current?.abort();
    setExplain(null);
    setPending(null);
    if (run.kind === "idle") {
      if (run.note) setRun({ kind: "idle" });
      return;
    }
    if (value.trim() === "") {
      runCtrl.current?.abort();
      setRun({ kind: "idle" });
      setStale(false);
      setBack(null);
      return;
    }
    if (run.kind === "deciding" || (run.kind === "entry" && run.status === "loading")) {
      stop();
      return;
    }
    if (run.kind === "translate" && run.status === "streaming") stop();
    setStale(true);
  };

  const handlePaste = (value: string) => {
    // 粘贴进来的多半是新内容，手动选的类型不沿用。
    setChoice("auto");
    source.drop();
    if (settings.translateOnPaste) bringIn(value, true);
  };

  /** 手动改这次按词条还是整段。已经有结果而且类型不一样，就照新的重来一遍。 */
  const pickChoice = (next: ModeChoice) => {
    setChoice(next);
    if (next === "auto" || !text.trim()) return;
    const current = run.kind === "translate" || run.kind === "entry" ? run.kind : run.kind === "failed" ? run.mode : null;
    if (current === null && run.kind !== "deciding") return;
    if (current === next && !stale) return;
    void start(text, { choice: next, returnTo: back });
  };

  const requestExplain = (range: Range) => {
    if (run.kind !== "translate" || !model) return;
    explainCtrl.current?.abort();
    const ctrl = new AbortController();
    explainCtrl.current = ctrl;
    setPending(null);
    setExplain({ status: "loading", range });
    engine
      .explain({ text, start: range.start, end: range.end, translation: run.output, model: run.model }, ctrl.signal)
      .then((data) => {
        if (!ctrl.signal.aborted) setExplain({ status: "done", range, data });
      })
      .catch((err: unknown) => {
        if (isAbort(err) || ctrl.signal.aborted) return;
        const demo = isDemoGap?.(err) ?? false;
        setExplain({ status: "missing", range, demo, message: demo ? undefined : errorMessage(err) });
      });
  };

  const handleSelect = (selected: Range | null) => {
    if (!selected) {
      setPending(null);
      return;
    }
    const range = trimRange(text, selected);
    if (range.start >= range.end) {
      setPending(null);
      return;
    }
    // 整段译文出来以后，划选才算「问这一小段的意思」。
    if (run.kind !== "translate" || run.status === "streaming" || stale) return;
    const whole = trimRange(text, { start: 0, end: text.length });
    if (range.start <= whole.start && range.end >= whole.end) return;
    if (explain && explain.range.start === range.start && explain.range.end === range.end) return;
    if (settings.autoExplain) requestExplain(range);
    else setPending(range);
  };

  const closeExplain = () => {
    explainCtrl.current?.abort();
    setExplain(null);
    setPending(null);
  };

  const openEntry = (term: string) => {
    const snapshot: Snapshot = { text, run, explain, image: image?.options ?? null };
    setText(term);
    void start(term, { returnTo: snapshot, jump: true });
  };

  const goBack = () => {
    if (!back) return;
    abortAll();
    setText(back.text);
    setRun(back.run);
    setExplain(back.explain);
    setPending(null);
    setStale(false);
    setBack(null);
  };

  const copy = async (which: "source" | "output", value: string) => {
    try {
      await onCopy(value);
      setCopied(which);
      window.setTimeout(() => setCopied(null), 1500);
    } catch {
      setCopied(null);
    }
  };

  const empty = text.trim() === "";
  const reading = imageAway ? null : image?.reading;
  // 主按钮上写“查词”还是“翻译”：照这次实际会走的那条路。要问决策模型的那一段事先不知道，写“翻译”。
  let predicted: Mode | null = null;
  if (choice !== "auto") predicted = choice;
  else if (isPicture(cut(text, reading))) predicted = "translate";
  else if (!empty) {
    const quick = quickMode(text);
    if (quick !== "unsure") predicted = quick;
    else if (!decider) predicted = guessMode(text);
  }
  const looksLikeEntry = predicted === "entry";
  const busy =
    run.kind === "deciding" ||
    (run.kind === "translate" && run.status === "streaming") ||
    (run.kind === "entry" && run.status === "loading");
  const settled = run.kind === "translate" && run.status !== "streaming" && !stale;
  const hints = useMemo(
    () => (settled && hintsFor ? hintsFor(text) : []),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [settled, text]
  );
  const activeRange = explain?.range ?? pending;

  let explainView: ExplainView | null = null;
  if (explain) {
    const selected = text.slice(explain.range.start, explain.range.end);
    if (explain.status === "done") explainView = { status: "done", data: explain.data };
    else if (explain.status === "loading") explainView = { status: "loading", selected };
    else explainView = { status: "missing", selected, demo: explain.demo, message: explain.message };
  }
  const targetFragment = explain?.status === "done" ? explain.data.target : undefined;

  const verdict = run.kind === "translate" || run.kind === "entry" ? run.verdict : null;
  const decisionTrouble = verdict?.by === "rule" ? verdict.detail : undefined;

  const usedModel = run.kind === "translate" || run.kind === "entry" ? run.model : model;
  let statusText = "就绪";
  if (run.kind === "deciding") {
    statusText = "正在问决策模型…";
  } else if (run.kind === "translate") {
    const how = verdictText(run.verdict, "translate");
    if (run.status === "streaming") statusText = `${how} · 正在翻译…`;
    else if (run.status === "stopped") statusText = `${how} · 已停止`;
    else {
      const detected = run.meta?.detected ? `检测到${run.meta.detected} · ` : "";
      statusText = `${how} · ${detected}${run.seconds} 秒`;
    }
  } else if (run.kind === "entry") {
    const how = verdictText(run.verdict, "entry");
    statusText = run.status === "loading" ? `${how} · 正在查…` : `${how} · ${run.seconds} 秒`;
  } else if (run.kind === "failed") {
    statusText = "没有结果";
  }

  // 图还在，而且就是这次翻译的那张，译文才放得上去。
  const placed = run.kind === "translate" ? run.picture : undefined;
  const onPicture =
    pictures && placed && reading && [reading.lineAreas, reading.paragraphAreas].includes(placed.areas) ? placed : null;
  const pictureShown = onPicture !== null && settings.pictureView;
  const translated = run.kind === "translate" && run.status !== "streaming";
  const view = usePicture(pictures, image?.reading ?? null, onPicture, pictureShown, translated, inpainter);
  const redrawProfile = settings.profiles.find((profile) => profile.id === settings.redraw.profileId);
  const redrawer =
    redrawProfile && REDRAW_MODELS[redrawProfile.provider] && settings.redraw.model.trim() && hasKey(redrawProfile)
      ? { ...redrawProfile, model: settings.redraw.model.trim(), fast: false }
      : null;

  const wide = settings.layout === "wide";
  const dragRegion = desktop ? { "data-tauri-drag-region": true } : {};

  return (
    <section className="win" aria-label="TransDesk 主窗口">
      <header className="win-titlebar" {...dragRegion}>
        <span className="win-name" {...dragRegion}>
          <Languages size={16} aria-hidden="true" />
          TransDesk
        </span>
        <div className="win-actions">
          {ocr && (
            <>
              <button
                type="button"
                className="icon-button"
                aria-label="截图翻译"
                title={`截图翻译（${settings.ocrHotkey}）`}
                onClick={() => void ocr.capture()}
              >
                <Crop size={16} aria-hidden="true" />
              </button>
              <button
                type="button"
                className="icon-button"
                aria-label="打开图片"
                title="打开图片，认出上面的字"
                onClick={() => fileRef.current?.click()}
              >
                <ImageUp size={16} aria-hidden="true" />
              </button>
              <input
                ref={fileRef}
                type="file"
                accept="image/*"
                hidden
                onChange={(event) => {
                  const files = [...(event.target.files ?? [])];
                  // 清掉，下次选同一个文件也会触发。
                  event.target.value = "";
                  openImages(files);
                }}
              />
            </>
          )}
          <button
            type="button"
            className="icon-button"
            aria-label={wide ? "改成上下叠放" : "改成左右两栏"}
            title={wide ? "改成上下叠放" : "改成左右两栏"}
            onClick={() => onSettingsChange({ ...settings, layout: wide ? "compact" : "wide" })}
          >
            {wide ? <Rows2 size={16} aria-hidden="true" /> : <Columns2 size={16} aria-hidden="true" />}
          </button>
          <button
            type="button"
            className="icon-button"
            aria-label="设置"
            title="设置"
            onClick={() => setSettingsOpen(true)}
          >
            <SettingsIcon size={16} aria-hidden="true" />
          </button>
          <button type="button" className="icon-button" aria-label="收到托盘" title="收到托盘" onClick={onHide}>
            <X size={16} aria-hidden="true" />
          </button>
        </div>
      </header>

      {notice && <p className="win-notice">{notice}</p>}

      <div className="win-toolbar">
        <label className="picker">
          <span>译成</span>
          <select
            value={settings.target}
            onChange={(event) => onSettingsChange({ ...settings, target: event.target.value as TargetLang })}
          >
            {TARGET_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.short}
              </option>
            ))}
          </select>
        </label>
        <div className="picker">
          <span>模型</span>
          {model ? (
            <ModelPicker
              profiles={settings.profiles}
              current={model}
              lists={lists}
              scopeNote="从下一次翻译或查词开始用，会一直记着。"
              onPick={pickModel}
              onManage={() => setSettingsOpen(true)}
            />
          ) : (
            <button type="button" className="link-button" onClick={() => setSettingsOpen(true)}>
              去添加
            </button>
          )}
        </div>
      </div>

      <div className="win-body">
        <div className="pane source">
          {/* 去看词条时先收起来，回到那一段再出现。 */}
          {image && !imageAway && (
            <SourceImageBar
              image={image}
              merged={settings.ocrMergeLines}
              onRewrap={rewrap}
              onRotate={source.rotate}
              onDrop={source.drop}
            />
          )}
          <div className={`editor-scroll${image?.status === "reading" ? " is-stale" : ""}`}>
            <SourceEditor
              value={text}
              placeholder={
                "粘贴或输入文字，按 Enter 翻译。只输入一个词或短语，会给出词条。" +
                (ocr ? "图片也可以直接粘贴或拖进来。" : "")
              }
              inputRef={inputRef}
              active={activeRange}
              hints={hints}
              onChange={changeText}
              onSubmit={() => void start(text)}
              onPasted={handlePaste}
              onSelectRange={handleSelect}
            />
          </div>
          <div className="pane-foot">
            <div className="segmented small mode-switch" role="group" aria-label="按词条还是整段处理">
              {MODE_OPTIONS.map((option) => (
                <button
                  key={option.value}
                  type="button"
                  className={choice === option.value ? "on" : undefined}
                  aria-pressed={choice === option.value}
                  title={option.title}
                  onClick={() => pickChoice(option.value)}
                >
                  {option.label}
                </button>
              ))}
            </div>
            <span className="foot-space" />
            {pending && (
              <button type="button" className="ghost-button" onClick={() => requestExplain(pending)}>
                解释选中部分
              </button>
            )}
            {!empty && (
              <button
                type="button"
                className="icon-button"
                aria-label="复制原文"
                title={copied === "source" ? "已复制" : "复制原文"}
                onClick={() => void copy("source", text)}
              >
                {copied === "source" ? <Check size={16} aria-hidden="true" /> : <Copy size={16} aria-hidden="true" />}
              </button>
            )}
            {text !== "" && (
              <button type="button" className="icon-button" aria-label="清空" title="清空" onClick={clear}>
                <Eraser size={16} aria-hidden="true" />
              </button>
            )}
            <button type="button" className="primary-button" disabled={empty} onClick={() => void start(text)}>
              {looksLikeEntry ? "查词" : "翻译"}
              <kbd>Enter</kbd>
            </button>
          </div>
        </div>

        <div className="pane result">
          <div className="result-scroll">
            {run.kind === "idle" && (
              <div className="result-empty">
                {run.note ? (
                  <p>{run.note}</p>
                ) : (
                  <>
                    <p>译文和词条显示在这里。</p>
                    <p>整段译文出来以后，在原文里划选一小段，可以看它在这句话里的意思。</p>
                  </>
                )}
              </div>
            )}

            {run.kind === "deciding" && <p className="waiting">正在问决策模型这是词条还是整段…</p>}

            {run.kind === "translate" && (
              <>
                {pictureShown && onPicture ? (
                  <PictureResult
                    view={view}
                    picture={onPicture}
                    inpainter={inpainter}
                    canvas={canvasRef}
                    comparing={comparing}
                    stale={stale}
                  />
                ) : (
                  <div className={`translation${stale ? " is-stale" : ""}`}>
                    {run.output === "" && run.status === "streaming" ? (
                      <span className="waiting">正在翻译…</span>
                    ) : (
                      withMark(run.output, targetFragment)
                    )}
                    {run.status === "streaming" && run.output !== "" && <span className="caret" aria-hidden="true" />}
                  </div>
                )}
                {run.status === "stopped" && !stale && <p className="result-note">已停止，按 Enter 重新翻译。</p>}
                {run.status === "done" && run.meta?.truncated && !stale && (
                  <p className="result-note">模型输出到了长度上限，译文可能没有写完。</p>
                )}
                {run.status === "done" && !!run.meta?.missing && !stale && (
                  <p className="result-note">有 {run.meta.missing} 处没有译出来，留着原文。</p>
                )}
                {run.status === "done" && run.meta?.unplaced && settings.pictureView && !stale && (
                  <p className="result-note">这个模型没有照要求分段回答，译文放不回图上。换一个模型再试。</p>
                )}
                {run.status === "done" && pictures && reading && !run.picture && !run.meta?.unplaced && settings.pictureView && !stale && (
                  <p className="result-note">原文的行数和图上对不上了，译文只能显示成文字。</p>
                )}
                {stale && <p className="result-note">原文改过了，按 Enter 重新翻译。</p>}
                {decisionTrouble && run.status !== "streaming" && (
                  <p className="result-note">决策模型没答上来，这次按规则定的：{decisionTrouble}</p>
                )}
                {explainView && <ExplainCard view={explainView} onClose={closeExplain} onOpenEntry={openEntry} />}
                {!explainView && !pictureShown && run.status === "done" && !stale && (
                  <p className="result-tip">
                    {settings.autoExplain
                      ? "在原文里划选一小段，看它在这句话里的意思。"
                      : "在原文里划选一小段，再点“解释选中部分”，看它在这句话里的意思。"}
                  </p>
                )}
              </>
            )}

            {run.kind === "entry" && run.status === "loading" && (
              <>
                {back && (
                  <button type="button" className="link-button entry-back" onClick={goBack}>
                    <ArrowLeft size={14} aria-hidden="true" />
                    回到刚才那一段
                  </button>
                )}
                <p className="waiting">正在查 {run.term}…</p>
              </>
            )}
            {run.kind === "entry" && run.entry && (
              <div className={stale ? "is-stale" : undefined}>
                <EntryCard entry={run.entry} onBack={back ? goBack : undefined} />
                {stale && <p className="result-note">输入改过了，按 Enter 重新查。</p>}
                {decisionTrouble && <p className="result-note">决策模型没答上来，这次按规则定的：{decisionTrouble}</p>}
              </div>
            )}

            {run.kind === "failed" && (
              <div className="result-empty">
                {back && (
                  <button type="button" className="link-button" onClick={goBack}>
                    <ArrowLeft size={14} aria-hidden="true" />
                    回到刚才那一段
                  </button>
                )}
                {run.demo ? (
                  <>
                    <p>Demo 没有接模型，只认识上面三种样例内容。</p>
                    <p>
                      这段输入会按“{run.mode === "entry" ? "词条" : "整段翻译"}”处理，接上模型后这里就是结果。
                    </p>
                  </>
                ) : (
                  <>
                    <p>这次没有拿到结果。</p>
                    {run.message && <p className="result-error">{run.message}</p>}
                  </>
                )}
              </div>
            )}
          </div>

          {(run.kind === "translate" || busy) && (
            <div className="pane-foot">
              {onPicture && (
                <div className="segmented small" role="group" aria-label="译文显示成文字还是图片">
                  {[false, true].map((asPicture) => (
                    <button
                      key={String(asPicture)}
                      type="button"
                      className={settings.pictureView === asPicture ? "on" : undefined}
                      aria-pressed={settings.pictureView === asPicture}
                      title={asPicture ? "在图上直接换成译文" : "只看译文"}
                      onClick={() => onSettingsChange({ ...settings, pictureView: asPicture })}
                    >
                      {asPicture ? "图片" : "文字"}
                    </button>
                  ))}
                </div>
              )}
              <span className="foot-space" />
              {busy ? (
                <button type="button" className="ghost-button" onClick={stop}>
                  <Square size={13} aria-hidden="true" />
                  停止
                </button>
              ) : pictureShown && pictures ? (
                <PictureActions
                  view={view}
                  service={pictures}
                  canvas={canvasRef}
                  redrawer={redrawer}
                  finished={translated && !stale}
                  onCompare={setComparing}
                />
              ) : (
                run.kind === "translate" && (
                  <button type="button" className="ghost-button" disabled={run.output === ""} onClick={() => void copy("output", run.output)}>
                    {copied === "output" ? <Check size={15} aria-hidden="true" /> : <Copy size={15} aria-hidden="true" />}
                    {copied === "output" ? "已复制" : "复制译文"}
                  </button>
                )
              )}
            </div>
          )}
        </div>
      </div>

      <footer className="win-status">
        <span className="status-model">{usedModel ? profileLabel(usedModel) : "没有模型服务"}</span>
        <span className="status-text">{statusText}</span>
      </footer>

      {settingsOpen && (
        <SettingsPanel
          settings={settings}
          services={services}
          lists={lists}
          inpainter={pictures && inpainter}
          notice={notice}
          onChange={editSettings}
          onClose={() => setSettingsOpen(false)}
        />
      )}
    </section>
  );
}
