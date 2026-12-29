import { isOwnService } from "./catalog";
import type { ModelInfo, ModelListing, ModelProfile } from "../types";

export interface ListState {
  /** null 是还没拿到过。 */
  models: ModelInfo[] | null;
  /** 什么时候拿到的，毫秒。 */
  at: number;
  loading: boolean;
  error: string | null;
}

interface Source {
  /** 这个服务现在连的是哪个账号，不联网。 */
  modelScope(profile: ModelProfile): Promise<string>;
  listModels(profile: ModelProfile): Promise<ModelListing>;
}

interface Slot {
  profileId: string;
  scope: string | null;
  state: ListState;
  request: Promise<void> | null;
}

const EMPTY: ListState = { models: null, at: 0, loading: false, error: null };
const PREFIX = "transdesk.models.";
const MINUTE = 60_000;

const storageKey = (profileId: string) => PREFIX + profileId;

/** 本机的模型说装就装，隔一分钟就再看一眼；云端半天看一次。 */
const freshFor = (profile: ModelProfile) => (isOwnService(profile.provider) ? MINUTE : 12 * 60 * MINUTE);

const slotKey = (profile: ModelProfile) =>
  JSON.stringify([profile.id, profile.provider, profile.baseUrl.trim(), profile.connectionFile.trim()]);

const reason = (err: unknown) => (typeof err === "string" ? err : err instanceof Error ? err.message : "未知原因");

/**
 * 各个服务的模型列表。先给上次存着的，过期了再到后台更新；更新失败，旧的照用。
 *
 * 每个“服务加地址”各占一格，所以改了地址以后，旧地址迟到的回答写不进新的一格。
 * 格子里再记着账号（scope），换了密钥就清空重来。存进本机的只有型号信息和 scope，没有密钥。
 */
export class ModelLists {
  private slots = new Map<string, Slot>();
  /** 每个服务最近用的那一格。只有它能写进本机存储。 */
  private latest = new Map<string, Slot>();
  private listeners = new Set<() => void>();
  private version = 0;
  /** forget 过几次。打开着的选择器看到它变了，就重新取一遍。 */
  forgotten = 0;

  constructor(
    private source: Source,
    private storage: () => Pick<Storage, "getItem" | "setItem" | "removeItem"> | null,
    private now: () => number = Date.now
  ) {}

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  snapshot = () => this.version;

  get(profile: ModelProfile): ListState {
    return this.slots.get(slotKey(profile))?.state ?? EMPTY;
  }

  /** 只取本机存着的，不联网。 */
  async restore(profile: ModelProfile): Promise<Slot | null> {
    const key = slotKey(profile);
    const slot = this.slots.get(key) ?? { profileId: profile.id, scope: null, state: EMPTY, request: null };
    this.slots.set(key, slot);
    this.latest.set(profile.id, slot);
    try {
      const scope = await this.source.modelScope(profile);
      if (slot.scope !== scope) {
        slot.scope = scope;
        slot.request = null;
        this.update(slot, { ...EMPTY, ...this.load(profile.id, scope) });
      }
      return slot;
    } catch (err) {
      // 连是哪个账号都不知道，存着的也不能用。
      slot.scope = null;
      slot.request = null;
      this.update(slot, { ...EMPTY, error: reason(err) });
      return null;
    }
  }

  /** 打开列表时用：有存着的先给，没有或者过期了才联网。 */
  async open(profile: ModelProfile): Promise<void> {
    const slot = await this.restore(profile);
    if (!slot) return;
    if (slot.state.models === null || this.now() - slot.state.at > freshFor(profile)) await this.fetch(profile, slot);
  }

  async refresh(profile: ModelProfile): Promise<void> {
    const slot = await this.restore(profile);
    if (slot) await this.fetch(profile, slot);
  }

  /** 服务删掉了，或者密钥换了、清除了：内存里和存着的列表都不留，还在路上的回答也不再有地方可写。 */
  forget(profileId: string) {
    for (const [key, slot] of this.slots) if (slot.profileId === profileId) this.slots.delete(key);
    this.latest.delete(profileId);
    try {
      this.storage()?.removeItem(storageKey(profileId));
    } catch {
      // 存储用不了就没有东西可删。
    }
    this.forgotten += 1;
    this.changed();
  }

  private fetch(profile: ModelProfile, slot: Slot): Promise<void> {
    // 同一格已经在取了就等那一次。
    slot.request ??= this.request(profile, slot);
    return slot.request;
  }

  private async request(profile: ModelProfile, slot: Slot): Promise<void> {
    const asked = slot.scope;
    this.update(slot, { ...slot.state, loading: true, error: null });
    try {
      const { scope, models } = await this.source.listModels(profile);
      if (slot.scope !== asked) return;
      const at = this.now();
      slot.scope = scope;
      slot.request = null;
      this.update(slot, { models, at, loading: false, error: null });
      if (this.latest.get(profile.id) === slot) this.save(profile.id, { scope, at, models });
    } catch (err) {
      if (slot.scope !== asked) return;
      slot.request = null;
      this.update(slot, { ...slot.state, loading: false, error: reason(err) });
    }
  }

  private update(slot: Slot, state: ListState) {
    slot.state = state;
    this.changed();
  }

  private changed() {
    this.version += 1;
    this.listeners.forEach((listener) => listener());
  }

  private load(profileId: string, scope: string): Pick<ListState, "models" | "at"> | null {
    try {
      const saved = JSON.parse(this.storage()?.getItem(storageKey(profileId)) ?? "null");
      if (saved?.scope !== scope || typeof saved.at !== "number" || !Array.isArray(saved.models)) return null;
      return { models: saved.models, at: saved.at };
    } catch {
      return null;
    }
  }

  private save(profileId: string, saved: { scope: string; at: number; models: ModelInfo[] }) {
    try {
      this.storage()?.setItem(storageKey(profileId), JSON.stringify(saved));
    } catch {
      // 存不下就只留在内存里，下次再取。
    }
  }
}
