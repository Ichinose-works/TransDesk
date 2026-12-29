import type { Quad, Spot } from "../types";
import { fit, fitColumns, mostlyWide, stance, type Measure } from "./fit";
import { unchanged, type Piece } from "./pieces";

/** 和界面用同一套字体，译文是哪种文字都有字可用。 */
const FONT = '"Segoe UI", "Microsoft YaHei UI", "Yu Gothic UI", "PingFang SC", system-ui, sans-serif';
const BOLD = 700;
const REGULAR = 400;

/** 拼译图要的东西。两张图一样大，坐标按 width × height 算，图可能缩小过。 */
export interface Layers {
  width: number;
  height: number;
  original: CanvasImageSource & { width: number; height: number };
  cleaned: CanvasImageSource & { width: number; height: number };
  spots: Spot[];
}

/** 一段原文该用多大的字、多粗，重写时照着来。 */
export interface Style {
  size: number;
  weight: number;
}

const rgb = (color: [number, number, number]) => `rgb(${color.join(" ")})`;

const brightness = ([r, g, b]: [number, number, number]) => 0.299 * r + 0.587 * g + 0.114 * b;
const DARK: [number, number, number] = [25, 25, 25];
const LIGHT: [number, number, number] = [245, 245, 245];

/** 这些字的笔画从最高到最低，占字号的多少。拿它把量到的高度换算成字号。 */
export function glyphRatio(text: string): number {
  if (/[\u2e80-\u9fff\uf900-\ufaff\uff00-\uffef]/.test(text)) return 0.92;
  const top = /[A-Zbdfhklt\d]/.test(text) ? 0.73 : 0.55;
  return top + (/[gjpqy,;()[\]{}|]/.test(text) ? 0.21 : 0);
}

/** 量出来的字号有一点误差，本来一样大的字要统一，不然挨在一起一眼就能看出来。 */
export function evenOut(sizes: number[]): number[] {
  const order = sizes.map((_, index) => index).sort((a, b) => sizes[a] - sizes[b]);
  const result = [...sizes];
  for (let start = 0; start < order.length; ) {
    let end = start;
    while (end + 1 < order.length && sizes[order[end + 1]] <= sizes[order[start]] * 1.1) end += 1;
    const middle = sizes[order[Math.floor((start + end) / 2)]];
    for (let index = start; index <= end; index += 1) result[order[index]] = middle;
    start = end + 1;
  }
  return result;
}

function sizeOf(spot: Spot, source: string): number {
  // 花的底上量不准，只能按框的高度估。
  const measured = spot.busy ? spot.line / 1.3 : spot.glyphs / glyphRatio(source);
  const most = spot.rows > 1 && spot.pitch > 0 ? Math.min(spot.line, spot.pitch) : spot.line;
  return Math.max(4, Math.min(measured || most, most));
}

type Context = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;

/** 照这个字号画一遍，数出一共有多少墨。 */
function inked(text: string, size: number, weight: number): number {
  const canvas = new OffscreenCanvas(1, 1);
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return 0;
  const font = `${weight} ${size}px ${FONT}`;
  context.font = font;
  canvas.width = Math.min(8000, Math.ceil(context.measureText(text).width) + 4);
  canvas.height = Math.ceil(size * 1.6);
  context.font = font;
  context.textBaseline = "middle";
  context.fillText(text, 2, canvas.height / 2);
  const { data } = context.getImageData(0, 0, canvas.width, canvas.height);
  const ink = Array.from({ length: data.length / 4 }, (_, index) => data[index * 4 + 3]).sort((a, b) => b - a);
  // 细的字到不了全黑，和后端一样按最深的那些算满。
  const deep = Math.max(1, ink[Math.floor(ink.length / 50)]);
  return ink.reduce((sum, alpha) => sum + Math.min(1, alpha / deep), 0);
}

/** 看每段原文有多大、是不是粗体。 */
export function stylesOf(spots: Spot[], pieces: Piece[]): Style[] {
  const sizes = evenOut(spots.map((spot, index) => sizeOf(spot, pieces[index].source)));
  return spots.map((spot, index) => {
    const size = sizes[index];
    const { source } = pieces[index];
    if (spot.busy || source.length > 200) return { size, weight: spot.busy ? 600 : REGULAR };
    const regular = inked(source, size, REGULAR);
    return { size, weight: regular > 0 && spot.coverage / regular > 1.26 ? BOLD : REGULAR };
  });
}

function outline(context: Context, quads: Quad[]) {
  context.beginPath();
  for (const [first, ...rest] of quads) {
    context.moveTo(first[0], first[1]);
    for (const [x, y] of rest) context.lineTo(x, y);
    context.closePath();
  }
}

function write(context: Context, spot: Spot, style: Style, text: string, scale: number) {
  context.save();
  context.translate(spot.x, spot.y);
  if (spot.angle !== 0) context.rotate(spot.angle);
  context.fillStyle = rgb(spot.ink);
  context.lineJoin = "round";

  // 花的底上，或者字和底色很接近时，衬一圈影子才看得清。
  const faint = spot.busy || Math.abs(brightness(spot.ink) - brightness(spot.paper)) < 80;
  const draw = (line: string, x: number, y: number, size: number) => {
    if (spot.outline) {
      context.strokeStyle = rgb(spot.outline);
      context.lineWidth = size * 0.16;
      context.strokeText(line, x, y);
    } else if (faint) {
      context.shadowColor = rgb(brightness(spot.ink) > 140 ? DARK : LIGHT);
      // 影子不跟着画布缩放，要自己乘上。
      context.shadowBlur = size * 0.22 * scale;
      context.fillText(line, x, y);
      context.fillText(line, x, y);
    }
    context.fillText(line, x, y);
    context.shadowBlur = 0;
  };
  const setFont = (size: number) => {
    context.font = `${style.weight} ${size}px ${FONT}`;
  };
  setFont(100);
  const widths = new Map<string, number>();
  const measure: Measure = (line) => {
    let width = widths.get(line);
    if (width === undefined) widths.set(line, (width = context.measureText(line).width / 100));
    return width;
  };
  // 字的中线到基线的距离，汉字和大写字母都差不多。
  const drop = 0.36;

  if (spot.vertical && mostlyWide(text)) {
    const leading = spot.pitch > 0 ? Math.min(1.6, Math.max(1.1, spot.pitch / style.size)) : 1.3;
    const { size, columns } = fitColumns(text, style.size, spot.width, spot.height, leading);
    setFont(size);
    context.textAlign = "center";
    const wide = (columns.length - 1) * leading * size;
    const longest = Math.max(...columns.map((column) => column.length)) * size;
    columns.forEach((column, index) => {
      column.forEach((char, row) => {
        context.save();
        context.translate(wide / 2 - index * leading * size, -longest / 2 + (row + 0.5) * size);
        const how = stance(char);
        if (how === "turned") context.rotate(Math.PI / 2);
        if (how === "corner") context.translate(0.6 * size, -0.6 * size);
        draw(char, 0, drop * size, size);
        context.restore();
      });
    });
    context.restore();
    return;
  }

  const align = spot.vertical ? "center" : spot.align;
  const leading = spot.rows > 1 && !spot.vertical ? Math.min(1.8, Math.max(1.15, spot.pitch / style.size)) : 1.25;
  const extra = align === "center" ? 2 * Math.min(spot.left, spot.right) : align === "left" ? spot.right : spot.left;
  const room = { size: style.size, width: spot.width, height: spot.height, extra, below: spot.below, leading };
  let found = fit(text, room, measure);
  if (spot.vertical) {
    // 窄长的一列放横排的词会缩得很小，转过来能大不少才转。
    const turned = fit(text, { ...room, width: spot.height, height: spot.width, extra: 0, below: 0 }, measure);
    if (turned.size > 1.5 * found.size) {
      found = turned;
      context.rotate(Math.PI / 2);
    }
  }
  const { size, lines } = found;
  setFont(size);
  context.textAlign = align;
  const x = align === "center" ? 0 : ((align === "left" ? -1 : 1) * spot.width) / 2;
  const tall = (lines.length - 1) * found.leading * size;
  // 左对齐的正文从上面写起，其余的上下居中。
  const fromTop = found.below || (spot.rows > 1 && align === "left");
  const top = fromTop ? -spot.height / 2 + spot.line / 2 : -tall / 2;
  lines.forEach((line, index) => draw(line, x, top + index * found.leading * size + drop * size, size));
  context.restore();
}

/** 把换好文字的图画到画布上。还没译出来的、译文和原文一样的，留着原图的样子。 */
export function paint(
  canvas: HTMLCanvasElement,
  layers: Layers,
  pieces: Piece[],
  styles: Style[],
  outputs: readonly (string | undefined)[]
) {
  const { original, cleaned, spots } = layers;
  if (canvas.width !== original.width || canvas.height !== original.height) {
    canvas.width = original.width;
    canvas.height = original.height;
  }
  const context = canvas.getContext("2d");
  if (!context) return;
  const replaced = pieces.map((piece, index) => {
    const output = outputs[index];
    return output !== undefined && output !== "" && !unchanged(piece.source, output);
  });
  context.setTransform(1, 0, 0, 1, 0, 0);
  context.drawImage(cleaned, 0, 0);

  context.save();
  const scale = original.width / layers.width;
  context.scale(scale, original.height / layers.height);
  const kept = spots.filter((_, index) => !replaced[index]).flatMap((spot) => spot.quads);
  if (kept.length > 0) {
    context.save();
    outline(context, kept);
    context.clip();
    context.drawImage(original, 0, 0, layers.width, layers.height);
    context.restore();
  }
  spots.forEach((spot, index) => {
    if (replaced[index]) write(context, spot, styles[index], outputs[index] ?? "", scale);
  });
  context.restore();
}

/** 不换字，把一张图原样画上去。 */
export function paintPlain(canvas: HTMLCanvasElement, image: Layers["original"]) {
  canvas.width = image.width;
  canvas.height = image.height;
  canvas.getContext("2d")?.drawImage(image, 0, 0);
}
