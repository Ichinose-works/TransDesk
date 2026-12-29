import type { Area, OcrReading } from "../types";

/** 图上连着说的一段话，或者表格里的一格。 */
export interface Piece {
  source: string;
  area: Area;
  /** 是原文框里的第几格拼成的。原文按换行和制表符分格。 */
  cells: number[];
}

/** 汉字、假名这些不用空格分词的字。 */
const UNSPACED = /[\u2e80-\u30ff\u31f0-\u9fff\uf900-\ufaff\uff00-\uffef“”‘’—…]/;

const isUnspaced = (char: string | undefined) => char !== undefined && UNSPACED.test(char);

/** 把折开的两行接回去。和后端排版时的接法一致。 */
function join(above: string, below: string): string {
  if (above === "" || below === "") return above + below;
  if (/\p{L}-$/u.test(above) && /^\p{Ll}/u.test(below)) return above.slice(0, -1) + below;
  return isUnspaced(above.at(-1)) || isUnspaced(below[0]) ? above + below : `${above} ${below}`;
}

const cellsOf = (text: string) => text.replace(/\n+$/, "").split(/[\n\t]/);

/** 图上每一格的位置。两种换行各有一份，同一次识字里始终是同一个数组，可以用来认出是不是那张图。 */
export function areasOf(reading: OcrReading, merged: boolean): Area[] {
  return merged ? reading.paragraphAreas : reading.lineAreas;
}

/**
 * 把原文框里的文字对回图上的位置。改错字没关系，格子的个数变了就对不上，返回 null。
 * 照图上换行的时候一行就是一段，不再拼接。
 */
export function piecesOf(text: string, reading: OcrReading, merged: boolean): Piece[] | null {
  const areas = areasOf(reading, merged);
  const cells = cellsOf(text);
  if (areas.length === 0 || cells.length !== areas.length) return null;
  const flows = merged ? reading.flows : areas.map((_, index) => [index]);
  return flows.map((flow) => ({
    source: flow.map((index) => cells[index].trim()).reduce(join),
    area: {
      quads: flow.flatMap((index) => areas[index].quads),
      vertical: flow.some((index) => areas[index].vertical)
    },
    cells: flow
  }));
}

/** 照原文的分行分格，把译文拼成一整段文字。拼到一起的几格只在第一格的位置出现一次。 */
export function assemble(text: string, pieces: Piece[], outputs: readonly (string | undefined)[]): string {
  const placed = new Map<number, string>();
  pieces.forEach((piece, index) => placed.set(piece.cells[0], outputs[index] ?? ""));
  let at = 0;
  const lines: string[] = [];
  for (const line of text.replace(/\n+$/, "").split("\n")) {
    const own = line.split("\t").map(() => placed.get(at++));
    const kept = own.filter((cell) => cell !== undefined);
    if (kept.length > 0) lines.push(kept.join("\t"));
  }
  return lines.join("\n").trimEnd();
}

/**
 * 从模型的回答里拆出每一段的译文，还没写到的是空的。标号的写法见后端的 translate_pieces。
 * numbers 是这次问了哪几段。done 是已经写完，这时没有标号也尽量按顺序对上。
 */
export function readPieces(raw: string, numbers: number[], done: boolean): Map<number, string> {
  const wanted = new Set(numbers);
  const found = new Map<number, string>();
  // 有的模型会把标号两边换成别的符号。原文也可能以 [1] 开头，所以只在一个原样的都没有时才认。
  const exact = /^\s*⟦\s*(\d+)\s*⟧/;
  const mark = raw.split("\n").some((line) => exact.test(line)) ? exact : /^\s*[^\p{L}\p{N}\s]\s*(\d+)\s*[^\p{L}\p{N}\s]/u;
  let current: number | null = null;
  for (const line of raw.split("\n")) {
    const match = mark.exec(line);
    if (match) {
      // 没问的、重复的都不要，后面跟着的行也不算进前一段。
      const number = Number(match[1]) - 1;
      current = wanted.has(number) && !found.has(number) ? number : null;
      if (current !== null) found.set(current, line.slice(match[0].length).trim());
    } else if (current !== null && line.trim() !== "" && !/^\s*<\/?text>\s*$/.test(line)) {
      found.set(current, join(found.get(current) ?? "", line.trim()));
    }
  }
  if (done && found.size === 0) {
    const lines = raw.split("\n").map((line) => line.trim()).filter((line) => line !== "" && !/^<\/?text>$/.test(line));
    if (lines.length === numbers.length) numbers.forEach((number, index) => found.set(number, lines[index]));
  }
  for (const [number, text] of found) if (text === "") found.delete(number);
  return found;
}

/** 模型偶尔写成“原文 → 译文”，只留译文。 */
export function alone(source: string, output: string): string {
  if (!output.startsWith(source)) return output;
  const rest = /^\s*(?:→|->|=>|[:：=|｜])\s*(\S.*)$|^\s*[(（](.+)[)）]$/.exec(output.slice(source.length));
  return rest ? (rest[1] ?? rest[2]) : output;
}

/** 译文和原文一样，比如数字、网址和代码，图上就不用动。 */
export function unchanged(source: string, output: string): boolean {
  const plain = (text: string) => text.replace(/\s+/g, "");
  return plain(source) === plain(output);
}
