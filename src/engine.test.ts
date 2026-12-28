import { describe, expect, it } from "vitest";
import { detectMode, guessMode, quickMode } from "./engine";

describe("quickMode：规则只定明摆着的情况", () => {
  it("一个词是词条，带点的缩写也是", () => {
    expect(quickMode("table")).toBe("entry");
    expect(quickMode("  e.g.  ")).toBe("entry");
    expect(quickMode("译")).toBe("entry");
    expect(quickMode("搁置")).toBe("entry");
  });

  it("多行、很长、带句末标点的是整段", () => {
    expect(quickMode("first line\nsecond line")).toBe("translate");
    expect(quickMode("Mind the gap.")).toBe("translate");
    expect(quickMode("Is it done?")).toBe("translate");
    expect(quickMode("The board voted to table the proposal until the new figures come in")).toBe("translate");
    expect(quickMode("今天天气不错。")).toBe("translate");
    expect(quickMode("这是一段没有标点但是明显很长很长很长很长很长很长的中文输入内容")).toBe("translate");
  });

  it("夹在中间的短语和短句拿不准", () => {
    expect(quickMode("Mind the gap")).toBe("unsure");
    expect(quickMode("once in a blue moon")).toBe("unsure");
    expect(quickMode("break down")).toBe("unsure");
    expect(quickMode("不到长城非好汉")).toBe("unsure");
    expect(quickMode("一朝被蛇咬，十年怕井绳")).toBe("unsure");
  });
});

describe("guessMode：拿不准时按长短猜", () => {
  it("不超过 4 个词或 6 个字当词条", () => {
    expect(guessMode("break down")).toBe("entry");
    expect(guessMode("Mind the gap")).toBe("entry");
    expect(guessMode("画蛇添足")).toBe("entry");
  });

  it("再长就当整段", () => {
    expect(guessMode("once in a blue moon")).toBe("translate");
    expect(guessMode("不到长城非好汉")).toBe("translate");
  });
});

describe("detectMode：只靠规则的最终判断", () => {
  it("空输入单独算一种", () => {
    expect(detectMode("   ")).toBe("empty");
  });

  it("样例里的三种内容判断不变", () => {
    expect(detectMode("table")).toBe("entry");
    expect(detectMode("break down")).toBe("entry");
    expect(detectMode("The board voted to table the proposal. It was close.")).toBe("translate");
  });
});
