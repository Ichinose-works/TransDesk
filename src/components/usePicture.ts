import { useEffect, useMemo, useRef, useState } from "react";
import { isAbort } from "../engine";
import { stylesOf, type Layers, type Style } from "../picture/paint";
import { unchanged, type Piece } from "../picture/pieces";
import type { Area, ModelProfile, OcrReading, PictureService } from "../types";
import { reason } from "./labels";
import type { Inpainter } from "./useInpainter";

/** 一次翻译里，译文和图上位置的对应。 */
export interface RunPicture {
  /** 识字时得到的那个数组，用来认出是不是同一张图、同一种换行。 */
  areas: Area[];
  pieces: Piece[];
  /** 和 pieces 一一对应，还没译出来的是空的。 */
  outputs: (string | undefined)[];
}

interface Loaded {
  areas: Area[];
  layers: Layers;
  /** 背景已经用补图模型画过的那几段。 */
  painted: ReadonlySet<number>;
}

type Redraw =
  | { status: "running" }
  | { status: "done"; picture: Blob; image: ImageBitmap }
  | { status: "failed"; message: string };

export interface PictureView {
  layers: Layers | null;
  styles: Style[];
  problem: string | null;
  /** 正在补背景，画了几分之几。 */
  painting: number | null;
  paintProblem: string | null;
  /** 有几段底下是照片或花纹，还只是大致填平。 */
  coarse: number;
  /** 图上至少有一处换了字。 */
  changed: boolean;
  redraw: Redraw | null;
  /** 现在看的是图像模型重画的那张。 */
  redrawn: boolean;
  showRedrawn(shown: boolean): void;
  startRedraw(model: ModelProfile): void;
  stopRedraw(): void;
}

const replaced = (picture: RunPicture, index: number) => {
  const output = picture.outputs[index];
  return output !== undefined && !unchanged(picture.pieces[index].source, output);
};

/** 位图不等垃圾回收，用不上就要 close，一张 4K 的占 33 MB。 */
async function decode(picture: Blob, signal: AbortSignal): Promise<ImageBitmap> {
  const image = await createImageBitmap(picture);
  if (!signal.aborted) return image;
  image.close();
  throw new DOMException("Aborted", "AbortError");
}

/** 换成别的图，或者不再显示这个组件时，放掉原来那张。 */
function useRelease(image: ImageBitmap | undefined) {
  useEffect(() => () => image?.close(), [image]);
}

/**
 * 准备译图要用的几层图。shown 是现在要看译图，没在看就先不擦字；finished 是译文已经写完，
 * 这时才知道哪些地方真的换了字，值得花时间去补背景。reading 是现在留着的那张图的识字结果，
 * 去看词条时 picture 是空的，但图还留着，回来不用重擦。
 */
export function usePicture(
  service: PictureService | undefined,
  reading: OcrReading | null,
  picture: RunPicture | null,
  shown: boolean,
  finished: boolean,
  inpainter: Inpainter
): PictureView {
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [painting, setPainting] = useState<number | null>(null);
  const [paintProblem, setPaintProblem] = useState<string | null>(null);
  const [redraw, setRedraw] = useState<Redraw | null>(null);
  const [redrawn, setRedrawn] = useState(false);
  const redrawCtrl = useRef<AbortController | null>(null);

  const areas = picture?.areas;
  const pieces = picture?.pieces;
  const current = loaded && loaded.areas === areas ? loaded : null;
  const ready = current !== null;

  const gone = loaded !== null && (!reading || ![reading.lineAreas, reading.paragraphAreas].includes(loaded.areas));
  useEffect(() => {
    if (gone) setLoaded(null);
  }, [gone]);
  useRelease(loaded?.layers.original);
  useRelease(loaded?.layers.cleaned);
  useRelease(redraw?.status === "done" ? redraw.image : undefined);

  useEffect(() => {
    if (!service || !areas || !pieces || !shown || ready) return;
    const ctrl = new AbortController();
    setProblem(null);
    setPaintProblem(null);
    const load = async () => {
      const cleaned = await service.clean(pieces.map((piece) => piece.area), ctrl.signal);
      const [first, second] = await Promise.all([service.layer("original"), service.layer("cleaned")]);
      const original = await decode(first, ctrl.signal);
      const erased = await decode(second, ctrl.signal).catch((err: unknown) => {
        original.close();
        throw err;
      });
      setLoaded({ areas, layers: { ...cleaned, original, cleaned: erased }, painted: new Set() });
    };
    load().catch((err: unknown) => {
      if (!isAbort(err) && !ctrl.signal.aborted) setProblem(reason(err));
    });
    return () => ctrl.abort();
    // 同一个 areas 切出来的 pieces 位置都一样，改了错字不用重擦。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [service, areas, shown, ready]);

  const coarse = useMemo(() => {
    if (!current || !picture) return [];
    return current.layers.spots.flatMap((spot, index) =>
      spot.busy && !current.painted.has(index) && replaced(picture, index) ? [index] : []
    );
  }, [current, picture]);

  const paints = shown && finished && inpainter.ready === true && coarse.length > 0;
  useEffect(() => {
    if (!service || !current || !pieces || !paints) return;
    const ctrl = new AbortController();
    setPainting(0);
    setPaintProblem(null);
    const run = async () => {
      const spots = current.layers.spots;
      await service.inpaint(
        coarse.map((index) => ({ quads: spots[index].quads, vertical: spots[index].vertical })),
        (part) => {
          if (!ctrl.signal.aborted) setPainting(part);
        },
        ctrl.signal
      );
      const cleaned = await decode(await service.layer("cleaned"), ctrl.signal);
      setLoaded({ ...current, layers: { ...current.layers, cleaned }, painted: new Set([...current.painted, ...coarse]) });
    };
    run()
      .catch((err: unknown) => {
        if (!isAbort(err) && !ctrl.signal.aborted) setPaintProblem(reason(err));
      })
      .finally(() => {
        if (!ctrl.signal.aborted) setPainting(null);
      });
    return () => {
      ctrl.abort();
      setPainting(null);
    };
    // 译文写完以后 coarse 只随 current 变。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [service, current, paints]);

  // 译文重来一遍，之前重画的就不对了。
  useEffect(() => {
    return () => {
      redrawCtrl.current?.abort();
      setRedraw(null);
      setRedrawn(false);
    };
  }, [pieces]);

  const styles = useMemo(
    () => (current && pieces ? stylesOf(current.layers.spots, pieces) : []),
    // 补了背景以后 spots 不变，不用重算。
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [current?.layers.spots, pieces]
  );

  return {
    layers: current?.layers ?? null,
    styles,
    problem,
    painting,
    paintProblem,
    coarse: coarse.length,
    changed: picture !== null && picture.pieces.some((_, index) => replaced(picture, index)),
    redraw,
    redrawn: redrawn && redraw?.status === "done",
    showRedrawn: setRedrawn,
    startRedraw: (model) => {
      if (!service || !picture) return;
      redrawCtrl.current?.abort();
      const ctrl = new AbortController();
      redrawCtrl.current = ctrl;
      setRedraw({ status: "running" });
      const replacements = picture.pieces.flatMap((piece, index) =>
        replaced(picture, index) ? [{ source: piece.source, translation: picture.outputs[index] ?? "" }] : []
      );
      service
        .redraw(model, replacements, ctrl.signal)
        .then(async (result) => {
          const image = await decode(result, ctrl.signal);
          setRedraw({ status: "done", picture: result, image });
          setRedrawn(true);
        })
        .catch((err: unknown) => {
          if (!isAbort(err) && !ctrl.signal.aborted) setRedraw({ status: "failed", message: reason(err) });
        });
    },
    stopRedraw: () => {
      redrawCtrl.current?.abort();
      setRedraw(null);
    }
  };
}
