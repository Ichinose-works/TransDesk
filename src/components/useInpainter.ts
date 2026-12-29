import { useEffect, useRef, useState } from "react";
import { isAbort } from "../engine";
import type { PictureService } from "../types";
import { reason } from "./labels";

/** 补图模型下载好了没有。放在主窗口这一层，关掉设置也接着下。 */
export interface Inpainter {
  /** null 是还不知道。 */
  ready: boolean | null;
  size: number;
  /** 正在下载时，已经收到多少字节。 */
  received: number | null;
  problem: string | null;
  download(): void;
  cancel(): void;
  remove(): void;
}

export function useInpainter(service: PictureService | undefined): Inpainter {
  const [ready, setReady] = useState<boolean | null>(null);
  const [size, setSize] = useState(0);
  const [received, setReceived] = useState<number | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const ctrl = useRef<AbortController | null>(null);

  useEffect(() => {
    let alive = true;
    service?.inpainter
      .status()
      .then((status) => {
        if (!alive) return;
        setReady(status.ready);
        setSize(status.size);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
      ctrl.current?.abort();
    };
  }, [service]);

  return {
    ready,
    size,
    received,
    problem,
    download: () => {
      if (!service || received !== null) return;
      const current = new AbortController();
      ctrl.current = current;
      setProblem(null);
      setReceived(0);
      service.inpainter
        .download((bytes) => {
          if (!current.signal.aborted) setReceived(bytes);
        }, current.signal)
        .then(() => setReady(true))
        .catch((err: unknown) => {
          if (!isAbort(err)) setProblem(reason(err));
        })
        .finally(() => setReceived(null));
    },
    cancel: () => ctrl.current?.abort(),
    remove: () => {
      setProblem(null);
      service?.inpainter
        .remove()
        .then(() => setReady(false))
        .catch((err: unknown) => setProblem(reason(err)));
    }
  };
}
