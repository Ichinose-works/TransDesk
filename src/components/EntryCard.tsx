import { ArrowLeft } from "lucide-react";
import type { Entry } from "../types";

interface Props {
  entry: Entry;
  /** 从整段里点「查完整词条」进来时，可以回到刚才那一段。 */
  onBack?: () => void;
}

/** 词条卡片：一个词或短语的多个义项，各带例句。 */
export function EntryCard({ entry, onBack }: Props) {
  return (
    <article className="entry">
      {onBack && (
        <button type="button" className="link-button entry-back" onClick={onBack}>
          <ArrowLeft size={14} aria-hidden="true" />
          回到刚才那一段
        </button>
      )}
      <header className="entry-head">
        <h2 className="entry-term">{entry.term}</h2>
        {entry.phonetic && <span className="entry-phonetic">{entry.phonetic}</span>}
      </header>

      <ol className="senses">
        {entry.senses.map((sense, index) => (
          <li key={index} className="sense" style={{ animationDelay: `${index * 90}ms` }}>
            <div className="sense-line">
              {sense.pos && <span className="sense-pos">{sense.pos}</span>}
              {sense.label && <span className="sense-label">{sense.label}</span>}
              <span className="sense-gloss">{sense.gloss}</span>
            </div>
            {sense.example && (
              <div className="sense-example">
                <p className="example-source">{sense.example.source}</p>
                {sense.example.translation && <p className="example-translation">{sense.example.translation}</p>}
              </div>
            )}
          </li>
        ))}
      </ol>

      {entry.collocations && entry.collocations.length > 0 && (
        <section className="entry-section">
          <h3>常见搭配</h3>
          <ul className="collocations">
            {entry.collocations.map((item, index) => (
              <li key={index}>
                <span className="collocation-phrase">{item.phrase}</span>
                <span className="collocation-gloss">{item.gloss}</span>
              </li>
            ))}
          </ul>
        </section>
      )}

      {entry.note && <p className="entry-note">{entry.note}</p>}
    </article>
  );
}
