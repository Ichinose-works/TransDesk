import { useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode } from "react";
import { Check, ChevronDown, ChevronRight, RefreshCw, TriangleAlert } from "lucide-react";
import { catalog, isOwnService, sameModel, type CatalogItem } from "../models/catalog";
import type { ModelLists } from "../models/modelLists";
import type { ModelProfile } from "../types";
import { lacksKey } from "./labels";

interface Props {
  /** 可以选的服务。设置里只给正在编辑的那一个。 */
  profiles: ModelProfile[];
  /** 现在用的是哪个服务，它的 model 就是现在的型号。 */
  current: ModelProfile;
  lists: ModelLists;
  /** 这次选择会影响什么，写在列表底部。 */
  scopeNote: string;
  onPick(profileId: string, model: string): void;
  /** 去设置里管理服务。本来就在设置里时不传。 */
  onManage?: () => void;
}

/** 重名的服务靠地址或连接文件分辨；本机和中转服务总是带着地址。 */
function serviceHint(profile: ModelProfile, profiles: ModelProfile[]): string {
  const where = (item: ModelProfile) =>
    item.connectionFile.trim() || item.baseUrl.trim().replace(/^https?:\/\//, "").replace(/\/.*$/, "");
  const namesakes = profiles.filter((item) => item.name.trim() === profile.name.trim());
  const twins = namesakes.filter((item) => where(item) === where(profile));
  if (twins.length > 1) return `${where(profile)}，第 ${twins.indexOf(profile) + 1} 个`;
  return namesakes.length > 1 || isOwnService(profile.provider) ? where(profile) : "";
}

function ago(at: number): string {
  const minutes = Math.floor((Date.now() - at) / 60_000);
  if (minutes < 1) return "刚刚更新";
  if (minutes < 60) return `${minutes} 分钟前更新`;
  if (minutes < 60 * 24) return `${Math.floor(minutes / 60)} 小时前更新`;
  return `${Math.floor(minutes / 60 / 24)} 天前更新`;
}

/** 列表里没有选着的型号时怎么说。Ollama 列的就是装好的，没有就是没装；别家可能只是没列出来。 */
const missingText = (profile: ModelProfile) =>
  profile.provider === "ollama"
    ? { short: "没有安装", long: "Ollama 里没有装这个型号" }
    : { short: "不在列表里", long: "服务的列表里没有它，可能已经停用，也可能只是没列出来" };

/** 点开就能换服务和型号。选好就收起，不会顺带发出请求；按 Esc 或点别处，什么都不变。 */
export function ModelPicker({ profiles, current, lists, scopeNote, onPick, onManage }: Props) {
  useSyncExternalStore(lists.subscribe, lists.snapshot);
  const panelId = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [expanded, setExpanded] = useState<string[]>([]);
  const [showAll, setShowAll] = useState<string[]>([]);

  const single = !onManage;
  const needle = query.trim().toLowerCase();
  const searching = needle !== "";
  const toggle = (ids: string[], id: string) => (ids.includes(id) ? ids.filter((item) => item !== id) : [...ids, id]);

  // 展开的服务才联网取列表。搜索要翻遍各家，所以那时都取；其余的只看本机存着的。
  // 设置里填完密钥直接点开时，密钥可能还没存好，所以存好以后要再来一遍。
  const sources = JSON.stringify(profiles.map((p) => [p.id, p.provider, p.baseUrl, p.connectionFile, lacksKey(p)]));
  // 在菜单绘制前就隐藏还没确认账号的连接文件缓存。
  useLayoutEffect(() => {
    if (!open) return;
    for (const profile of profiles) {
      if (lacksKey(profile)) continue;
      void (searching || expanded.includes(profile.id) ? lists.open(profile) : lists.restore(profile));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, searching, expanded, sources, lists.forgotten]);

  const currentList = lists.get(current).models;
  const ready = currentList !== null;
  useEffect(() => {
    if (open) panel.current?.querySelector('[aria-current="true"]')?.scrollIntoView({ block: "nearest" });
  }, [open, ready]);

  const known = currentList?.find((item) => sameModel(item.id, current.model));
  const missing = current.model !== "" && ready && !known;
  const title = [current.name, serviceHint(current, profiles), current.model].filter(Boolean).join(" · ");

  const pick = (profile: ModelProfile, model: string) => {
    // 先收起再通知，外面才好决定焦点放哪。
    panel.current?.hidePopover();
    if (profile.id !== current.id || model !== current.model) onPick(profile.id, model);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing) return;
    const rows = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("[data-model]")];
    const at = rows.indexOf(event.target as HTMLButtonElement);
    const typing = event.target === search.current;
    if (typing && event.key === "Enter") {
      event.preventDefault();
      // 没输入就按回车不算选，免得一打开就误换成第一个。
      if (searching) rows[0]?.click();
      return;
    }
    if (rows.length === 0 || (!typing && at < 0)) return;
    let next: number;
    if (event.key === "ArrowDown") next = (at + 1) % rows.length;
    else if (event.key === "ArrowUp") next = at <= 0 ? rows.length - 1 : at - 1;
    else if (!typing && event.key === "Home") next = 0;
    else if (!typing && event.key === "End") next = rows.length - 1;
    else return;
    event.preventDefault();
    rows[next].focus();
  };

  const row = (profile: ModelProfile, id: string, label: ReactNode, note: string, warn = false) => {
    const active = profile.id === current.id && sameModel(id, current.model);
    return (
      <button
        key={id}
        type="button"
        data-model={id}
        className="model-row"
        aria-current={active || undefined}
        title={warn ? `${id}\n${missingText(profile).long}` : id}
        onClick={() => pick(profile, active ? current.model : id)}
      >
        <Check size={14} aria-hidden="true" className={active ? undefined : "is-hidden"} />
        <span className="model-row-name">{label}</span>
        {note && <small className={warn ? "is-warning" : undefined}>{note}</small>}
      </button>
    );
  };

  const group = (profile: ModelProfile) => {
    const name = profile.name.trim() || "未命名的服务";
    const hint = serviceHint(profile, profiles);
    const locked = lacksKey(profile);
    if (locked && !single && profile.id !== current.id) {
      // 选了也用不了，只说明缺什么。
      return searching ? null : (
        <section key={profile.id} className="model-group" aria-label={name}>
          <div className="model-group-head">
            <span className="model-service">{name}</span>
            {hint && <small title={hint}>{hint}</small>}
            <span className="foot-space" />
            <small>还没填密钥</small>
          </div>
        </section>
      );
    }

    const { models, at, loading, error } = lists.get(profile);
    const wide = single || expanded.includes(profile.id);
    const items: CatalogItem[] = models ? catalog(models, profile.provider) : [];
    const hidden = items.filter((item) => item.folded !== null);
    const all = showAll.includes(profile.id);
    const matches = (id: string, name?: string | null) =>
      `${id} ${name ?? ""}`.toLowerCase().includes(needle) || sameModel(id.toLowerCase(), needle);

    let listed: CatalogItem[] = [];
    if (searching) {
      // 收起的也搜得到，排在后面。
      const found = items.filter((item) => matches(item.id, item.name));
      listed = [...found.filter((item) => item.folded === null), ...found.filter((item) => item.folded !== null)];
    } else if (wide) {
      listed = all ? items : items.filter((item) => item.folded === null);
    }

    const rows = listed.map((item) => {
      const saved = profile.id !== current.id && sameModel(item.id, profile.model);
      const note = item.folded ?? (item.unsure ? "用途未确认" : saved ? "默认" : "");
      return row(
        profile,
        item.id,
        item.name && item.name !== item.id ? (
          <>
            {item.name} <code>{item.id}</code>
          </>
        ) : (
          item.id
        ),
        note
      );
    });
    // 每个服务记着的型号总要看得见，哪怕它被收起或者列表里没有。
    const kept = profile.model;
    if (kept && matches(kept) && !listed.some((item) => sameModel(item.id, kept))) {
      const item = items.find((candidate) => sameModel(candidate.id, kept));
      const gone = models !== null && !item;
      const note = gone ? missingText(profile).short : (item?.folded ?? (profile.id === current.id ? "" : "默认"));
      rows.unshift(row(profile, kept, item?.name ?? kept, note, gone));
    }
    const typed = query.trim();
    if (searching && (wide || profile.id === current.id) && !items.some((item) => sameModel(item.id, typed)) && !sameModel(kept, typed)) {
      rows.push(row(profile, typed, `直接用“${typed}”`, "手动填写"));
    }
    if (searching && rows.length === 0) return null;

    return (
      <section key={profile.id} className="model-group" aria-label={name}>
        <div className="model-group-head">
          {single || locked || searching ? (
            <span className="model-service">{single ? "型号" : name}</span>
          ) : (
            <button
              type="button"
              className="model-service"
              aria-expanded={wide}
              onClick={() => setExpanded((ids) => toggle(ids, profile.id))}
            >
              {wide ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
              {name}
            </button>
          )}
          {!single && hint && <small title={hint}>{hint}</small>}
          <span className="foot-space" />
          {locked && <small>还没填密钥</small>}
          {!locked && wide && (
            <>
              {models && !loading && <small>{ago(at)}</small>}
              <button
                type="button"
                className="icon-button"
                aria-label={`刷新 ${name} 的型号列表`}
                title="刷新列表"
                disabled={loading}
                onClick={() => void lists.refresh(profile)}
              >
                <RefreshCw size={13} aria-hidden="true" className={loading ? "is-spinning" : undefined} />
              </button>
            </>
          )}
        </div>
        {wide && loading && !models && (
          <p className="model-note" role="status">
            正在读取型号…
          </p>
        )}
        {wide && error && (
          <p className="model-note is-warning" role="alert">
            {models ? `没能更新，先用上次的列表：${error}` : `没拿到型号列表：${error}`}
          </p>
        )}
        {wide && locked && <p className="model-note">填好密钥就能读到型号。知道 ID 的话，也可以直接在上面输入。</p>}
        {wide && models && items.length === 0 && <p className="model-note">服务没有列出型号，可以在上面输入 ID。</p>}
        {rows}
        {wide && !searching && hidden.length > 0 && (
          <button
            type="button"
            className="link-button model-more"
            onClick={() => setShowAll((ids) => toggle(ids, profile.id))}
          >
            {all ? "收起旧款和专用型号" : `显示全部，还有 ${hidden.length} 个旧款、固定版本或专用型号`}
          </button>
        )}
      </section>
    );
  };

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className="model-trigger"
        popoverTarget={panelId}
        aria-label={`模型，现在是 ${title || "还没选"}`}
        aria-haspopup="dialog"
        title={missing ? `${title}\n${missingText(current).long}` : title}
      >
        {missing && <TriangleAlert size={14} aria-hidden="true" className="is-warning" />}
        {!single && <span className="model-trigger-service">{current.name}</span>}
        <span className="model-trigger-name">{known?.name || current.model || "选一个模型"}</span>
        <ChevronDown size={14} aria-hidden="true" />
      </button>
      <div
        ref={panel}
        id={panelId}
        popover="auto"
        role="dialog"
        aria-label="选择模型"
        className="model-menu"
        onKeyDown={onKeyDown}
        onBlur={(event) => {
          // 焦点去了别处，比如快捷键带着新内容呼出，就别再挡着。点按钮收起由按钮自己管。
          const to = event.relatedTarget;
          if (to && to !== trigger.current && !event.currentTarget.contains(to)) event.currentTarget.hidePopover();
        }}
        onToggle={(event) => {
          const opened = event.newState === "open";
          setOpen(opened);
          if (!opened) return;
          setQuery("");
          setShowAll([]);
          setExpanded([current.id]);
          search.current?.focus();
        }}
      >
        <input
          ref={search}
          type="search"
          className="model-search"
          value={query}
          spellCheck={false}
          placeholder="搜索型号，或直接输入 ID"
          aria-label="搜索型号，或直接输入 ID"
          onChange={(event) => setQuery(event.target.value)}
        />
        <div className="model-list">{open && profiles.map(group)}</div>
        <div className="model-foot">
          <small>{scopeNote}</small>
          {onManage && (
            <button
              type="button"
              className="link-button"
              onClick={() => {
                panel.current?.hidePopover();
                onManage();
              }}
            >
              管理服务
            </button>
          )}
        </div>
      </div>
    </>
  );
}
