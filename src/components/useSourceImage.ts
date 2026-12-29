import { useEffect, useRef, useState } from "react";
import { isAbort } from "../engine";
import type { OcrReading, OcrService } from "../types";

/** 原文是从哪张图上认出来的。 */
export interface SourceImage {
  status: "reading" | "done" | "failed";
  preview: string | null;
  /** 两种换行各留一份，来回切换时改过的字都还在。 */
  reading: OcrReading | null;
  seconds: number;
  /** 没认成的原因。 */
  message?: string;
  options: ReadOptions;
}

export interface ReadOptions {
  /** 认完直接翻译。 */
  translate: boolean;
  /** 剪贴板图片的指纹，用来认出还是上次那张。 */
  fingerprint?: string;
  note?: string;
}

const NOTHING_FOUND = "图上没有认出文字。字太小就放大再截，图片横着就转正再认。";

function reason(err: unknown): string {
  if (typeof err === "string") return err;
  return err instanceof Error ? err.message : "未知原因";
}

/** 管着原文框上方的那张图：准备、取预览、认字。认好了交给 onRead，原文框里原来的内容到那时才换掉。 */
export function useSourceImage(
  ocr: OcrService | undefined,
  onRead: (reading: OcrReading, options: ReadOptions) => void
) {
  const [image, setImage] = useState<SourceImage | null>(null);
  const ctrl = useRef<AbortController | null>(null);
  const handler = useRef(onRead);
  handler.current = onRead;

  useEffect(() => () => ctrl.current?.abort(), []);

  const preview = image?.preview ?? null;
  useEffect(() => {
    if (preview === null) return;
    return () => URL.revokeObjectURL(preview);
  }, [preview]);

  /** 先用 prepare 把图准备好，再取预览和文字。新的一次会让上一次作废。 */
  const read = async (prepare: (() => Promise<void>) | null, options: ReadOptions, keepPreview = false) => {
    if (!ocr) return;
    ctrl.current?.abort();
    const current = new AbortController();
    ctrl.current = current;
    const began = performance.now();
    const update = (part: Partial<SourceImage>) => {
      if (!current.signal.aborted) setImage((prev) => prev && { ...prev, ...part });
    };
    setImage((prev) => ({
      status: "reading",
      preview: keepPreview ? (prev?.preview ?? null) : null,
      reading: null,
      seconds: 0,
      options
    }));
    try {
      await prepare?.();
      if (current.signal.aborted) return;
      ocr
        .preview()
        .then((blob) => {
          if (!current.signal.aborted) update({ preview: URL.createObjectURL(blob) });
        })
        // 预览出不来不耽误认字。
        .catch(() => undefined);
      const reading = await ocr.read(current.signal);
      if (current.signal.aborted) return;
      if (reading.lines === "") {
        update({ status: "failed", message: NOTHING_FOUND });
        return;
      }
      update({ status: "done", reading, seconds: Math.round((performance.now() - began) / 100) / 10 });
      handler.current(reading, options);
    } catch (err) {
      if (!isAbort(err)) update({ status: "failed", message: reason(err) });
    }
  };

  return {
    image,
    read,
    /** 图片横着或倒着时转正再认，之后照原来的办法处理。 */
    rotate: () => {
      if (ocr && image) void read(ocr.rotate, image.options, true);
    },
    keep: (reading: OcrReading) => setImage((prev) => prev && { ...prev, reading }),
    /** 不要这张图了：正在认就停下，后端也不再留着。 */
    drop: () => {
      if (!image) return;
      ctrl.current?.abort();
      setImage(null);
      void ocr?.close();
    }
  };
}
