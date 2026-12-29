import { useEffect, useState } from "react";
import { RotateCw, Square, WrapText, X } from "lucide-react";
import type { SourceImage } from "./useSourceImage";

interface Props {
  image: SourceImage;
  /** 现在是把折开的行接成段，还是照图上的样子换行。 */
  merged: boolean;
  onRewrap(merged: boolean): void;
  onRotate(): void;
  onDrop(): void;
}

/** 原文框上方的一条：原文是从哪张图来的，点开对照，认得不对就转一下、换种换行。 */
export function SourceImageBar({ image, merged, onRewrap, onRotate, onDrop }: Props) {
  const [open, setOpen] = useState(false);
  const { status, preview, reading } = image;
  const reads = status === "reading";

  // 放大着的时候又来了一张，别把新的结果盖住。
  useEffect(() => {
    if (preview === null) setOpen(false);
  }, [preview]);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open]);

  return (
    <div className="image-bar">
      {preview && (
        <button
          type="button"
          className="image-thumb"
          aria-label="放大图片对照"
          title="放大图片对照"
          onClick={() => setOpen(true)}
        >
          <img src={preview} alt="" />
        </button>
      )}
      <span className={`image-status${status === "failed" ? " failed" : ""}`}>
        {reads ? "正在认图上的字…" : status === "failed" ? image.message : `从图上认的 · ${image.seconds} 秒`}
        {!reads && image.options.note && <small>{image.options.note}</small>}
      </span>
      {/* 两种换行一样时，切换没有意义。 */}
      {reading && reading.lines !== reading.paragraphs && (
        <button
          type="button"
          className={`icon-button${merged ? "" : " on"}`}
          aria-pressed={!merged}
          aria-label="照图上的样子换行"
          title={merged ? "现在把折开的行接成了段，点一下照图上的样子换行" : "现在照图上的样子换行，点一下接成段"}
          onClick={() => onRewrap(!merged)}
        >
          <WrapText size={16} aria-hidden="true" />
        </button>
      )}
      {!reads && preview && (
        <button
          type="button"
          className="icon-button"
          aria-label="转 90 度再认"
          title="图片横着或倒着时，转 90 度再认"
          onClick={onRotate}
        >
          <RotateCw size={16} aria-hidden="true" />
        </button>
      )}
      <button
        type="button"
        className="icon-button"
        aria-label={reads ? "停止识别" : "移除图片"}
        title={reads ? "停止识别" : "移除图片，文字留着"}
        onClick={onDrop}
      >
        {reads ? <Square size={14} aria-hidden="true" /> : <X size={16} aria-hidden="true" />}
      </button>

      {open && preview && (
        <div className="image-view" role="dialog" aria-label="图片" onClick={() => setOpen(false)}>
          <img src={preview} alt="识别用的图片" />
          <button type="button" className="icon-button" autoFocus aria-label="关闭图片" title="关闭图片">
            <X size={18} aria-hidden="true" />
          </button>
        </div>
      )}
    </div>
  );
}
