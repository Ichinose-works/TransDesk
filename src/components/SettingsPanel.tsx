import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { Plus, RefreshCw, Trash2, X } from "lucide-react";
import { hasFast } from "../models/catalog";
import type { ModelLists } from "../models/modelLists";
import type { Effort, ModelProfile, Provider, Settings, SettingsServices, TargetLang } from "../types";
import { ModelPicker } from "./ModelPicker";
import { InpainterDownload } from "./PictureResult";
import {
  CONTEXT_OPTIONS,
  EFFORT_OPTIONS,
  KEEP_ALIVE_OPTIONS,
  PROVIDER_PRESETS,
  REDRAW_MODELS,
  TARGET_OPTIONS,
  decisionModelName,
  hasKey,
  presetFor,
  reason
} from "./labels";
import { describeStatus, looksLikeOllama, suggestModel } from "./ollama";
import type { Inpainter } from "./useInpainter";

interface Props {
  settings: Settings;
  services: SettingsServices;
  lists: ModelLists;
  /** 图片翻译只有桌面版有。 */
  inpainter?: Inpainter;
  notice?: string | null;
  onChange(change: (current: Settings) => Settings): void;
  onClose(): void;
}

const HOTKEY_CODE = /^(Key[A-Z]|Digit[0-9]|F([1-9]|1[0-9]|2[0-4])|Space)$/;

/** 把一次按键变成“Ctrl+Alt+X”这样的写法。只按了修饰键，或者没带 Ctrl、Alt 时返回 null。 */
export function comboFromEvent(event: {
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  code: string;
}): string | null {
  if (!HOTKEY_CODE.test(event.code)) return null;
  if (!event.ctrlKey && !event.altKey) return null;
  const key = event.code.replace(/^Key|^Digit/, "");
  return [event.ctrlKey && "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift", key].filter(Boolean).join("+");
}

function HotkeyField({ value, name, onChange }: { value: string; name: string; onChange(next: string): void }) {
  const [capturing, setCapturing] = useState(false);

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (!capturing) return;
    event.preventDefault();
    if (event.key === "Escape") {
      setCapturing(false);
      return;
    }
    const combo = comboFromEvent(event);
    if (!combo) return;
    setCapturing(false);
    // 和现在一样也交上去：上次没注册成的话，重按一遍就是再试一次。
    onChange(combo);
  };

  return (
    <button
      type="button"
      className={`hotkey-field${capturing ? " capturing" : ""}`}
      aria-label={`${name}，现在是 ${value}，点一下再按新的组合键`}
      onClick={() => setCapturing(true)}
      onBlur={() => setCapturing(false)}
      onKeyDown={onKeyDown}
    >
      {capturing ? "按下新的组合键，Esc 取消" : value}
    </button>
  );
}

function Toggle(props: { checked: boolean; disabled?: boolean; label: string; hint: string; onChange(next: boolean): void }) {
  return (
    <label className={`toggle${props.disabled ? " disabled" : ""}`}>
      <input
        type="checkbox"
        checked={props.checked}
        disabled={props.disabled}
        onChange={(event) => props.onChange(event.target.checked)}
      />
      <span>
        {props.label}
        <small>{props.hint}</small>
      </span>
    </label>
  );
}

function ProfileCard(props: {
  profile: ModelProfile;
  active: boolean;
  services: SettingsServices;
  lists: ModelLists;
  onActivate(): void;
  onPatch(patch: Partial<ModelProfile>): void;
  onRemove(): void;
}) {
  const { profile, active, services, lists, onActivate, onPatch, onRemove } = props;
  const [keyDraft, setKeyDraft] = useState("");
  const [keyNote, setKeyNote] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);

  const preset = presetFor(profile.provider);
  const fromFile = profile.connectionFile.trim() !== "";
  const [status, setStatus] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const ollama = profile.provider === "ollama";
  const model = useRef(profile.model);
  model.current = profile.model;
  /** 问到第几次了。换了地址或接口类型、又问了一次，之前那次的答复就不要了。 */
  const checks = useRef(0);
  const [saving, setSaving] = useState(false);
  const clearButton = useRef<HTMLButtonElement>(null);
  const edit = useRef(0);
  useEffect(() => {
    edit.current += 1;
    setKeyDraft("");
    setKeyNote(null);
    setStatus(null);
  }, [profile.provider, profile.baseUrl, profile.connectionFile]);

  const changeProvider = (provider: Provider) => {
    const next = presetFor(provider);
    // 换接口类型时，地址、模型名和思考强度跟着换成那一类的预填值，更贵的 Fast 也关掉。
    onPatch({
      provider,
      baseUrl: next.baseUrl,
      model: next.model,
      effort: next.effort,
      fast: false,
      connectionFile: "",
      keepAlive: "",
      context: 0
    });
    setStatus(null);
  };

  const changeKey = async (action: "save" | "bind" | "clear") => {
    const key = keyDraft.trim();
    if (saving || (action === "save" && !key)) return;
    const started = edit.current;
    setSaving(true);
    try {
      let keyTarget = null;
      if (action === "clear") await services.deleteKey(profile.id);
      else if (action === "bind") keyTarget = await services.bindLegacyKey(profile);
      else keyTarget = await services.saveKey(profile, key);
      lists.forget(profile.id);
      onPatch({ keyTarget });
      if (started !== edit.current) return;
      setKeyDraft("");
      setKeyNote(action === "clear" ? "密钥已清除。" : "密钥已绑定到这个接口和地址。");
    } catch (err) {
      if (started === edit.current) setKeyNote(reason(err));
    } finally {
      setSaving(false);
    }
  };

  /** 问 Ollama 开着没有、装了什么。不用密钥，所以打开设置就问，不等人点。 */
  const checkOllama = async () => {
    const check = (checks.current += 1);
    const stillWanted = () => checks.current === check;
    setChecking(true);
    try {
      const answer = await services.ollamaStatus(profile);
      if (!stillWanted()) return;
      setStatus(describeStatus(answer));
      const suggested = suggestModel(answer);
      // 等答复的时候可能已经自己填了。
      if (model.current === "" && suggested) onPatch({ model: suggested });
    } catch (err) {
      if (!stillWanted()) return;
      setStatus(reason(err));
    } finally {
      if (stillWanted()) setChecking(false);
    }
  };

  useEffect(() => {
    if (!ollama) return;
    setStatus(null);
    // 地址是一个字一个字打进来的，停下来再问。
    const timer = window.setTimeout(() => void checkOllama(), 400);
    return () => {
      checks.current += 1;
      window.clearTimeout(timer);
      setChecking(false);
    };
    // 地址或账号变了，旧答复里的状态和推荐型号也作废。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ollama, profile.baseUrl, profile.keyTarget]);

  return (
    <div className="profile">
      <div className="profile-top">
        <label className="profile-default">
          <input type="radio" name="active-profile" checked={active} onChange={onActivate} />
          当前使用
        </label>
        {confirming ? (
          <button type="button" className="ghost-button danger" onClick={onRemove} onBlur={() => setConfirming(false)}>
            确认删除，连同存的密钥
          </button>
        ) : (
          <button
            type="button"
            className="icon-button"
            aria-label={`删除 ${profile.name}`}
            title="删除这个服务"
            onClick={() => setConfirming(true)}
          >
            <Trash2 size={15} aria-hidden="true" />
          </button>
        )}
      </div>

      <label className="field">
        <span>接口类型</span>
        <select value={profile.provider} onChange={(event) => changeProvider(event.target.value as Provider)}>
          {PROVIDER_PRESETS.map((item) => (
            <option key={item.provider} value={item.provider}>
              {item.label}
            </option>
          ))}
        </select>
      </label>
      <label className="field">
        <span>名称</span>
        <input type="text" value={profile.name} onChange={(event) => onPatch({ name: event.target.value })} />
      </label>

      {profile.provider === "compatible" && (
        <>
          <label className="field">
            <span>连接文件</span>
            <input
              type="text"
              value={profile.connectionFile}
              spellCheck={false}
              placeholder="可选，例如 %LOCALAPPDATA%\LocalModel\client.json"
              onChange={(event) => onPatch({ connectionFile: event.target.value })}
            />
          </label>
          <p className="field-note">
            填一个含 base_url 和 api_key 的 JSON 文件路径，地址和密钥就从它读，下面两项不用填。
          </p>
        </>
      )}

      {!fromFile && (
        <label className="field">
          <span>接口地址</span>
          <input
            type="text"
            value={profile.baseUrl}
            spellCheck={false}
            onChange={(event) => onPatch({ baseUrl: event.target.value })}
          />
        </label>
      )}
      {profile.provider === "compatible" && !fromFile && looksLikeOllama(profile.baseUrl) && (
        <p className="field-note">
          这是 Ollama 的地址。走兼容接口改不了上下文长度，默认可能只有 4096，几千字的原文会译到一半就断。
          <button
            type="button"
            className="link-button"
            onClick={() => onPatch({ provider: "ollama", baseUrl: profile.baseUrl.trim().replace(/\/v1\/?$/, "") })}
          >
            改用 Ollama 接口
          </button>
        </p>
      )}

      <div className="field">
        <span>模型名</span>
        <div className="field-row">
          <ModelPicker
            profiles={[profile]}
            current={profile}
            lists={lists}
            scopeNote="只改这个服务用的型号。"
            onPick={(_, model) => onPatch({ model })}
          />
          {ollama && (
            <button
              type="button"
              className="ghost-button"
              disabled={checking}
              title="看看 Ollama 现在的状态和装好的模型"
              onClick={() => {
                void checkOllama();
                void lists.refresh(profile);
              }}
            >
              <RefreshCw size={14} aria-hidden="true" />
              {checking ? "正在看…" : "刷新状态"}
            </button>
          )}
        </div>
      </div>

      {status && <p className="field-note">{status}</p>}

      <label className="field">
        <span>思考强度</span>
        <select value={profile.effort} onChange={(event) => onPatch({ effort: event.target.value as Effort })}>
          {EFFORT_OPTIONS.map((option) => (
            <option key={option.value} value={option.value}>
              {option.label}
            </option>
          ))}
        </select>
      </label>

      {(profile.provider === "openai" || profile.provider === "anthropic") && (
        <>
          <label className="field">
            <span>速度</span>
            <select
              value={profile.fast ? "fast" : "standard"}
              onChange={(event) => onPatch({ fast: event.target.value === "fast" })}
            >
              <option value="standard">普通</option>
              <option value="fast">Fast（出字更快，价格一般翻倍）</option>
            </select>
          </label>
          {profile.fast && profile.model && !hasFast(profile.provider, profile.model) && (
            <p className="field-note">{profile.model} 没有 Fast，会按普通速度请求。</p>
          )}
        </>
      )}

      {ollama && (
        <>
          <label className="field">
            <span>上下文</span>
            <select
              value={profile.context}
              onChange={(event) => onPatch({ context: Number(event.target.value) })}
            >
              {CONTEXT_OPTIONS.map((size) => (
                <option key={size} value={size}>
                  {size === 0 ? "按原文长短自动定" : size}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span>模型留多久</span>
            <select value={profile.keepAlive} onChange={(event) => onPatch({ keepAlive: event.target.value })}>
              {KEEP_ALIVE_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>
          <p className="field-note">留在显存里，下一次就不用等加载，但会一直占着显存。</p>
        </>
      )}

      {!fromFile && (
        <>
          <div className="field">
            <span>密钥</span>
            <div className="field-row">
              <input
                type="password"
                value={keyDraft}
                disabled={saving}
                placeholder={hasKey(profile) ? "已保存，要换就粘贴新的" : preset.keyHint}
                autoComplete="off"
                aria-label="密钥"
                onChange={(event) => setKeyDraft(event.target.value)}
                onBlur={(event) => {
                  if (!clearButton.current || event.relatedTarget !== clearButton.current) void changeKey("save");
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter") event.currentTarget.blur();
                }}
              />
              {profile.keyTarget && (
                <button ref={clearButton} type="button" className="ghost-button" disabled={saving} onClick={() => void changeKey("clear")}>
                  清除
                </button>
              )}
            </div>
          </div>
          <p className="field-note">
            {keyNote ?? (profile.keyTarget === "legacy"
              ? "旧版密钥没有记录用途，已暂停使用。请先核对接口和地址。"
              : profile.keyTarget && !hasKey(profile)
                ? "已存的密钥只用于原来的接口和地址。填新密钥会替换它。"
                : "密钥保存在 Windows 凭据库，只用于这个接口和地址。")}
          </p>
          {profile.keyTarget === "legacy" && !keyDraft && (
            <button type="button" className="link-button" disabled={saving} onClick={() => void changeKey("bind")}>
              确认将旧密钥用于 {preset.label}（{profile.baseUrl}）
            </button>
          )}
        </>
      )}
    </div>
  );
}

export function SettingsPanel({ settings, services, lists, inpainter, notice, onChange: update, onClose }: Props) {
  const onChange = (patch: Partial<Settings>) => update((current) => ({ ...current, ...patch }));

  const patchProfile = (id: string, patch: Partial<ModelProfile>) =>
    update((current) => ({
      ...current,
      profiles: current.profiles.map((profile) => (profile.id === id ? { ...profile, ...patch } : profile)),
      // 换了一家，原来选的图像模型就不对了，也不能默认把图片发给新的这家。
      redraw: patch.provider && current.redraw.profileId === id ? { profileId: null, model: "" } : current.redraw
    }));

  const addProfile = () => {
    const preset = PROVIDER_PRESETS[0];
    const id = `service-${Date.now().toString(36)}`;
    const profile: ModelProfile = {
      id,
      name: "新服务",
      provider: preset.provider,
      baseUrl: preset.baseUrl,
      model: preset.model,
      effort: preset.effort,
      fast: false,
      connectionFile: "",
      keepAlive: "",
      context: 0,
      keyTarget: null
    };
    update((current) => ({
      ...current,
      profiles: [...current.profiles, profile],
      activeProfileId: current.profiles.length === 0 ? id : current.activeProfileId
    }));
  };

  const removeProfile = (id: string) => {
    lists.forget(id);
    update((current) => {
      const profiles = current.profiles.filter((profile) => profile.id !== id);
      return {
        ...current,
        profiles,
        activeProfileId: current.activeProfileId === id ? (profiles[0]?.id ?? "") : current.activeProfileId,
        decision: current.decision.profileId === id ? { ...current.decision, profileId: null } : current.decision,
        redraw: current.redraw.profileId === id ? { ...current.redraw, profileId: null } : current.redraw
      };
    });
  };

  // 桌面版里面板盖住了主窗口的标题栏，它自己的标题条要能拖动窗口。
  const dragRegion = services.demo ? {} : { "data-tauri-drag-region": true };

  const deciders = settings.profiles.filter((profile) => decisionModelName(profile.provider) !== null);
  const decider = deciders.find((profile) => profile.id === settings.decision.profileId);
  const redrawers = settings.profiles.filter((profile) => REDRAW_MODELS[profile.provider] !== undefined);
  const redrawer = redrawers.find((profile) => profile.id === settings.redraw.profileId);

  return (
    <div className="settings" role="dialog" aria-label="设置">
      <header className="settings-head" {...dragRegion}>
        <h2 {...dragRegion}>设置</h2>
        <button type="button" className="icon-button" aria-label="关闭设置" title="关闭设置" onClick={onClose}>
          <X size={16} aria-hidden="true" />
        </button>
      </header>

      <div className="settings-body">
        <section className="settings-section">
          <h3>模型服务</h3>
          <p className="settings-help">
            OpenAI、Google、Anthropic 和 Ollama 各走自家的接口；LM Studio 和其他服务走 OpenAI 兼容接口。
          </p>

          {settings.profiles.map((profile) => (
            <ProfileCard
              key={profile.id}
              profile={profile}
              active={settings.activeProfileId === profile.id}
              services={services}
              lists={lists}
              onActivate={() => onChange({ activeProfileId: profile.id })}
              onPatch={(patch) => patchProfile(profile.id, patch)}
              onRemove={() => removeProfile(profile.id)}
            />
          ))}

          <button type="button" className="ghost-button" onClick={addProfile}>
            <Plus size={15} aria-hidden="true" />
            添加服务
          </button>
        </section>

        <section className="settings-section">
          <h3>翻译</h3>
          <label className="field">
            <span>默认译成</span>
            <select
              value={settings.target}
              onChange={(event) => onChange({ target: event.target.value as TargetLang })}
            >
              {TARGET_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.long}
                </option>
              ))}
            </select>
          </label>
        </section>

        <section className="settings-section">
          <h3>自动翻译</h3>
          <p className="settings-help">
            关着的，内容只放进原文框，按 Enter 才发给模型。开着的，超过 8000 字也会先等你确认。
          </p>
          <Toggle
            checked={settings.pasteOnSummon && settings.translateOnSummon}
            disabled={!settings.pasteOnSummon}
            label="呼出带入剪贴板内容后"
            hint={settings.pasteOnSummon ? `按 ${settings.hotkey} 呼出时。` : "要先打开下面的“呼出时带入剪贴板内容”。"}
            onChange={(translateOnSummon) => onChange({ translateOnSummon })}
          />
          {!services.demo && (
            <Toggle
              checked={settings.translateOnCapture}
              label="截图后"
              hint={`按 ${settings.ocrHotkey} 或点右上角的截图时。框的时候按住 Shift，只复制文字，不翻译。`}
              onChange={(translateOnCapture) => onChange({ translateOnCapture })}
            />
          )}
          <Toggle
            checked={settings.translateOnPaste}
            label={services.demo ? "粘贴后" : "粘贴文字，或者放进图片后"}
            hint={services.demo ? "往原文框里粘贴时。" : "图片粘贴、拖进来或打开都算。"}
            onChange={(translateOnPaste) => onChange({ translateOnPaste })}
          />
          <Toggle
            checked={settings.autoExplain}
            label="在原文里划选后，直接解释"
            hint="关着的时候，划选完要点一下“解释选中部分”才会请求模型。"
            onChange={(autoExplain) => onChange({ autoExplain })}
          />
        </section>

        {inpainter && (
          <section className="settings-section">
            <h3>图片翻译</h3>
            <p className="settings-help">
              原文来自图片时，译文下面可以切到“图片”，看直接换好文字的图。擦掉原文和写上译文都在本机做。
            </p>
            <div className="field">
              <span>补图模型</span>
              <div className="field-status">
                {inpainter.ready ? (
                  <>
                    <span>已装好</span>
                    <button type="button" className="link-button" onClick={inpainter.remove}>
                      删除
                    </button>
                  </>
                ) : (
                  inpainter.ready === false && <InpainterDownload inpainter={inpainter} />
                )}
              </div>
            </div>
            <p className="field-note">
              文字压在照片或花纹上时，用它照周围的样子把背景补上。它在本机的 CPU 上跑，一处要一两秒。不装也能用，只是那些地方会糊。
            </p>
            <label className="field">
              <span>模型重画</span>
              <select
                value={redrawer?.id ?? ""}
                onChange={(event) => {
                  const next = redrawers.find((profile) => profile.id === event.target.value);
                  const models = next && REDRAW_MODELS[next.provider];
                  onChange({ redraw: { profileId: next?.id ?? null, model: models?.[0] ?? "" } });
                }}
              >
                <option value="">不用</option>
                {redrawers.map((profile) => (
                  <option key={profile.id} value={profile.id}>
                    {profile.name}
                  </option>
                ))}
              </select>
            </label>
            {redrawer && (
              <label className="field">
                <span>图像模型</span>
                <input
                  type="text"
                  list="redraw-models"
                  spellCheck={false}
                  value={settings.redraw.model}
                  onChange={(event) => onChange({ redraw: { ...settings.redraw, model: event.target.value } })}
                />
                <datalist id="redraw-models">
                  {REDRAW_MODELS[redrawer.provider]?.map((model) => <option key={model} value={model} />)}
                </datalist>
              </label>
            )}
            <p className="field-note">
              让 OpenAI 或 Google 的图像模型照着译文重画整张图，艺术字和复杂的背景会更自然。选了服务，译图下面才有“模型重画”的按钮，点了才会把整张图发出去，按张收费。
            </p>
            {redrawer && !hasKey(redrawer) && <p className="field-note">{redrawer.name} 还没有填密钥，填好之前用不了。</p>}
          </section>
        )}

        <section className="settings-section">
          <h3>词条还是整段</h3>
          <p className="settings-help">
            一个词当词条，多行、很长或带句末标点的当整段，这些按规则直接定。夹在中间的短语和短句规则容易判错，可以交给决策模型；输入框左下角随时能手动改。
          </p>
          <label className="toggle">
            <input
              type="checkbox"
              checked={settings.decision.enabled}
              onChange={(event) =>
                onChange({
                  decision: {
                    enabled: event.target.checked,
                    profileId: settings.decision.profileId ?? deciders[0]?.id ?? null
                  }
                })
              }
            />
            <span>
              拿不准时先问决策模型
              <small>
                只有 OpenAI 和 Google 有决策模型。开着的时候，拿不准的那段输入会先发给下面选的服务，哪怕当前用的是本地模型。
              </small>
            </span>
          </label>
          {settings.decision.enabled && (
            <>
              <label className="field">
                <span>用哪家的</span>
                <select
                  value={decider?.id ?? ""}
                  onChange={(event) =>
                    onChange({ decision: { ...settings.decision, profileId: event.target.value || null } })
                  }
                >
                  {!decider && <option value="">还没选</option>}
                  {deciders.map((profile) => (
                    <option key={profile.id} value={profile.id}>
                      {profile.name}（{decisionModelName(profile.provider)}）
                    </option>
                  ))}
                </select>
              </label>
              {deciders.length === 0 && (
                <p className="field-note">上面还没有 OpenAI 或 Google 的服务，决策模型用不了。</p>
              )}
              {decider && !hasKey(decider) && (
                <p className="field-note">{decider.name} 还没有填密钥，填好之前按规则判断。</p>
              )}
            </>
          )}
        </section>

        <section className="settings-section">
          <h3>快捷键和窗口</h3>
          <div className="field">
            <span>呼出窗口</span>
            <HotkeyField name="呼出的快捷键" value={settings.hotkey} onChange={(hotkey) => onChange({ hotkey })} />
          </div>
          {!services.demo && (
            <div className="field">
              <span>截图翻译</span>
              <HotkeyField
                name="截图翻译的快捷键"
                value={settings.ocrHotkey}
                onChange={(ocrHotkey) => onChange({ ocrHotkey })}
              />
            </div>
          )}
          {notice && <p className="field-note field-warning">{notice}</p>}
          <Toggle
            checked={settings.pasteOnSummon}
            label="呼出时带入剪贴板内容"
            hint={`${services.demo ? "" : "剪贴板里是图片，就先认出上面的字。"}关着的时候，呼出只是把窗口叫到前面。窗口在前面时再按一次快捷键，会收回托盘。`}
            onChange={(pasteOnSummon) => onChange({ pasteOnSummon })}
          />
          <div className="field field-gap">
            <span>窗口版式</span>
            <div className="segmented small" role="group" aria-label="窗口版式">
              {(["wide", "compact"] as const).map((layout) => (
                <button
                  key={layout}
                  type="button"
                  className={settings.layout === layout ? "on" : undefined}
                  aria-pressed={settings.layout === layout}
                  onClick={() => onChange({ layout })}
                >
                  {layout === "wide" ? "左右两栏" : "上下叠放"}
                </button>
              ))}
            </div>
          </div>
        </section>

        <p className="settings-foot">
          {services.demo
            ? "Demo：这里的改动只在本页有效，刷新就没了；密钥和模型列表也不会真的保存或请求。"
            : "设置改了就自动保存。"}
        </p>
      </div>
    </div>
  );
}
