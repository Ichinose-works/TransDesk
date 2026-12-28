import { useEffect, useRef, useState } from "react";
import { Check, Copy, Crop, ImageUp, RotateCw, ScanText, Square, X } from "lucide-react";
import { isAbort } from "../engine";
import type { OcrReading, OcrService, Settings } from "../types";

/** 要认的图从哪来。id 变了就是新的一张。 */
export type OcrTask = { id: number } & (
  | { from: "nowhere" }
  /** 刚截好，图已经在后端。problem 是没截成的原因。 */
  | { from: "capture"; problem: string | null }
  /** 粘贴、拖进来或打开的文件。 */
  | { from: "files"; files: File[] }
);

type State =
  | { status: "empty" }
  | { status: "reading" }
  /** found 是图上有没有认出字。认出来以后被人删空了，不算没认出。 */
  | { status: "done"; seconds: number; found: boolean }
  | { status: "failed"; message: string };

interface Props {
  ocr: OcrService;
  task: OcrTask;
  settings: Settings;
  onSettingsChange(next: Settings): void;
  onFiles(files: File[]): void;
  onCopy(text: string): Promise<void>;
  onTranslate(text: string): void;
  onClose(): void;
}

function reason(err: unknown): string {
  if (typeof err === "string") return err;
  return err instanceof Error ? err.message : "未知原因";
}

/** 图片转文字：左边是图，右边是认出来的字，可以改、复制，或者拿去翻译。 */
export function OcrPanel(props: Props) {
  const { ocr, task, settings, onSettingsChange, onFiles, onCopy, onTranslate, onClose } = props;
  const [state, setState] = useState<State>({ status: "empty" });
  const [preview, setPreview] = useState<string | null>(null);
  /** 两种换行各留一份，来回切换时改过的字都还在。 */
  const [draft, setDraft] = useState<OcrReading>({ lines: "", paragraphs: "" });
  const [note, setNote] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const ctrl = useRef<AbortController | null>(null);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const translateRef = useRef<HTMLButtonElement | null>(null);

  const shape = settings.ocrMergeLines ? "paragraphs" : "lines";
  const text = draft[shape];

  /** 先用 prepare 把图准备好，再取预览和文字。新的一次会让上一次作废。 */
  const read = async (prepare?: () => Promise<void>) => {
    ctrl.current?.abort();
    const current = new AbortController();
    ctrl.current = current;
    const began = performance.now();
    setState({ status: "reading" });
    setPreview(null);
    setDraft({ lines: "", paragraphs: "" });
    setCopied(false);
    try {
      await prepare?.();
      if (current.signal.aborted) return;
      ocr
        .preview()
        .then((blob) => {
          if (!current.signal.aborted) setPreview(URL.createObjectURL(blob));
        })
        // 预览出不来不耽误认字。
        .catch(() => undefined);
      const reading = await ocr.read(current.signal);
      if (current.signal.aborted) return;
      setDraft(reading);
      const seconds = Math.round((performance.now() - began) / 100) / 10;
      setState({ status: "done", seconds, found: reading.lines !== "" });
    } catch (err) {
      if (isAbort(err) || current.signal.aborted) return;
      setState({ status: "failed", message: reason(err) });
    }
  };

  useEffect(() => {
    setNote(null);
    if (task.from === "capture") {
      if (task.problem === null) void read();
      else {
        ctrl.current?.abort();
        setPreview(null);
        setState({ status: "failed", message: task.problem });
      }
    } else if (task.from === "files") {
      if (task.files.length > 1) setNote(`一次认一张，先认了“${task.files[0].name}”。`);
      void read(() => ocr.open(task.files[0]));
    }
    return () => ctrl.current?.abort();
    // 只在换了一张图时重新开始。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [task.id]);

  useEffect(() => {
    if (preview === null) return;
    return () => URL.revokeObjectURL(preview);
  }, [preview]);

  // 认完直接按 Enter 就能翻译。
  useEffect(() => {
    if (state.status === "done") translateRef.current?.focus();
  }, [state.status]);

  const stop = () => {
    ctrl.current?.abort();
    setState({ status: "failed", message: "已停止。" });
  };

  const copy = async () => {
    try {
      await onCopy(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch (err) {
      setNote(reason(err));
    }
  };

  const blank = text.trim() === "";
  const hasImage = state.status !== "empty" && !(state.status === "failed" && preview === null);
  let statusText = "就绪";
  if (state.status === "reading") statusText = "正在识别…";
  else if (state.status === "failed") statusText = "没有结果";
  else if (state.status === "done") statusText = `${[...text.replace(/\s/g, "")].length} 个字符 · ${state.seconds} 秒`;

  return (
    <div className="settings ocr" role="dialog" aria-label="图片转文字">
      <header className="settings-head" data-tauri-drag-region>
        <h2 data-tauri-drag-region>图片转文字</h2>
        <button type="button" className="icon-button" aria-label="关闭图片转文字" title="关闭" onClick={onClose}>
          <X size={16} aria-hidden="true" />
        </button>
      </header>

      <div className="win-toolbar">
        <div className="ocr-sources">
          <button type="button" className="ghost-button" onClick={() => void ocr.capture()}>
            <Crop size={15} aria-hidden="true" />
            截图
            <kbd>{settings.ocrHotkey}</kbd>
          </button>
          <button type="button" className="ghost-button" onClick={() => fileRef.current?.click()}>
            <ImageUp size={15} aria-hidden="true" />
            打开图片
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
              if (files.length > 0) onFiles(files);
            }}
          />
        </div>
      </div>

      <div className="win-body">
        <div className="pane source">
          <div className="ocr-image">
            {preview ? (
              <img src={preview} alt="要识别的图片" />
            ) : (
              state.status !== "reading" && (
                <div className="result-empty">
                  <p>截一块屏幕、打开一张图片，或者把图片粘贴、拖到这里。</p>
                  <p>在本机识别，图片不会发到网上。</p>
                  <p>能认中文、英文、日文，还有法、德、西等欧洲的拉丁字母文字。韩文、俄文、越南文还认不了。</p>
                </div>
              )
            )}
          </div>
          {hasImage && (
            <div className="pane-foot">
              <button
                type="button"
                className="ghost-button"
                disabled={state.status === "reading"}
                title="图片横着或倒着时，转正再认"
                onClick={() => void read(ocr.rotate)}
              >
                <RotateCw size={14} aria-hidden="true" />
                转 90 度
              </button>
            </div>
          )}
        </div>

        <div className="pane result">
          {state.status === "done" && state.found ? (
            <textarea
              className="ocr-text"
              value={text}
              spellCheck={false}
              aria-label="识别出的文字"
              onChange={(event) => setDraft({ ...draft, [shape]: event.target.value })}
            />
          ) : (
            <div className="result-scroll">
              {state.status === "reading" && <p className="waiting">正在识别…</p>}
              {state.status === "empty" && (
                <div className="result-empty">
                  <p>认出来的文字显示在这里，可以改、复制，或者拿去翻译。</p>
                </div>
              )}
              {state.status === "done" && (
                <div className="result-empty">
                  <p>图上没有认出文字。</p>
                  <p>字太小或太糊时，放大以后再截；图片横着时，转正再认。</p>
                </div>
              )}
              {state.status === "failed" && <p className="result-error">{state.message}</p>}
            </div>
          )}
          {note && <p className="ocr-note">{note}</p>}

          <div className="pane-foot">
            <div className="segmented small mode-switch" role="group" aria-label="怎么换行">
              {([true, false] as const).map((merge) => (
                <button
                  key={String(merge)}
                  type="button"
                  className={settings.ocrMergeLines === merge ? "on" : undefined}
                  aria-pressed={settings.ocrMergeLines === merge}
                  title={merge ? "把因为排版折开的行接成段" : "照图上的样子换行"}
                  onClick={() => onSettingsChange({ ...settings, ocrMergeLines: merge })}
                >
                  {merge ? "接成段落" : "照原样换行"}
                </button>
              ))}
            </div>
            <span className="foot-space" />
            {state.status === "reading" ? (
              <button type="button" className="ghost-button" onClick={stop}>
                <Square size={13} aria-hidden="true" />
                停止
              </button>
            ) : (
              <>
                <button type="button" className="ghost-button" disabled={blank} onClick={copy}>
                  {copied ? <Check size={15} aria-hidden="true" /> : <Copy size={15} aria-hidden="true" />}
                  {copied ? "已复制" : "复制"}
                </button>
                <button
                  ref={translateRef}
                  type="button"
                  className="primary-button plain"
                  disabled={blank}
                  onClick={() => onTranslate(text)}
                >
                  翻译
                </button>
              </>
            )}
          </div>
        </div>
      </div>

      <footer className="win-status">
        <span className="status-model">
          <ScanText size={13} aria-hidden="true" /> 本机识别
        </span>
        <span className="status-text">{statusText}</span>
      </footer>
    </div>
  );
}
