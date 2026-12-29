import { useEffect, useRef, useState, type RefObject } from "react";
import { Check, Copy, Download, Eye, Paintbrush, Square, X } from "lucide-react";
import { paint, paintPlain } from "../picture/paint";
import type { ModelProfile, PictureService } from "../types";
import { profileLabel, reason } from "./labels";
import type { Inpainter } from "./useInpainter";
import type { PictureView, RunPicture } from "./usePicture";

const megabytes = (bytes: number) => Math.round(bytes / 1_000_000);

/** 下载补图模型的按钮，下载时换成进度。设置里和译图下面都用它。 */
export function InpainterDownload({ inpainter }: { inpainter: Inpainter }) {
  const { received, size, problem } = inpainter;
  return (
    <>
      {received === null ? (
        <button type="button" className="link-button" onClick={inpainter.download}>
          下载补图模型（{megabytes(size)} MB）
        </button>
      ) : (
        <span>
          正在下载 {megabytes(received)} / {megabytes(size)} MB
          <button type="button" className="link-button" onClick={inpainter.cancel}>
            取消
          </button>
        </span>
      )}
      {problem && <span className="result-error">{problem}</span>}
    </>
  );
}

interface ResultProps {
  view: PictureView;
  picture: RunPicture;
  inpainter: Inpainter;
  canvas: RefObject<HTMLCanvasElement | null>;
  /** 按住对照原图。 */
  comparing: boolean;
  stale: boolean;
}

/** 换好文字的图。点一下放大到整个窗口。 */
export function PictureResult({ view, picture, inpainter, canvas, comparing, stale }: ResultProps) {
  const [open, setOpen] = useState(false);
  const { layers, styles, redraw, redrawn, painting } = view;
  const { pieces, outputs } = picture;

  useEffect(() => {
    if (!layers) return;
    // 译文一个字一个字地来，一帧画一次就够。
    const frame = requestAnimationFrame(() => {
      if (!canvas.current) return;
      if (comparing) paintPlain(canvas.current, layers.original);
      else if (redrawn && redraw?.status === "done") paintPlain(canvas.current, redraw.image);
      else paint(canvas.current, layers, pieces, styles, outputs);
    });
    return () => cancelAnimationFrame(frame);
  }, [canvas, layers, styles, pieces, outputs, comparing, redrawn, redraw]);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open]);

  if (view.problem) return <p className="result-error">译图没做成：{view.problem}</p>;
  return (
    <>
      {!layers && <p className="waiting">正在擦掉图上的原文…</p>}
      <div
        className={open ? "image-view" : `picture${stale ? " is-stale" : ""}`}
        hidden={!layers}
        title={open ? undefined : "点一下放大"}
        onClick={() => setOpen(!open)}
      >
        <canvas ref={canvas} role="img" aria-label={comparing ? "原图" : "译图"} />
        {open && (
          <button type="button" className="icon-button" autoFocus aria-label="关闭图片" title="关闭图片">
            <X size={18} aria-hidden="true" />
          </button>
        )}
      </div>
      {redraw?.status === "done" && (
        <div className="segmented small picture-kind" role="group" aria-label="看哪一张译图">
          {[false, true].map((kind) => (
            <button
              key={String(kind)}
              type="button"
              className={redrawn === kind ? "on" : undefined}
              aria-pressed={redrawn === kind}
              onClick={() => view.showRedrawn(kind)}
            >
              {kind ? "模型重画" : "本机换字"}
            </button>
          ))}
        </div>
      )}
      {redrawn && <p className="result-note">整张图都是图像模型重画的，别处的细节和文字也可能有出入，按住“看原图”对照一下。</p>}
      {redraw?.status === "running" && <p className="result-note">图像模型正在重画，常常要等一两分钟。</p>}
      {redraw?.status === "failed" && <p className="result-error">没能重画：{redraw.message}</p>}
      {!redrawn && painting !== null && <p className="result-note">正在补背景… {Math.round(painting * 100)}%</p>}
      {!redrawn && view.paintProblem && <p className="result-error">背景没补成：{view.paintProblem}</p>}
      {!redrawn && inpainter.ready === false && view.coarse > 0 && (
        <p className="result-note">
          有 {view.coarse} 处文字底下是照片或花纹，现在只能大致填平。装上补图模型，就会照周围的样子重新画。
          <InpainterDownload inpainter={inpainter} />
        </p>
      )}
    </>
  );
}

interface ActionProps {
  view: PictureView;
  service: PictureService;
  canvas: RefObject<HTMLCanvasElement | null>;
  /** 设置里选好的图像模型；没选就没有重画的按钮。 */
  redrawer: ModelProfile | null;
  /** 译文写完了，图可以拿走了。 */
  finished: boolean;
  onCompare(comparing: boolean): void;
}

export function PictureActions({ view, service, canvas, redrawer, finished, onCompare }: ActionProps) {
  const [done, setDone] = useState<"copy" | "save" | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  // 按着的时候来了新的截图，按钮会直接消失，等不到松开。
  useEffect(() => () => onCompare(false), [onCompare]);

  const idle = finished && view.layers !== null && view.painting === null;
  const running = view.redraw?.status === "running";

  const take = async (what: "copy" | "save") => {
    setProblem(null);
    try {
      const drawn = canvas.current;
      let picture: Blob | null = null;
      if (view.redrawn && view.redraw?.status === "done") picture = view.redraw.picture;
      else if (drawn) picture = await new Promise((resolve) => drawn.toBlob(resolve, "image/png"));
      if (!picture) throw new Error("图片太大，画不出来。");
      if (what === "copy") await service.copy(picture);
      else if (!(await service.save(picture))) return;
      setDone(what);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setDone(null), 1500);
    } catch (err) {
      setProblem(reason(err));
    }
  };

  return (
    <>
      {problem && (
        <span className="picture-problem" title={problem}>
          {problem}
        </span>
      )}
      {redrawer &&
        (running ? (
          <button type="button" className="ghost-button" onClick={view.stopRedraw}>
            <Square size={13} aria-hidden="true" />
            停止重画
          </button>
        ) : (
          <button
            type="button"
            className="ghost-button"
            disabled={!idle || !view.changed}
            title={`把整张图发给 ${profileLabel(redrawer)}，照着译文重画一张。按张收费。`}
            onClick={() => view.startRedraw(redrawer)}
          >
            <Paintbrush size={15} aria-hidden="true" />
            模型重画
          </button>
        ))}
      <button
        type="button"
        className="icon-button"
        aria-label="按住看原图"
        title="按住看原图"
        disabled={!view.layers}
        onPointerDown={(event) => {
          event.currentTarget.setPointerCapture(event.pointerId);
          onCompare(true);
        }}
        onPointerUp={() => onCompare(false)}
        onPointerCancel={() => onCompare(false)}
        onKeyDown={(event) => {
          if (event.key === " ") onCompare(true);
        }}
        onKeyUp={() => onCompare(false)}
        onBlur={() => onCompare(false)}
      >
        <Eye size={16} aria-hidden="true" />
      </button>
      <button
        type="button"
        className="icon-button"
        aria-label="保存译图"
        title={done === "save" ? "已保存" : "保存译图"}
        disabled={!idle}
        onClick={() => void take("save")}
      >
        {done === "save" ? <Check size={16} aria-hidden="true" /> : <Download size={16} aria-hidden="true" />}
      </button>
      <button type="button" className="ghost-button" disabled={!idle} onClick={() => void take("copy")}>
        {done === "copy" ? <Check size={15} aria-hidden="true" /> : <Copy size={15} aria-hidden="true" />}
        {done === "copy" ? "已复制" : "复制译图"}
      </button>
    </>
  );
}
