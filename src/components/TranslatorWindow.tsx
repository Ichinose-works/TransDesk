import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  ArrowLeft,
  Check,
  Columns2,
  Copy,
  Eraser,
  Languages,
  Rows2,
  ScanText,
  Settings as SettingsIcon,
  Square,
  X
} from "lucide-react";
import { guessMode, isAbort, quickMode, type Engine } from "../engine";
import type {
  Entry,
  ModeChoice,
  ModelProfile,
  OcrService,
  Range,
  Settings,
  SettingsServices,
  SpanExplanation,
  TargetLang,
  TranslateMeta
} from "../types";
import { EntryCard } from "./EntryCard";
import { ExplainCard, type ExplainView } from "./ExplainCard";
import { OcrPanel, type OcrTask } from "./OcrPanel";
import { SettingsPanel } from "./SettingsPanel";
import { SourceEditor } from "./SourceEditor";
import { TARGET_OPTIONS, profileLabel } from "./labels";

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
}

interface StartOptions {
  returnTo?: Snapshot | null;
  /** 这一次强制按哪种处理，不传就用界面上选的。 */
  choice?: ModeChoice;
  /** 从解释卡片跳来查词条：直接按词条，不算手动选的。 */
  jump?: boolean;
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
  /** 刚截好一张图。id 变了就是新的一张。problem 是没截成的原因。 */
  captured?: { id: number; problem: string | null } | null;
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
    captured,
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
  const [ocrTask, setOcrTask] = useState<OcrTask | null>(null);
  const [copied, setCopied] = useState(false);

  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const runCtrl = useRef<AbortController | null>(null);
  const explainCtrl = useRef<AbortController | null>(null);

  const model: ModelProfile | undefined =
    settings.profiles.find((profile) => profile.id === settings.activeProfileId) ?? settings.profiles[0];

  /** 决策模型借用的那个服务；没开、没选或没有密钥就是 null。 */
  const decider = useMemo(() => {
    if (!settings.decision.enabled || !engine.decide) return null;
    const profile = settings.profiles.find((item) => item.id === settings.decision.profileId);
    if (!profile || !profile.hasKey) return null;
    return profile.provider === "openai" || profile.provider === "google" ? profile : null;
  }, [engine, settings.decision, settings.profiles]);

  const abortAll = () => {
    runCtrl.current?.abort();
    explainCtrl.current?.abort();
  };

  useEffect(() => abortAll, []);

  const openOcr = (task: { from: "nowhere" } | { from: "capture"; problem: string | null } | { from: "files"; files: File[] }) => {
    setSettingsOpen(false);
    setOcrTask((prev) => ({ ...task, id: (prev?.id ?? 0) + 1 }));
  };

  const closeOcr = () => {
    setOcrTask(null);
    void ocr?.close();
  };

  const capturedId = captured?.id;
  useEffect(() => {
    if (captured) openOcr({ from: "capture", problem: captured.problem });
    // 只在截好新的一张时触发。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [capturedId]);

  // 图片粘贴或拖到窗口的任何地方都直接拿去认字。
  useEffect(() => {
    if (!ocr) return;
    const onPaste = (event: ClipboardEvent) => {
      const files = imageFiles(event.clipboardData);
      if (files.length === 0) return;
      event.preventDefault();
      event.stopPropagation();
      openOcr({ from: "files", files });
    };
    const holdsFiles = (event: DragEvent) => event.dataTransfer?.types.includes("Files") ?? false;
    // 不拦下来的话，网页会自己跳去打开那个文件。
    const onDragOver = (event: DragEvent) => {
      if (holdsFiles(event)) event.preventDefault();
    };
    const onDrop = (event: DragEvent) => {
      if (!holdsFiles(event)) return;
      event.preventDefault();
      const files = [...(event.dataTransfer?.files ?? [])];
      if (files.length > 0) openOcr({ from: "files", files });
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

  // 桌面版：窗口被叫到前面时，如果焦点不在任何控件上，就放进输入框，可以直接打字。
  const covered = settingsOpen || ocrTask !== null;
  useEffect(() => {
    if (!desktop || covered) return;
    const onFocus = () => {
      if (document.activeElement === document.body) inputRef.current?.focus();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [desktop, covered]);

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

  const start = async (raw: string, options: StartOptions = {}) => {
    abortAll();
    setStale(false);
    setExplain(null);
    setPending(null);
    setBack(options.returnTo ?? null);
    setCopied(false);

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

    const resolved = options.jump
      ? { mode: "entry" as Mode, verdict: { by: "jump" } as Verdict }
      : await resolveMode(raw, options.choice ?? choice, ctrl.signal);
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

    setRun({ kind: "translate", status: "streaming", output: "", model, verdict });
    engine
      .translate(
        { text: raw, target: settings.target, model },
        (chunk) => {
          if (ctrl.signal.aborted) return;
          setRun((prev) =>
            prev.kind === "translate" && prev.status === "streaming" ? { ...prev, output: prev.output + chunk } : prev
          );
        },
        ctrl.signal
      )
      .then((meta) => {
        if (ctrl.signal.aborted) return;
        setRun((prev) => (prev.kind === "translate" ? { ...prev, status: "done", meta, seconds: seconds(began) } : prev));
      })
      .catch(fail);
  };

  // 呼出事件在渲染之外到达，经 ref 拿到最新的状态和函数。
  const latest = useRef({ start, text, run, stale });
  latest.current = { start, text, run, stale };

  const incomingId = incoming?.id;
  useEffect(() => {
    if (!incoming) return;
    setSettingsOpen(false);
    if (ocrTask) closeOcr();
    inputRef.current?.focus();
    const now = latest.current;
    // 剪贴板里还是上次那段，而且结果还在，就不重复请求。
    if (incoming.text === now.text && now.run.kind !== "idle" && now.run.kind !== "failed" && !now.stale) return;
    setChoice("auto");
    setText(incoming.text);
    if (incoming.text.length > AUTO_RUN_LIMIT) {
      abortAll();
      setStale(false);
      setExplain(null);
      setPending(null);
      setBack(null);
      setRun({ kind: "idle", note: `带入的内容有 ${incoming.text.length} 个字，比较长。确认要翻译就按 Enter。` });
      return;
    }
    void now.start(incoming.text, { choice: "auto" });
    // 只在新的一次呼出时触发。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [incomingId]);

  const stop = () => {
    runCtrl.current?.abort();
    setRun((prev) => {
      if (prev.kind === "translate" && prev.status === "streaming") return { ...prev, status: "stopped" };
      if (prev.kind === "deciding" || (prev.kind === "entry" && prev.status === "loading")) return { kind: "idle" };
      return prev;
    });
  };

  const clear = () => {
    abortAll();
    setText("");
    setRun({ kind: "idle" });
    setStale(false);
    setExplain(null);
    setPending(null);
    setBack(null);
    setChoice("auto");
    inputRef.current?.focus();
  };

  const changeText = (value: string) => {
    setText(value);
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
    if (!settings.translateOnPaste) return;
    // 和呼出带入一样，太长的内容不直接发出去。
    if (value.length > AUTO_RUN_LIMIT) {
      abortAll();
      setStale(false);
      setExplain(null);
      setPending(null);
      setBack(null);
      setRun({ kind: "idle", note: `输入框里现在有 ${value.length} 个字，比较长。确认要翻译就按 Enter。` });
      return;
    }
    void start(value, { choice: "auto" });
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
    const snapshot: Snapshot = { text, run, explain };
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

  const copyOutput = async () => {
    if (run.kind !== "translate") return;
    try {
      await onCopy(run.output);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      setCopied(false);
    }
  };

  const empty = text.trim() === "";
  // 主按钮上写“查词”还是“翻译”：照这次实际会走的那条路。要问决策模型的那一段事先不知道，写“翻译”。
  let predicted: Mode | null = null;
  if (choice !== "auto") predicted = choice;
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
            <button
              type="button"
              className="icon-button"
              aria-label="图片转文字"
              title={`图片转文字（截图 ${settings.ocrHotkey}）`}
              onClick={() => openOcr({ from: "nowhere" })}
            >
              <ScanText size={16} aria-hidden="true" />
            </button>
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
        <label className="picker">
          <span>模型</span>
          {model ? (
            <select
              value={model.id}
              onChange={(event) => onSettingsChange({ ...settings, activeProfileId: event.target.value })}
            >
              {settings.profiles.map((profile) => (
                <option key={profile.id} value={profile.id}>
                  {profileLabel(profile)}
                </option>
              ))}
            </select>
          ) : (
            <button type="button" className="link-button" onClick={() => setSettingsOpen(true)}>
              去添加
            </button>
          )}
        </label>
      </div>

      <div className="win-body">
        <div className="pane source">
          <div className="editor-scroll">
            <SourceEditor
              value={text}
              placeholder="粘贴或输入文字，按 Enter 翻译。只输入一个词或短语，会给出词条。"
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
                <div className={`translation${stale ? " is-stale" : ""}`}>
                  {run.output === "" && run.status === "streaming" ? (
                    <span className="waiting">正在翻译…</span>
                  ) : (
                    withMark(run.output, targetFragment)
                  )}
                  {run.status === "streaming" && run.output !== "" && <span className="caret" aria-hidden="true" />}
                </div>
                {run.status === "stopped" && !stale && <p className="result-note">已停止，按 Enter 重新翻译。</p>}
                {run.status === "done" && run.meta?.truncated && !stale && (
                  <p className="result-note">模型输出到了长度上限，译文可能没有写完。</p>
                )}
                {stale && <p className="result-note">原文改过了，按 Enter 重新翻译。</p>}
                {decisionTrouble && run.status !== "streaming" && (
                  <p className="result-note">决策模型没答上来，这次按规则定的：{decisionTrouble}</p>
                )}
                {explainView && <ExplainCard view={explainView} onClose={closeExplain} onOpenEntry={openEntry} />}
                {!explainView && run.status === "done" && !stale && (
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
              <span className="foot-space" />
              {busy ? (
                <button type="button" className="ghost-button" onClick={stop}>
                  <Square size={13} aria-hidden="true" />
                  停止
                </button>
              ) : (
                run.kind === "translate" && (
                  <button type="button" className="ghost-button" disabled={run.output === ""} onClick={copyOutput}>
                    {copied ? <Check size={15} aria-hidden="true" /> : <Copy size={15} aria-hidden="true" />}
                    {copied ? "已复制" : "复制译文"}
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

      {ocr && ocrTask && (
        <OcrPanel
          ocr={ocr}
          task={ocrTask}
          settings={settings}
          onSettingsChange={onSettingsChange}
          onFiles={(files) => openOcr({ from: "files", files })}
          onCopy={onCopy}
          onTranslate={(recognized) => {
            closeOcr();
            setChoice("auto");
            setText(recognized);
            void start(recognized, { choice: "auto" });
          }}
          onClose={closeOcr}
        />
      )}

      {settingsOpen && (
        <SettingsPanel
          settings={settings}
          services={services}
          notice={notice}
          onChange={onSettingsChange}
          onClose={() => setSettingsOpen(false)}
        />
      )}
    </section>
  );
}
