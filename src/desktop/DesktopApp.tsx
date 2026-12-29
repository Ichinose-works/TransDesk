import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { TranslatorWindow } from "../components/TranslatorWindow";
import { defaultProfiles } from "../components/labels";
import type { Layout, Settings, SettingsServices } from "../types";
import { tauriEngine } from "./tauriEngine";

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
  saveKey: (profileId, key) => invoke("set_profile_key", { profileId, key }),
  deleteKey: (profileId) => invoke("delete_profile_key", { profileId }),
  listModels: (profile) => invoke("list_models", { profile }),
  modelScope: (profile) => invoke("model_scope", { profile })
};

/** 桌面版：设置读写、托盘和快捷键都在 Tauri 后端，这里只负责把它们接到主窗口上。 */
export default function DesktopApp() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [incoming, setIncoming] = useState<{ id: number; text: string } | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [fatal, setFatal] = useState<string | null>(null);
  const saveTimer = useRef<number | undefined>(undefined);
  const layout = useRef<Layout | null>(null);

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

  const change = (next: Settings) => {
    setSettings(next);
    if (next.layout !== layout.current) {
      layout.current = next.layout;
      void invoke("set_layout", { layout: next.layout }).catch(() => undefined);
    }
    window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      invoke<SaveResult>("save_settings", { settings: next })
        .then((result) => setNotice(result.notice))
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
      onSettingsChange={change}
      services={services}
      incoming={incoming}
      onHide={() => void invoke("hide_window")}
      onCopy={(text) => invoke("copy_text", { text })}
      notice={notice}
      desktop
    />
  );
}
