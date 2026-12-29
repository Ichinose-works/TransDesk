import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { TranslatorWindow, type IncomingPicture } from "../components/TranslatorWindow";
import { defaultProfiles, hasKey } from "../components/labels";
import { suggestModel } from "../components/ollama";
import type { Layout, ModelProfile, Settings, SettingsServices } from "../types";
import { tauriEngine } from "./tauriEngine";
import { tauriOcr } from "./tauriOcr";
import { tauriPicture } from "./tauriPicture";

interface Bootstrap {
  settings: Settings;
  /** 配置文件还不存在，是第一次运行。 */
  firstRun: boolean;
  /** 启动时要让作者看到的问题，比如快捷键注册不了。 */
  notice: string | null;
}

interface SaveResult {
  notice: string | null;
}

const SAVE_DELAY = 300;

const services: SettingsServices = {
  demo: false,
  saveKey: (profile, key) => invoke("set_profile_key", { profile, key }),
  bindLegacyKey: (profile) => invoke("bind_legacy_key", { profile }),
  deleteKey: (profileId) => invoke("delete_profile_key", { profileId }),
  listModels: (profile) => invoke("list_models", { profile }),
  modelScope: (profile) => invoke("model_scope", { profile }),
  ollamaStatus: (profile) => invoke("ollama_status", { profile })
};

/** 桌面版：设置读写、托盘和快捷键都在 Tauri 后端，这里只负责把它们接到主窗口上。 */
export default function DesktopApp() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [incoming, setIncoming] = useState<{ id: number; text: string } | null>(null);
  const [picture, setPicture] = useState<IncomingPicture | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [fatal, setFatal] = useState<string | null>(null);
  const saveTimer = useRef<number | undefined>(undefined);
  const layout = useRef<Layout | null>(null);
  const latest = useRef<Settings | null>(null);
  latest.current = settings;

  useEffect(() => {
    let alive = true;
    invoke<Bootstrap>("load_settings")
      .then((boot) => {
        if (!alive) return;
        let next = boot.settings;
        if (boot.firstRun && next.profiles.length === 0) {
          const profiles = defaultProfiles();
          next = { ...next, profiles, activeProfileId: profiles[0].id };
          void invoke<SaveResult>("save_settings", { settings: next }).catch(() => undefined);
          latest.current = next;
          void findOllama(profiles);
        }
        layout.current = next.layout;
        setSettings(next);
        setNotice(boot.notice);
      })
      .catch((err: unknown) => {
        if (alive) setFatal(String(err));
      });
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    const off = listen<{ text: string | null }>("transdesk-summon", (event) => {
      const text = event.payload.text;
      if (typeof text === "string" && text.trim() !== "") {
        setIncoming((prev) => ({ id: (prev?.id ?? 0) + 1, text }));
      }
    });
    return () => {
      void off.then((stop) => stop());
    };
  }, []);

  useEffect(() => {
    const offs = [
      listen<{ problem: string | null }>("transdesk-capture", ({ payload }) => {
        setPicture((prev) => ({ id: (prev?.id ?? 0) + 1, from: "capture", problem: payload.problem }));
      }),
      listen<{ fingerprint: string }>("transdesk-clipboard-image", ({ payload }) => {
        setPicture((prev) => ({ id: (prev?.id ?? 0) + 1, from: "clipboard", fingerprint: payload.fingerprint }));
      })
    ];
    return () => {
      for (const off of offs) void off.then((stop) => stop());
    };
  }, []);

  /** 第一次运行时看看本机有没有 Ollama。有就填好模型；还没有别的密钥，就直接用它。 */
  const findOllama = async (profiles: ModelProfile[]) => {
    const local = profiles.find((profile) => profile.provider === "ollama");
    const status = local && (await services.ollamaStatus(local).catch(() => null));
    const model = status && suggestModel(status);
    const current = latest.current;
    if (!local || !model || !current) return;
    // 等答复的时候可能已经自己选了。
    const now = current.profiles.find((profile) => profile.id === local.id);
    if (!now || now.model || now.provider !== local.provider || now.baseUrl !== local.baseUrl || now.keyTarget) return;
    const active = current.profiles.find((profile) => profile.id === current.activeProfileId);
    change(
      {
        ...current,
        profiles: current.profiles.map((profile) => (profile.id === local.id ? { ...profile, model } : profile)),
        activeProfileId: active && hasKey(active) ? current.activeProfileId : local.id
      },
      true
    );
  };

  /** keepNotice：不是用户自己改的设置，启动时的提示还没看到，存好以后别动它。 */
  const change = (next: Settings, keepNotice = false) => {
    setSettings(next);
    if (next.layout !== layout.current) {
      layout.current = next.layout;
      void invoke("set_layout", { layout: next.layout }).catch(() => undefined);
    }
    window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      invoke<SaveResult>("save_settings", { settings: next })
        .then((result) => {
          if (!keepNotice) setNotice(result.notice);
        })
        .catch((err: unknown) => setNotice(`设置没存上：${String(err)}`));
    }, SAVE_DELAY);
  };

  if (fatal) {
    return (
      <div className="boot-note">
        <p>TransDesk 没能读出设置。</p>
        <p>{fatal}</p>
      </div>
    );
  }
  if (!settings) return <div className="boot-note" />;

  return (
    <TranslatorWindow
      engine={tauriEngine}
      settings={settings}
      onSettingsChange={(next) => change(next)}
      services={services}
      incoming={incoming}
      ocr={tauriOcr}
      pictures={tauriPicture}
      picture={picture}
      onHide={() => void invoke("hide_window")}
      onCopy={(text) => invoke("copy_text", { text })}
      notice={notice}
      desktop
    />
  );
}
