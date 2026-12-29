import { useState } from "react";
import { TranslatorWindow } from "../components/TranslatorWindow";
import type { Settings, SettingsServices } from "../types";
import { NoSampleError, fakeEngine, sampleHints } from "./fakeEngine";
import { SAMPLE_CLIPBOARD, SAMPLE_MODELS, SAMPLE_SETTINGS } from "./sampleData";

const isDemoGap = (err: unknown) => err instanceof NoSampleError;

/** Demo 里不存密钥，模型列表也是写好的。 */
const demoServices: SettingsServices = {
  demo: true,
  async saveKey(profile) {
    return { provider: profile.provider, baseUrl: profile.baseUrl.trim().replace(/\/+$/, "") };
  },
  async bindLegacyKey() {
    throw new Error("示例没有旧版密钥。");
  },
  async deleteKey() {},
  async listModels(profile) {
    await new Promise((resolve) => window.setTimeout(resolve, 500));
    return { scope: profile.provider, models: SAMPLE_MODELS[profile.provider] ?? [] };
  },
  async modelScope(profile) {
    return profile.provider;
  },
  async ollamaStatus() {
    return { version: "（样例）", models: [{ name: "sample-local-model", size: 6e9 }], loaded: [] };
  }
};

/**
 * Demo 舞台，只在浏览器里出现：上面一条是 Demo 专用的控制条（模拟「先复制、再按快捷键」和托盘），
 * 下面是应用窗口本身。窗口用样例数据，不接模型。桌面版走 src/desktop/DesktopApp.tsx。
 */
export default function DemoApp() {
  const [settings, setSettings] = useState<Settings>(SAMPLE_SETTINGS);
  const [visible, setVisible] = useState(true);
  const [incoming, setIncoming] = useState<{ id: number; text: string } | null>(null);
  const [lastClip, setLastClip] = useState<string | null>(null);

  const summon = (clip: { id: string; text: string }) => {
    setVisible(true);
    setLastClip(clip.id);
    if (settings.pasteOnSummon) setIncoming((prev) => ({ id: (prev?.id ?? 0) + 1, text: clip.text }));
  };

  return (
    <div className="stage">
      <header className="demo-bar">
        <div className="demo-title">
          <strong>TransDesk Demo</strong>
          <span>样例数据，没有接模型。接了模型的是桌面版。</span>
        </div>

        <div className="demo-row">
          <span className="demo-label">
            模拟：复制一种内容，再按 <kbd>{settings.hotkey}</kbd>
          </span>
          <div className="demo-buttons">
            {SAMPLE_CLIPBOARD.map((clip) => (
              <button
                key={clip.id}
                type="button"
                className={`demo-button${lastClip === clip.id ? " on" : ""}`}
                onClick={() => summon(clip)}
              >
                {clip.label}
              </button>
            ))}
          </div>
        </div>

        <div className="demo-row">
          <span className="demo-tip">
            一段英文译完后，在原文里划选带虚线的词，再点“解释选中部分”。窗口右上角可以切换左右两栏和上下叠放。
          </span>
        </div>
      </header>

      <main className="desk" data-size={settings.layout}>
        <div hidden={!visible} className="desk-slot">
          <TranslatorWindow
            engine={fakeEngine}
            settings={settings}
            onSettingsChange={setSettings}
            services={demoServices}
            incoming={incoming}
            onHide={() => setVisible(false)}
            onCopy={(text) => navigator.clipboard.writeText(text)}
            hintsFor={sampleHints}
            isDemoGap={isDemoGap}
          />
        </div>
        {!visible && (
          <div className="tray-note">
            <p>窗口已经收到托盘，里面的内容还在。</p>
            <p>点上面的样例模拟快捷键呼出，或者直接从托盘打开。</p>
            <button type="button" className="ghost-button" onClick={() => setVisible(true)}>
              从托盘打开
            </button>
          </div>
        )}
      </main>
    </div>
  );
}
