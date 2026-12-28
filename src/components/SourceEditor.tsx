import { useEffect, useMemo, useRef, type KeyboardEvent, type RefObject } from "react";
import type { Range } from "../types";

interface Props {
  value: string;
  placeholder: string;
  inputRef: RefObject<HTMLTextAreaElement | null>;
  /** 当前高亮的那一小段。 */
  active: Range | null;
  /** Demo 专用的虚线提示位置；正式功能里为空。 */
  hints: Range[];
  onChange(value: string): void;
  onSubmit(): void;
  onPasted(value: string): void;
  /** 用户在原文里划选完成。没有选中内容时为 null。 */
  onSelectRange(range: Range | null): void;
}

interface Segment {
  text: string;
  hint: boolean;
  active: boolean;
}

function buildSegments(text: string, hints: Range[], active: Range | null): Segment[] {
  const cuts = new Set<number>([0, text.length]);
  const inside = (point: number) => point > 0 && point < text.length;
  for (const range of active ? [...hints, active] : hints) {
    if (inside(range.start)) cuts.add(range.start);
    if (inside(range.end)) cuts.add(range.end);
  }
  const points = [...cuts].sort((a, b) => a - b);
  const segments: Segment[] = [];
  for (let i = 0; i < points.length - 1; i += 1) {
    const start = points[i];
    const end = points[i + 1];
    segments.push({
      text: text.slice(start, end),
      hint: hints.some((range) => range.start <= start && end <= range.end),
      active: active !== null && active.start <= start && end <= active.end
    });
  }
  return segments;
}

/**
 * 原文输入框。文字本身由 textarea 承载，下面垫一层同样排版的镜像，
 * 高亮和虚线画在镜像上，这样既能随手改字，又能在原文里留下高亮。
 */
export function SourceEditor(props: Props) {
  const { value, placeholder, inputRef, active, hints, onChange, onSubmit, onPasted, onSelectRange } = props;
  const dragging = useRef(false);
  const keyTimer = useRef<number | undefined>(undefined);
  const report = useRef(onSelectRange);
  report.current = onSelectRange;

  const segments = useMemo(() => buildSegments(value, hints, active), [value, hints, active]);

  const readSelection = () => {
    const el = inputRef.current;
    if (!el) return;
    const { selectionStart: start, selectionEnd: end } = el;
    report.current(start === end ? null : { start, end });
  };

  // 划选可能在输入框外松开鼠标，所以在整个页面上听 mouseup。
  useEffect(() => {
    const onMouseUp = () => {
      if (!dragging.current) return;
      dragging.current = false;
      // 等浏览器把这次点击造成的选区变化落定再读。
      window.setTimeout(readSelection, 0);
    };
    document.addEventListener("mouseup", onMouseUp);
    return () => {
      document.removeEventListener("mouseup", onMouseUp);
      window.clearTimeout(keyTimer.current);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      onSubmit();
    }
  };

  const onKeyUp = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    // 键盘扩选（Shift+方向键等）停顿一下再上报，免得每按一下都触发一次解释。
    if (!event.shiftKey && event.key !== "Shift") return;
    window.clearTimeout(keyTimer.current);
    keyTimer.current = window.setTimeout(readSelection, 450);
  };

  return (
    <div className="editor">
      <div className="editor-mirror" aria-hidden="true">
        {segments.map((segment, index) => (
          <span
            key={index}
            className={`${segment.hint ? "seg-hint" : ""} ${segment.active ? "seg-active" : ""}`.trim() || undefined}
          >
            {segment.text}
          </span>
        ))}
        {"​"}
      </div>
      <textarea
        ref={inputRef}
        className="editor-input"
        value={value}
        rows={1}
        spellCheck={false}
        placeholder={placeholder}
        aria-label="原文"
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={onKeyDown}
        onKeyUp={onKeyUp}
        onMouseDown={() => {
          dragging.current = true;
        }}
        onPaste={(event) => {
          const el = event.currentTarget;
          window.setTimeout(() => onPasted(el.value), 0);
        }}
      />
    </div>
  );
}
