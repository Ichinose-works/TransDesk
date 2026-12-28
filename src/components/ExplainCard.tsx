import { ArrowRight, X } from "lucide-react";
import type { SpanExplanation } from "../types";

export type ExplainView =
  | { status: "loading"; selected: string }
  | { status: "done"; data: SpanExplanation }
  | { status: "missing"; selected: string; demo: boolean; message?: string };

interface Props {
  view: ExplainView;
  onClose(): void;
  onOpenEntry(term: string): void;
}

/** 划选的一小段在这句话里的意思。 */
export function ExplainCard({ view, onClose, onOpenEntry }: Props) {
  const selected = view.status === "done" ? view.data.selected : view.selected;

  return (
    <aside className="explain" aria-live="polite">
      <div className="explain-head">
        <span className="explain-quote">{selected}</span>
        <span className="explain-where">在这句话里</span>
        <button type="button" className="icon-button" aria-label="取消高亮" title="取消高亮" onClick={onClose}>
          <X size={15} aria-hidden="true" />
        </button>
      </div>

      {view.status === "loading" && <p className="explain-loading">正在看上下文…</p>}

      {view.status === "missing" && (
        <p className="explain-missing">
          {view.demo
            ? "这一段在 Demo 里没有样例解释。接上模型后，任意划选都会得到解释。先试试带虚线的词。"
            : view.message
              ? `这一段没能解释出来：${view.message}`
              : "这一段没能解释出来，换一段再试。"}
        </p>
      )}

      {view.status === "done" && (
        <>
          <p className="explain-meaning">
            {view.data.meaning}
            {view.data.role && <span className="explain-role">{view.data.role}</span>}
          </p>
          {view.data.note && <p className="explain-note">{view.data.note}</p>}
          {view.data.elsewhere && view.data.elsewhere.length > 0 && (
            <div className="explain-elsewhere">
              <span className="explain-elsewhere-title">别处常见的意思</span>
              <ul>
                {view.data.elsewhere.map((item) => (
                  <li key={item}>{item}</li>
                ))}
              </ul>
            </div>
          )}
          {view.data.entryTerm && (
            <button type="button" className="link-button" onClick={() => onOpenEntry(view.data.entryTerm!)}>
              查 {view.data.entryTerm} 的完整词条
              <ArrowRight size={14} aria-hidden="true" />
            </button>
          )}
        </>
      )}
    </aside>
  );
}
