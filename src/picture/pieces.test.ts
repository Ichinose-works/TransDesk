import { describe, expect, it } from "vitest";
import type { Area, OcrReading } from "../types";
import { alone, assemble, piecesOf, readPieces } from "./pieces";

const area = (x: number): Area => ({
  quads: [
    [
      [x, 0],
      [x + 9, 0],
      [x + 9, 9],
      [x, 9]
    ]
  ],
  vertical: false
});

/** 左边是菜单，右边一句话折成两行，识字时和菜单排在了同一行。 */
const reading: OcrReading = {
  lines: "Menu\tEvery crate is listed, and\nHelp\tany damage is reported.",
  paragraphs: "Menu\tEvery crate is listed, and\nHelp\tany damage is reported.",
  lineAreas: [0, 1, 2, 3].map(area),
  paragraphAreas: [0, 1, 2, 3].map(area),
  flows: [[0], [1, 3], [2]]
};

describe("piecesOf", () => {
  it("strings a wrapped sentence together and keeps both places", () => {
    const pieces = piecesOf(reading.paragraphs, reading, true)!;
    expect(pieces.map((piece) => piece.source)).toEqual([
      "Menu",
      "Every crate is listed, and any damage is reported.",
      "Help"
    ]);
    expect(pieces[1].area.quads).toHaveLength(2);
    expect(piecesOf(reading.lines, reading, false)).toHaveLength(4);
  });

  it("survives corrected words but not a changed layout", () => {
    expect(piecesOf(reading.paragraphs.replace("Menu", "Menus") + "\n", reading, true)?.[0].source).toBe("Menus");
    expect(piecesOf(`${reading.paragraphs}\nmore`, reading, true)).toBeNull();
  });

  it("joins Chinese lines without a space and mends a hyphen", () => {
    const two = (above: string, below: string) =>
      piecesOf(`${above}\n${below}`, { ...reading, paragraphAreas: [area(0), area(1)], flows: [[0, 1]] }, true)?.[0].source;
    expect(two("货物要盖好防水", "布并压紧四角。")).toBe("货物要盖好防水布并压紧四角。");
    expect(two("about the wea-", "ther")).toBe("about the weather");
  });
});

it("assemble puts a joined sentence where it began", () => {
  const pieces = piecesOf(reading.paragraphs, reading, true)!;
  expect(assemble(reading.paragraphs, pieces, ["菜单", "每个货箱都列出，损坏要上报。", "帮助"])).toBe(
    "菜单\t每个货箱都列出，损坏要上报。\n帮助"
  );
  // 还没写到的先空着。
  expect(assemble(reading.paragraphs, pieces, ["菜单", undefined, undefined])).toBe("菜单");
});

describe("readPieces", () => {
  const read = (raw: string, numbers = [0, 1, 2], done = true) => [...readPieces(raw, numbers, done)];

  it("follows the numbers while the answer is still coming", () => {
    expect(read("⟦1⟧菜单\n⟦2⟧每个货", [0, 1, 2], false)).toEqual([
      [0, "菜单"],
      [1, "每个货"]
    ]);
  });

  it("keeps a source that itself begins with a number in brackets", () => {
    expect(read("⟦1⟧[2] 参考文献\n⟦3⟧帮助")).toEqual([
      [0, "[2] 参考文献"],
      [2, "帮助"]
    ]);
  });

  it("accepts other brackets, or no numbers at all when the lines add up", () => {
    expect(read("[1] 甲\n[2] 乙\n[3] 丙").map(([, text]) => text)).toEqual(["甲", "乙", "丙"]);
    expect(read("✦1⟧甲\n✦2⟧乙\n✦3⟧丙").map(([, text]) => text)).toEqual(["甲", "乙", "丙"]);
    expect(read("甲\n乙\n丙").map(([, text]) => text)).toEqual(["甲", "乙", "丙"]);
    expect(read("甲\n乙")).toEqual([]);
  });

  it("ignores numbers that were not asked for or come twice", () => {
    expect(read("⟦5⟧帮助", [4])).toEqual([[4, "帮助"]]);
    expect(read("⟦1⟧菜单\n⟦2⟧多答的\n接着说\n⟦1⟧又来一遍", [0])).toEqual([[0, "菜单"]]);
  });
});

it("alone drops the original in front of its translation", () => {
  expect(alone("Export list", "Export list → 导出清单")).toBe("导出清单");
  expect(alone("Export list", "Export list (导出清单)")).toBe("导出清单");
  expect(alone("Harbor", "Harbor 港口")).toBe("Harbor 港口");
});
