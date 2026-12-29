import { describe, expect, it } from "vitest";
import { chunks, fit, fitColumns, type Measure, type Room } from "./fit";

/** 汉字宽 1，其他宽 0.5。 */
const measure: Measure = (text) => [...text].reduce((sum, char) => sum + (char > "\u2e80" ? 1 : 0.5), 0);
const room: Room = { size: 20, width: 100, height: 20, extra: 0, below: 0, leading: 1.25 };

it("chunks never leave closing punctuation at the start of a line", () => {
  expect(chunks("去水边，带上（纸）船。OK, go!")).toEqual(["去", "水", "边，", "带", "上", "（纸）", "船。", "OK, ", "go!"]);
});

describe("fit", () => {
  it("keeps the original size when the text fits", () => {
    expect(fit("水边小屋", room, measure)).toMatchObject({ size: 20, lines: ["水边小屋"], below: false });
  });

  it("takes the free space beside the text before shrinking", () => {
    const text = "一二三四五六七八";
    expect(fit(text, { ...room, extra: 80 }, measure)).toMatchObject({ size: 20, lines: [text] });
    const squeezed = fit(text, room, measure);
    expect(squeezed.lines).toEqual([text]);
    expect(squeezed.size).toBeLessThan(14);
    expect(squeezed.width).toBeLessThanOrEqual(104);
  });

  it("wraps into the free space below before shrinking a lot", () => {
    const wrapped = fit("一二三四五六七八", { ...room, below: 40 }, measure);
    expect(wrapped).toMatchObject({ size: 20, below: true });
    expect(wrapped.lines).toHaveLength(2);
  });

  it("breaks a word only when nothing else works", () => {
    expect(fit("internationalization", { ...room, height: 100 }, measure).lines).toEqual(["internationalization"]);
    const broken = fit("x".repeat(300), room, measure);
    expect(broken.lines.length).toBeGreaterThan(1);
    expect(broken.lines.join("")).toBe("x".repeat(300));
  });
});

it("fitColumns fills columns and shrinks when there are too many", () => {
  expect(fitColumns("灯塔的灯光灭了。", 20, 60, 80, 1.2)).toEqual({
    size: 20,
    columns: [
      ["灯", "塔", "的", "灯"],
      ["光", "灭", "了", "。"]
    ]
  });
  expect(fitColumns("灯塔的灯光灭了。", 20, 20, 80, 1.2).size).toBeLessThan(20);
});
