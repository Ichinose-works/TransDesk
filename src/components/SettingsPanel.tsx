import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { Plus, RefreshCw, Trash2, X } from "lucide-react";
import type { Effort, ModelProfile, Provider, Settings, SettingsServices, TargetLang } from "../types";
import {
  CONTEXT_OPTIONS,
  EFFORT_OPTIONS,
  KEEP_ALIVE_OPTIONS,
  PROVIDER_PRESETS,
  TARGET_OPTIONS,
  decisionModelName,
  presetFor
} from "./labels";
import { describeStatus, looksLikeOllama, suggestModel } from "./ollama";

interface Props {
  settings: Settings;
  services: SettingsServices;
  notice?: string | null;
  onChange(next: Settings): void;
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

function reason(err: unknown): string {
  if (typeof err === "string") return err;
  return err instanceof Error ? err.message : "未知原因";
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
  onActivate(): void;
  onPatch(patch: Partial<ModelProfile>): void;
  onRemove(): void;
}) {
  const { profile, active, services, onActivate, onPatch, onRemove } = props;
  const [keyDraft, setKeyDraft] = useState("");
  const [keyNote, setKeyNote] = useState<string | null>(null);
  const [models, setModels] = useState<string[]>([]);
  const [modelNote, setModelNote] = useState<string | null>(null);
  const [loadingModels, setLoadingModels] = useState(false);
  const [confirming, setConfirming] = useState(false);

  const preset = presetFor(profile.provider);
  const fromFile = profile.connectionFile.trim() !== "";
  const listId = `models-${profile.id}`;
  const ollama = profile.provider === "ollama";
  const model = useRef(profile.model);
  model.current = profile.model;
  /** 问到第几次了。换了地址或接口类型、又问了一次，之前那次的答复就不要了。 */
  const checks = useRef(0);

  const changeProvider = (provider: Provider) => {
    const next = presetFor(provider);
    // 换接口类型时，地址、模型名和思考强度跟着换成那一类的预填值。
    onPatch({
      provider,
      baseUrl: next.baseUrl,
      model: next.model,
      effort: next.effort,
      connectionFile: "",
      keepAlive: "",
      context: 0
    });
    setModels([]);
    setModelNote(null);
  };

  const saveKey = async () => {
    const key = keyDraft.trim();
    if (!key) return;
    try {
      await services.saveKey(profile.id, key);
      setKeyDraft("");
      setKeyNote("密钥已存进 Windows 凭据库。");
      onPatch({ hasKey: true });
    } catch (err) {
      setKeyNote(`密钥没存上：${reason(err)}`);
    }
  };

  const removeKey = async () => {
    try {
      await services.deleteKey(profile.id);
      setKeyNote("密钥已清除。");
      onPatch({ hasKey: false });
    } catch (err) {
      setKeyNote(`密钥没清掉：${reason(err)}`);
    }
  };

  /** 问 Ollama 开着没有、装了什么。不用密钥，所以打开设置就问，不等人点。 */
  const checkOllama = async () => {
    const check = (checks.current += 1);
    const stillWanted = () => checks.current === check;
    setLoadingModels(true);
    try {
      const status = await services.ollamaStatus(profile);
      if (!stillWanted()) return;
      setModels(status.models.map((model) => model.name));
      setModelNote(describeStatus(status));
      const suggested = suggestModel(status);
      // 等答复的时候可能已经自己填了。
      if (model.current === "" && suggested) onPatch({ model: suggested });
    } catch (err) {
      if (!stillWanted()) return;
      setModels([]);
      setModelNote(reason(err));
    } finally {
      if (stillWanted()) setLoadingModels(false);
    }
  };

  useEffect(() => {
    if (!ollama) return;
    // 地址是一个字一个字打进来的，停下来再问。
    const timer = window.setTimeout(() => void checkOllama(), 400);
    return () => {
      checks.current += 1;
      window.clearTimeout(timer);
      setLoadingModels(false);
    };
    // 只在换了地址时重新问。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ollama, profile.baseUrl]);

  const refreshModels = async () => {
    if (ollama) return checkOllama();
    setLoadingModels(true);
    setModelNote(null);
    try {
      const found = await services.listModels(profile);
      setModels(found);
      setModelNote(found.length > 0 ? `拿到 ${found.length} 个模型，点模型名的输入框可以选。` : "服务没有返回可用的模型。");
    } catch (err) {
      setModelNote(`没拿到模型列表：${reason(err)}`);
    } finally {
      setLoadingModels(false);
    }
  };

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
          {ollama && models.length > 0 ? (
            <select
              value={profile.model}
              aria-label="模型名"
              onChange={(event) => onPatch({ model: event.target.value })}
            >
              {!models.includes(profile.model) && (
                <option value={profile.model}>{profile.model ? `${profile.model}（没有安装）` : "还没选"}</option>
              )}
              {models.map((name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ))}
            </select>
          ) : (
            <input
              type="text"
              value={profile.model}
              spellCheck={false}
              list={listId}
              aria-label="模型名"
              onChange={(event) => onPatch({ model: event.target.value })}
            />
          )}
          <button
            type="button"
            className="ghost-button"
            disabled={loadingModels}
            title={ollama ? "看看 Ollama 现在的状态和装好的模型" : "向这个服务要一份可用模型的列表"}
            onClick={refreshModels}
          >
            <RefreshCw size={14} aria-hidden="true" />
            {loadingModels ? "正在取…" : "刷新列表"}
          </button>
        </div>
        <datalist id={listId}>
          {models.map((name) => (
            <option key={name} value={name} />
          ))}
        </datalist>
      </div>
      {modelNote && <p className="field-note">{modelNote}</p>}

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
                placeholder={profile.hasKey ? "已保存，要换就粘贴新的" : preset.keyHint}
                autoComplete="off"
                aria-label="密钥"
                onChange={(event) => setKeyDraft(event.target.value)}
                onBlur={saveKey}
                onKeyDown={(event) => {
                  if (event.key === "Enter") void saveKey();
                }}
              />
              {profile.hasKey && (
                <button type="button" className="ghost-button" onClick={removeKey}>
                  清除
                </button>
              )}
            </div>
          </div>
          <p className="field-note">{keyNote ?? "密钥存进 Windows 凭据库，不写进配置文件。"}</p>
        </>
      )}
    </div>
  );
}

export function SettingsPanel({ settings, services, notice, onChange: emit, onClose }: Props) {
  // 存密钥这类改动要等后端答复才落下来，其间别处可能又改了设置。
  // 所以每次都在最新的那份上改，不用渲染时拿到的旧值，免得把中间的改动盖回去。
  const latest = useRef(settings);
  latest.current = settings;
  const update = (change: (current: Settings) => Settings) => {
    const next = change(latest.current);
    latest.current = next;
    emit(next);
  };
  const onChange = (patch: Partial<Settings>) => update((current) => ({ ...current, ...patch }));

  const patchProfile = (id: string, patch: Partial<ModelProfile>) =>
    update((current) => ({
      ...current,
      profiles: current.profiles.map((profile) => (profile.id === id ? { ...profile, ...patch } : profile))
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
      connectionFile: "",
      keepAlive: "",
      context: 0,
      hasKey: false
    };
    update((current) => ({
      ...current,
      profiles: [...current.profiles, profile],
      activeProfileId: current.profiles.length === 0 ? id : current.activeProfileId
    }));
  };

  const removeProfile = (id: string) => {
    update((current) => {
      const profiles = current.profiles.filter((profile) => profile.id !== id);
      return {
        ...current,
        profiles,
        activeProfileId: current.activeProfileId === id ? (profiles[0]?.id ?? "") : current.activeProfileId,
        decision: current.decision.profileId === id ? { ...current.decision, profileId: null } : current.decision
      };
    });
  };

  // 桌面版里面板盖住了主窗口的标题栏，它自己的标题条要能拖动窗口。
  const dragRegion = services.demo ? {} : { "data-tauri-drag-region": true };

  const deciders = settings.profiles.filter((profile) => decisionModelName(profile.provider) !== null);
  const decider = deciders.find((profile) => profile.id === settings.decision.profileId);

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
              {decider && !decider.hasKey && (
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
