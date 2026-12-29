/** 量一段文字在字号是 1 的时候有多宽。 */
export type Measure = (text: string) => number;

export interface Fit {
  size: number;
  lines: string[];
  /** 行距是字号的几倍。 */
  leading: number;
  /** 用到的最宽的一行。 */
  width: number;
  /** 占用了下边的空当。 */
  below: boolean;
}

export interface Room {
  /** 原来的字号，译文最大用到这么大。 */
  size: number;
  width: number;
  height: number;
  /** 左右加起来还能放宽多少，下边还能放低多少。 */
  extra: number;
  below: number;
  leading: number;
}

const WIDE = /[\u2e80-\u30ff\u3105-\u312f\u31f0-\u9fff\uf900-\ufaff\uff00-\uffef]/;
/** 不能放在行首和行尾的标点。 */
const CLOSING = /^[，。、；：！？）》」』】〕”’…—,.;:!?)\]}%·ー々]/;
const OPENING = /[（《「『【〔“‘([{]$/;

/** 切成不能再拆开的小块。汉字和假名一个字一块，其他文字一个词一块，词后面的空格跟着它。 */
export function chunks(text: string): string[] {
  const raw: string[] = [];
  let word = "";
  const flush = () => {
    if (word) raw.push(word);
    word = "";
  };
  for (const char of text) {
    if (WIDE.test(char)) {
      flush();
      raw.push(char);
    } else if (/\s/.test(char)) {
      if (word) word += " ";
      else if (raw.length > 0) raw[raw.length - 1] += " ";
      flush();
    } else word += char;
  }
  flush();
  return raw.reduce<string[]>((done, chunk) => {
    const last = done.at(-1);
    if (last !== undefined && !last.endsWith(" ") && (CLOSING.test(chunk) || OPENING.test(last))) {
      done[done.length - 1] = last + chunk;
    } else done.push(chunk);
    return done;
  }, []);
}

/** 按这个宽度折行。有一块比整行还宽时，split 就从中间断开，否则放弃。 */
function wrap(pieces: string[], width: number, measure: Measure, split: boolean): string[] | null {
  const lines: string[] = [];
  let line = "";
  for (const piece of pieces) {
    if (line === "" || measure((line + piece).trimEnd()) <= width) {
      line += piece;
    } else {
      lines.push(line.trimEnd());
      line = piece;
    }
    if (measure(line.trimEnd()) <= width) continue;
    if (!split) return null;
    let part = "";
    for (const char of line) {
      if (part !== "" && measure(part + char) > width) {
        lines.push(part);
        part = "";
      }
      part += char;
    }
    line = part;
  }
  if (line.trimEnd() !== "") lines.push(line.trimEnd());
  return lines;
}

/** 字号降到原来的这么多倍以下之前，先看看下边有没有空当。 */
const COMFORTABLE = 0.8;
const STEP = 0.96;

/**
 * 找一个放得下的排法：字号尽量不变，先占左右的空当，再占下边的，最后才缩小。
 * 实在放不下就用最小的字号，让它超出去一点。
 */
export function fit(text: string, room: Room, measure: Measure): Fit {
  const pieces = chunks(text);
  const attempt = (size: number, across: number, height: number, split: boolean) => {
    const lines = wrap(pieces, across / size, measure, split);
    if (!lines) return null;
    const tall = (lines.length - 1) * room.leading * size + size;
    if (lines.length > 1 && tall > height) return null;
    return { size, lines, leading: room.leading, width: Math.max(0, ...lines.map(measure)) * size };
  };
  // 量出来的宽度和原来的字体差一点，不因为这一点就换行。
  const own = room.width * 1.04;
  const widths = room.width + room.extra > own ? [own, room.width + room.extra] : [own];
  const smallest = Math.max(room.size * 0.25, Math.min(room.size, 6));
  const search = (from: number, to: number, height: number, split: boolean) => {
    for (let size = from; size >= to; size *= STEP) {
      for (const width of widths) {
        const found = attempt(size, width, height, split);
        if (found) return found;
      }
    }
    return null;
  };
  const tall = Math.max(room.height, room.size);
  const plain = search(room.size, room.size * COMFORTABLE, tall, false);
  if (plain) return { ...plain, below: false };
  if (room.below > 0) {
    const lower = search(room.size, room.size * COMFORTABLE, tall + room.below, false);
    if (lower) return { ...lower, below: true };
  }
  const small =
    search(room.size * COMFORTABLE, smallest, tall, false) ??
    search(room.size * COMFORTABLE, smallest, tall, true) ??
    attempt(smallest, Math.max(...widths), Infinity, true);
  return { ...(small ?? { size: smallest, lines: [text], leading: room.leading, width: 0 }), below: false };
}

/** 竖排时一个字怎么放：括号和破折号要转过来，逗号句号靠右上角，其余照常。 */
export function stance(char: string): "turned" | "corner" | "plain" {
  if (/[（）《》〈〉「」『』【】〔〕()[\]“”—…ー～~–-]/.test(char)) return "turned";
  return /[，。、．]/.test(char) ? "corner" : "plain";
}

/** 竖着排，从右往左一列一列。返回每一列的字和用的字号。 */
export function fitColumns(
  text: string,
  size: number,
  width: number,
  height: number,
  leading: number
): { size: number; columns: string[][] } {
  const pieces = chunks(text).map((piece) => [...piece.trimEnd()]);
  const smallest = Math.max(size * 0.25, Math.min(size, 6));
  for (let now = size; ; now *= STEP) {
    const rows = Math.max(1, Math.floor((height * 1.02) / now));
    const columns: string[][] = [[]];
    for (const piece of pieces) {
      const last = columns[columns.length - 1];
      if (last.length > 0 && last.length + piece.length > rows) columns.push([]);
      for (const char of piece) {
        if (columns[columns.length - 1].length >= rows) columns.push([]);
        columns[columns.length - 1].push(char);
      }
    }
    const wide = (columns.length - 1) * leading * now + now;
    if (wide <= Math.max(width, size) || now * STEP < smallest) return { size: now, columns };
  }
}

export const mostlyWide = (text: string) => {
  const letters = [...text].filter((char) => /[\p{L}\p{N}]/u.test(char));
  return letters.filter((char) => WIDE.test(char)).length * 2 >= letters.length;
};
