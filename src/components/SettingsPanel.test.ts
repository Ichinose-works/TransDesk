import { describe, expect, it } from "vitest";
import { comboFromEvent } from "./SettingsPanel";
import { defaultProfiles, hasKey, lacksKey } from "./labels";

it("改接口或地址就不再提示已存密钥，切回原地址仍能用；旧版密钥要先确认", () => {
  const cloud = defaultProfiles()[0];
  const saved = { ...cloud, keyTarget: { provider: cloud.provider, baseUrl: cloud.baseUrl } };
  expect(hasKey({ ...saved, baseUrl: ` ${cloud.baseUrl}/ ` })).toBe(true);
  expect(lacksKey({ ...saved, baseUrl: `${cloud.baseUrl}/other` })).toBe(true);
  expect(lacksKey({ ...saved, provider: "google" })).toBe(true);
  expect(lacksKey({ ...saved, keyTarget: "legacy" })).toBe(true);
  const local = { ...saved, provider: "ollama" as const };
  expect(hasKey(local)).toBe(false);
  expect(lacksKey(local)).toBe(false);
  expect(hasKey({ ...local, provider: cloud.provider })).toBe(true);
});

it("清空连接文件或改用云端，文件不再算作已保存的密钥", () => {
  const file = { ...defaultProfiles()[0], provider: "compatible" as const, connectionFile: "fixture.json" };
  expect(hasKey(file)).toBe(true);
  expect(hasKey({ ...file, connectionFile: "" })).toBe(false);
  expect(lacksKey({ ...file, provider: "openai", connectionFile: "" })).toBe(true);
});

const press = (code: string, mods: Partial<{ ctrlKey: boolean; altKey: boolean; shiftKey: boolean }> = {}) =>
  comboFromEvent({ ctrlKey: false, altKey: false, shiftKey: false, code, ...mods });

describe("comboFromEvent：把按键变成快捷键写法", () => {
  it("修饰键按固定顺序写在前面", () => {
    expect(press("KeyX", { ctrlKey: true, altKey: true })).toBe("Ctrl+Alt+X");
    expect(press("Digit1", { shiftKey: true, ctrlKey: true })).toBe("Ctrl+Shift+1");
    expect(press("F2", { altKey: true })).toBe("Alt+F2");
    expect(press("Space", { ctrlKey: true, altKey: true })).toBe("Ctrl+Alt+Space");
  });

  it("没带 Ctrl 或 Alt 的不算，免得把普通打字抢走", () => {
    expect(press("KeyX")).toBeNull();
    expect(press("KeyX", { shiftKey: true })).toBeNull();
  });

  it("只按了修饰键、或者不认识的键，不算", () => {
    expect(press("ControlLeft", { ctrlKey: true })).toBeNull();
    expect(press("Escape", { ctrlKey: true })).toBeNull();
  });
});
