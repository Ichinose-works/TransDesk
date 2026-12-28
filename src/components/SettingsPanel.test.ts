import { describe, expect, it } from "vitest";
import { comboFromEvent } from "./SettingsPanel";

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
