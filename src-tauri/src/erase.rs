//! 把图上的原文擦掉：每一行按四周的颜色填平，同时量出在原处重写译文要用的颜色、大小和空当。
//!
//! 四周是一种颜色就填那种颜色；是渐变就从四边往里平滑过渡。
//! 照片和花纹这样填会糊成一片，所以标上 busy，由 inpaint 里的补图模型重画。

use image::{Rgb, RgbImage};
use serde::Serialize;

use crate::{
    error::{AppError, AppResult},
    ocr::{Area, Quad},
};

type Color = [f32; 3];

/// 颜色差在这个数以内当作同一种。JPEG 的噪点和字边上的虚影大多落在里面。
const SAME: f32 = 16.0;
/// 四周有这么大一部分是同一种颜色，就算纯色底。
const FLAT_SHARE: f32 = 0.6;
/// 纯色底上的颜色平均只差这么多，再多就是渐变。
const EVEN: f32 = 2.5;
/// 压缩过的截图，纯色底上有噪点，平均最多差这么多。
const NOISE: f32 = 4.0;
/// 四边里最花的那一边，和抹平以后的样子平均差这么多，就算花的。
const ROUGH: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Center,
    Right,
}

/// 一段文字原来在图上的样子。长度都是原图的像素。
#[derive(Debug, Clone, Serialize)]
pub struct Spot {
    /// 整段的中心、沿着文字方向的宽和高，以及倾斜的弧度。
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub angle: f32,
    pub vertical: bool,
    pub rows: usize,
    /// 一行的框有多高（竖排是多宽），和相邻两行隔多远。
    pub line: f32,
    pub pitch: f32,
    /// 一行里的笔画从最高到最低（竖排是从左到右）最多有多少。推算字号用。
    pub glyphs: f32,
    /// 整段的笔画加起来有多少像素，淡的按比例算。推算粗细用。
    pub coverage: f32,
    pub align: Align,
    /// 左右和下边还有多少空着的底色，译文长了可以占用。
    pub left: f32,
    pub right: f32,
    pub below: f32,
    pub ink: [u8; 3],
    pub paper: [u8; 3],
    /// 字有描边时，描边的颜色。
    pub outline: Option<[u8; 3]>,
    /// 底下是照片或花纹，填出来的只是个大概。
    pub busy: bool,
    /// 实际擦掉的范围，一行一个。
    pub quads: Vec<Quad>,
}

pub struct Erased {
    pub image: RgbImage,
    pub spots: Vec<Spot>,
}

pub fn erase(image: &RgbImage, areas: &[Area], cancelled: &dyn Fn() -> bool) -> AppResult<Erased> {
    // 框先放大到把笔画都盖住，再照新的框看四周。
    let taken = mask(image, areas.iter().flat_map(|area| area.quads.iter().map(Frame::of)));
    let areas: Vec<(bool, Vec<Frame>)> = areas
        .iter()
        .map(|area| (area.vertical, area.quads.iter().map(|quad| Frame::of(quad).covering(image, &taken)).collect()))
        .collect();
    let taken = mask(image, areas.iter().flat_map(|(_, frames)| frames.iter().copied()));
    let grounds: Vec<Vec<Ground>> = areas
        .iter()
        .map(|(_, frames)| frames.iter().map(|frame| Ground::around(image, &taken, frame)).collect())
        .collect();

    let mut cleaned = image.clone();
    let mut uneven = Vec::new();
    for (frame, ground) in areas.iter().flat_map(|(_, frames)| frames).zip(grounds.iter().flatten()) {
        match ground {
            Ground::Flat { paper, around } => fill(image, &mut cleaned, frame, *paper, *around),
            Ground::Uneven { .. } => uneven.push(*frame),
        }
    }
    // 纯色的都填好了，剩下的再从四周过渡。
    let holes = mask(image, uneven.iter().copied());
    for frames in &neighbours(uneven) {
        if cancelled() {
            return Err(AppError::Cancelled);
        }
        blend(&mut cleaned, &holes, frames);
    }
    let mut spots: Vec<Spot> = areas
        .iter()
        .zip(&grounds)
        .map(|((vertical, frames), grounds)| measure(image, &cleaned, &taken, *vertical, frames, grounds))
        .collect();
    let aligns: Vec<Align> = spots.iter().map(|spot| align_beside(spot, &spots, image.width() as f32)).collect();
    for (spot, align) in spots.iter_mut().zip(aligns) {
        spot.align = align;
    }
    Ok(Erased { image: cleaned, spots })
}

/// 只有一行的，再看看上下挨着的几段：左边对齐、长短不一，就是左对齐；中线对齐、长短不一，就是居中。
/// 渐变和照片上量不出两边的空当，那里正好在图正中的一行也算居中。
fn align_beside(spot: &Spot, all: &[Spot], width: f32) -> Align {
    if spot.rows > 1 || spot.vertical || spot.angle != 0.0 {
        return spot.align;
    }
    let near = || {
        all.iter().filter(|other| {
            let apart = (other.y - spot.y).abs() - (other.height + spot.height) / 2.0;
            (other.x, other.y) != (spot.x, spot.y)
                && other.angle == 0.0
                && apart < 2.0 * spot.line
                && (other.width - spot.width).abs() >= spot.line
        })
    };
    let start = |spot: &Spot| spot.x - spot.width / 2.0;
    if near().any(|other| (start(other) - start(spot)).abs() <= 0.35 * spot.line) {
        return Align::Left;
    }
    let unknown = spot.left + spot.right == 0.0;
    let central = (spot.x - width / 2.0).abs() <= 0.02 * width;
    if unknown && (central || near().any(|other| (other.x - spot.x).abs() <= 0.25 * spot.line)) {
        return Align::Center;
    }
    spot.align
}

/// 图上哪些像素落在这些框里。
pub(crate) fn mask(image: &RgbImage, frames: impl Iterator<Item = Frame>) -> Mask {
    let mut mask = Mask {
        width: image.width(),
        bits: vec![false; image.width() as usize * image.height() as usize],
    };
    for frame in frames {
        frame.each_pixel(image, |x, y, _, _| {
            let at = mask.index(x, y);
            mask.bits[at] = true;
        });
    }
    mask
}

pub(crate) struct Mask {
    width: u32,
    bits: Vec<bool>,
}

impl Mask {
    fn index(&self, x: u32, y: u32) -> usize {
        y as usize * self.width as usize + x as usize
    }
    pub(crate) fn has(&self, x: u32, y: u32) -> bool {
        self.bits[self.index(x, y)]
    }
    pub(crate) fn clear(&mut self, x: u32, y: u32) {
        let at = self.index(x, y);
        self.bits[at] = false;
    }
}

/// 以文字方向为横轴的坐标，原点在左上角。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    origin: (f32, f32),
    along: (f32, f32),
    across: (f32, f32),
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Frame {
    pub(crate) fn of(quad: &Quad) -> Self {
        let [a, b, c, d] = quad.0;
        let sum = |p: (f32, f32), q: (f32, f32), r: (f32, f32), s: (f32, f32)| (q.0 - p.0 + s.0 - r.0, q.1 - p.1 + s.1 - r.1);
        let unit = |v: (f32, f32)| {
            let length = v.0.hypot(v.1);
            (length > 0.0).then(|| (v.0 / length, v.1 / length))
        };
        let (top, side) = (sum(a, b, d, c), sum(a, d, b, c));
        // 长的那条边角度更准。
        let along = if top.0.hypot(top.1) >= side.0.hypot(side.1) {
            unit(top)
        } else {
            unit(side).map(|(x, y)| (y, -x))
        };
        // 检测出来的角度有一点误差，斜得看不出来的当作正的。
        let slant = |along: (f32, f32)| along.1.abs() * top.0.hypot(top.1).max(side.0.hypot(side.1)) / 2.0;
        let line = top.0.hypot(top.1).min(side.0.hypot(side.1)) / 2.0;
        let along = along.filter(|along| slant(*along) >= 0.2 * line).unwrap_or((1.0, 0.0));
        Self::enclosing(along, quad.0.into_iter())
    }

    /// 按给定的方向，能装下这些点的最小的框。
    fn enclosing(along: (f32, f32), points: impl Iterator<Item = (f32, f32)>) -> Self {
        let across = (-along.1, along.0);
        let (mut u0, mut u1, mut v0, mut v1) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
        for (x, y) in points {
            let (u, v) = (x * along.0 + y * along.1, x * across.0 + y * across.1);
            (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
        }
        Self {
            origin: (u0 * along.0 + v0 * across.0, u0 * along.1 + v0 * across.1),
            along,
            across,
            width: u1 - u0,
            height: v1 - v0,
        }
    }

    /// 检测出来的框常常切掉一点字的边，这里放大到刚好盖住。
    fn covering(self, image: &RgbImage, taken: &Mask) -> Self {
        let line = self.width.min(self.height);
        let paper = match Ground::around(image, taken, &self) {
            Ground::Flat { around, .. } if self.is_level() => around,
            _ => return self.grown((0.12 * line).max(1.0)),
        };
        let (width, height) = (i64::from(image.width()), i64::from(image.height()));
        let (x, y) = self.origin;
        let (mut x0, mut y0) = (x.floor() as i64, y.floor() as i64);
        let (mut x1, mut y1) = ((x + self.width).ceil() as i64, (y + self.height).ceil() as i64);
        let clean = |x: i64, y: i64| {
            let inside = x >= 0 && y >= 0 && x < width && y < height;
            !inside || difference(color_at(image, x as u32, y as u32), paper) <= SAME
        };
        // 穿过框的表格线不算脏。
        let ruled = Ruled::find(image, &self, paper);
        let clean = |x: i64, y: i64| clean(x, y) || ruled.keeps(x as u32, y as u32);
        // 往外找到第一排干净的底色。一直不干净，碰上的就不是字，不动。
        let reach = (0.4 * line).ceil() as i64;
        let steps = |clear: &dyn Fn(i64) -> bool| (0..=reach).find(|step| clear(*step)).unwrap_or(0);
        let left = steps(&|step| (y0..y1).all(|y| clean(x0 - 1 - step, y)));
        let right = steps(&|step| (y0..y1).all(|y| clean(x1 + step, y)));
        (x0, x1) = ((x0 - left).max(0), (x1 + right).min(width));
        let above = steps(&|step| (x0..x1).all(|x| clean(x, y0 - 1 - step)));
        let below = steps(&|step| (x0..x1).all(|x| clean(x, y1 + step)));
        (y0, y1) = ((y0 - above).max(0), (y1 + below).min(height));
        Self {
            origin: (x0 as f32, y0 as f32),
            along: (1.0, 0.0),
            across: (0.0, 1.0),
            width: (x1 - x0).max(1) as f32,
            height: (y1 - y0).max(1) as f32,
        }
    }

    pub(crate) fn grown(self, by: f32) -> Self {
        Self {
            origin: self.at(-by, -by),
            width: self.width + 2.0 * by,
            height: self.height + 2.0 * by,
            ..self
        }
    }

    pub(crate) fn at(&self, u: f32, v: f32) -> (f32, f32) {
        (
            self.origin.0 + u * self.along.0 + v * self.across.0,
            self.origin.1 + u * self.along.1 + v * self.across.1,
        )
    }

    fn corners(&self) -> [(f32, f32); 4] {
        [self.at(0.0, 0.0), self.at(self.width, 0.0), self.at(self.width, self.height), self.at(0.0, self.height)]
    }

    fn middle(&self) -> (f32, f32) {
        self.at(self.width / 2.0, self.height / 2.0)
    }

    /// 两个正的框有没有碰上。
    fn meets(&self, other: &Self) -> bool {
        let apart = |a: f32, length: f32, b: f32, other: f32| a + length < b || b + other < a;
        !apart(self.origin.0, self.width, other.origin.0, other.width)
            && !apart(self.origin.1, self.height, other.origin.1, other.height)
    }

    fn is_level(&self) -> bool {
        self.along.1 == 0.0
    }

    /// 一个像素在框里的位置。
    fn locate(&self, x: u32, y: u32) -> (f32, f32) {
        let (dx, dy) = (x as f32 + 0.5 - self.origin.0, y as f32 + 0.5 - self.origin.1);
        (dx * self.along.0 + dy * self.along.1, dx * self.across.0 + dy * self.across.1)
    }

    /// 框里的每个像素，连同它在框里的位置。
    pub(crate) fn each_pixel(&self, image: &RgbImage, mut visit: impl FnMut(u32, u32, f32, f32)) {
        let corners = self.corners();
        let range = |pick: fn(&(f32, f32)) -> f32, side: u32| {
            let low = corners.iter().map(pick).fold(f32::INFINITY, f32::min).floor().max(0.0) as u32;
            let high = corners.iter().map(pick).fold(f32::NEG_INFINITY, f32::max).ceil().max(0.0) as u32;
            low..high.min(side)
        };
        for y in range(|point| point.1, image.height()) {
            for x in range(|point| point.0, image.width()) {
                let (u, v) = self.locate(x, y);
                if (0.0..=self.width).contains(&u) && (0.0..=self.height).contains(&v) {
                    visit(x, y, u, v);
                }
            }
        }
    }
}

fn color_at(image: &RgbImage, x: u32, y: u32) -> Color {
    image.get_pixel(x, y).0.map(f32::from)
}

fn difference(a: Color, b: Color) -> f32 {
    (0..3).map(|channel| (a[channel] - b[channel]).abs()).fold(0.0, f32::max)
}

fn mean(colors: impl Iterator<Item = Color>) -> Option<Color> {
    let (mut sum, mut count) = ([0.0; 3], 0.0);
    for color in colors {
        for channel in 0..3 {
            sum[channel] += color[channel];
        }
        count += 1.0;
    }
    (count > 0.0).then(|| sum.map(|value| value / count))
}

fn median(colors: &[Color]) -> Color {
    std::array::from_fn(|channel| {
        let mut values: Vec<f32> = colors.iter().map(|color| color[channel]).collect();
        values.sort_by(f32::total_cmp);
        values.get(values.len() / 2).copied().unwrap_or(0.0)
    })
}

fn to_pixel(color: Color) -> [u8; 3] {
    color.map(|value| value.round().clamp(0.0, 255.0) as u8)
}

/// 紧贴着框外面的一圈取色。压在别的文字上、出了图的地方是空的。
struct Edges {
    top: Vec<Option<Color>>,
    bottom: Vec<Option<Color>>,
    left: Vec<Option<Color>>,
    right: Vec<Option<Color>>,
}

impl Edges {
    /// 取框外第 1 到第 3 个像素。
    const NEAR: [f32; 3] = [1.0, 2.0, 3.0];

    fn around(image: &RgbImage, taken: &Mask, frame: &Frame) -> Self {
        let pick = |u: f32, v: f32| {
            let (x, y) = frame.at(u, v);
            let inside = x >= 0.0 && y >= 0.0 && x < image.width() as f32 && y < image.height() as f32;
            (inside && !taken.has(x as u32, y as u32)).then(|| color_at(image, x as u32, y as u32))
        };
        let side = |length: f32, point: &dyn Fn(f32, f32) -> (f32, f32)| -> Vec<Option<Color>> {
            (0..(length.round() as usize).max(1))
                .map(|index| {
                    mean(Self::NEAR.iter().filter_map(|out| {
                        let (u, v) = point(index as f32 + 0.5, *out);
                        pick(u, v)
                    }))
                })
                .collect()
        };
        Self {
            top: side(frame.width, &|along, out| (along, -out)),
            bottom: side(frame.width, &|along, out| (along, frame.height + out)),
            left: side(frame.height, &|along, out| (-out, along)),
            right: side(frame.height, &|along, out| (frame.width + out, along)),
        }
    }

    fn sides(&self) -> [&Vec<Option<Color>>; 4] {
        [&self.top, &self.bottom, &self.left, &self.right]
    }
}

/// 一行字底下是什么。
enum Ground {
    /// paper 是字底下的颜色，around 是框外的。标签和徽章很小，两样可能不同。
    Flat { paper: Color, around: Color },
    /// 渐变，或者照片和花纹。rough 是后一种。
    Uneven { rough: bool },
}

impl Ground {
    fn around(image: &RgbImage, taken: &Mask, frame: &Frame) -> Self {
        let edges = Edges::around(image, taken, frame);
        let seen: Vec<Color> = edges.sides().into_iter().flatten().flatten().copied().collect();
        let mut inside = Vec::new();
        frame.each_pixel(image, |x, y, u, _| inside.push((u, color_at(image, x, y))));
        // 框里最多的颜色多半就是底色。
        let within = common(&inside.iter().map(|(_, color)| *color).collect::<Vec<_>>());
        if seen.is_empty() {
            return Self::Flat { paper: within.color, around: within.color };
        }
        let around = common(&seen);
        // 木纹这样的花纹只在一个方向上花，所以看最花的那一边。
        let reach = (frame.width.min(frame.height) / 3.0) as usize;
        let worst = edges.sides().into_iter().map(|side| roughness(side, reach)).fold(0.0, f32::max);
        // 噪点抹平了还在，渐变一抹就平。
        let noisy = around.share >= 0.95 && around.spread <= NOISE && worst >= 0.6 * around.spread;
        if around.share >= FLAT_SHARE && around.spread <= EVEN || noisy {
            // 标签要从头铺到尾。只占一段的，是一行字里夹着一个标签。
            let own = || inside.iter().filter(|(_, color)| difference(*color, within.color) <= SAME).map(|(u, _)| *u);
            let reach = own().fold(f32::NEG_INFINITY, f32::max) - own().fold(f32::INFINITY, f32::min);
            let label = within.share >= 0.4
                && within.spread <= if noisy { NOISE } else { EVEN }
                && difference(within.color, around.color) > SAME
                && reach >= 0.85 * frame.width;
            let paper = if label { within.color } else { around.color };
            return Self::Flat { paper, around: around.color };
        }
        Self::Uneven { rough: worst > ROUGH }
    }
}

/// 一条边上的颜色，和抹平以后平均差多少。
fn roughness(side: &[Option<Color>], reach: usize) -> f32 {
    let even = smooth(side, reach).unwrap_or_default();
    let gaps: Vec<f32> = side.iter().zip(even).filter_map(|(raw, even)| Some(difference((*raw)?, even))).collect();
    if gaps.len() < 8 { 0.0 } else { gaps.iter().sum::<f32>() / gaps.len() as f32 }
}

fn fill(image: &RgbImage, cleaned: &mut RgbImage, frame: &Frame, paper: Color, around: Color) {
    let (ruled, outside) = if frame.is_level() {
        (Ruled::find(image, frame, paper), Outside::find(image, frame, paper, around))
    } else {
        Default::default()
    };
    frame.each_pixel(image, |x, y, _, _| {
        if !ruled.keeps(x, y) && !outside.has(x, y) {
            cleaned.put_pixel(x, y, Rgb(to_pixel(paper)));
        }
    });
}

/// 挨得近的框分到一组。一组里的要一起填，不然各填各的，中间会有接缝。
fn neighbours(frames: Vec<Frame>) -> Vec<Vec<Frame>> {
    let mut groups: Vec<(Frame, Vec<Frame>)> = Vec::new();
    for frame in frames {
        let mut own = (Frame::enclosing((1.0, 0.0), frame.corners().into_iter()).grown(BORDER), vec![frame]);
        while let Some(at) = groups.iter().position(|group| group.0.meets(&own.0)) {
            let (reach, members) = groups.swap_remove(at);
            own.0 = Frame::enclosing((1.0, 0.0), own.0.corners().into_iter().chain(reach.corners()));
            own.1.extend(members);
        }
        groups.push(own);
    }
    groups.into_iter().map(|group| group.1).collect()
}

/// 一层缩小了的图。空着的格子是还不知道颜色的。
struct Grid {
    width: usize,
    height: usize,
    cells: Vec<Option<Color>>,
}

impl Grid {
    /// 每四格并成一格，取知道的那几格的平均。
    fn halved(&self) -> Self {
        let (width, height) = (self.width.div_ceil(2), self.height.div_ceil(2));
        let cell = |x: usize, y: usize| (x < self.width && y < self.height).then(|| self.cells[y * self.width + x]).flatten();
        let cells = (0..width * height)
            .map(|at| {
                let (x, y) = (at % width * 2, at / width * 2);
                mean([cell(x, y), cell(x + 1, y), cell(x, y + 1), cell(x + 1, y + 1)].into_iter().flatten())
            })
            .collect();
        Self { width, height, cells }
    }

    /// 空着的地方从四周平滑过渡。先在缩小的图上填出大概，再逐层放大修匀。
    fn filled(self) -> Smooth {
        const ROUNDS: usize = 24;
        let (width, height) = (self.width, self.height);
        let empty: Vec<usize> = (0..self.cells.len()).filter(|at| self.cells[*at].is_none()).collect();
        let small = (!empty.is_empty() && self.cells.len() > 1).then(|| self.halved().filled());
        let guess = |at: usize| match &small {
            Some(small) => small.at(((at % width) as f32 + 0.5) / 2.0, ((at / width) as f32 + 0.5) / 2.0),
            None => [255.0; 3],
        };
        let mut cells: Vec<Color> = self.cells.iter().enumerate().map(|(at, cell)| cell.unwrap_or_else(|| guess(at))).collect();
        for _ in 0..ROUNDS {
            for at in &empty {
                let (x, y) = (at % width, at / width);
                let sides = [
                    (x > 0).then(|| at - 1),
                    (x + 1 < width).then(|| at + 1),
                    (y > 0).then(|| at - width),
                    (y + 1 < height).then(|| at + width),
                ];
                cells[*at] = mean(sides.into_iter().flatten().map(|side| cells[side])).unwrap_or(cells[*at]);
            }
        }
        Smooth { width, height, cells }
    }
}

/// 填好了的一层。
struct Smooth {
    width: usize,
    height: usize,
    cells: Vec<Color>,
}

impl Smooth {
    /// 这一点的颜色，坐标以格子为单位，格子的中心在 0.5。
    fn at(&self, x: f32, y: f32) -> Color {
        let near = |place: f32, count: usize| {
            let place = (place - 0.5).clamp(0.0, (count - 1) as f32);
            (place as usize, (place as usize + 1).min(count - 1), place.fract())
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (near(x, self.width), near(y, self.height));
        std::array::from_fn(|channel| {
            let cell = |x: usize, y: usize| self.cells[y * self.width + x][channel];
            let top = cell(x0, y0) * (1.0 - fx) + cell(x1, y0) * fx;
            let bottom = cell(x0, y1) * (1.0 - fx) + cell(x1, y1) * fx;
            top * (1.0 - fy) + bottom * fy
        })
    }
}

/// 填的时候往框外多看几个像素。
const BORDER: f32 = 4.0;
/// 一次最多铺开这么多格。更大的一片先缩小了算，本来就是平滑的，看不出差别。
const MOST_CELLS: f32 = 4_000_000.0;

/// 把这几个框从四周往里过渡着填上。holes 是所有还没填的地方，它们的颜色不能参考。
fn blend(cleaned: &mut RgbImage, holes: &Mask, frames: &[Frame]) {
    let around = Frame::enclosing((1.0, 0.0), frames.iter().flat_map(Frame::corners)).grown(BORDER);
    let start = |value: f32| value.floor().max(0.0) as u32;
    let (x0, y0) = (start(around.origin.0), start(around.origin.1));
    let x1 = (start(around.origin.0 + around.width) + 1).min(cleaned.width());
    let y1 = (start(around.origin.1 + around.height) + 1).min(cleaned.height());
    let step = ((x1 - x0) as f32 * (y1 - y0) as f32 / MOST_CELLS).sqrt().ceil().max(1.0) as u32;
    let (width, height) = ((x1 - x0).div_ceil(step), (y1 - y0).div_ceil(step));
    let cells = (0..width * height)
        .map(|at| {
            let (x, y) = (x0 + at % width * step, y0 + at / width * step);
            let block = (y..(y + step).min(y1)).flat_map(|y| (x..(x + step).min(x1)).map(move |x| (x, y)));
            mean(block.filter(|(x, y)| !holes.has(*x, *y)).map(|(x, y)| color_at(cleaned, x, y)))
        })
        .collect();
    let filled = Grid { width: width as usize, height: height as usize, cells }.filled();
    for frame in frames {
        let mut own = Vec::new();
        frame.each_pixel(cleaned, |x, y, _, _| own.push((x, y)));
        for (x, y) in own {
            let place = |at: u32, start: u32| ((at - start) as f32 + 0.5) / step as f32;
            cleaned.put_pixel(x, y, Rgb(to_pixel(filled.at(place(x, x0), place(y, y0)))));
        }
    }
}

struct Common {
    color: Color,
    /// 有多大一部分和它差不多。
    share: f32,
    /// 差不多的那些平均差多少。
    spread: f32,
}

/// 最常见的颜色。
fn common(colors: &[Color]) -> Common {
    let bin = |color: &Color| color.map(|value| (value / 16.0) as u8);
    let mut bins: Vec<[u8; 3]> = colors.iter().map(bin).collect();
    bins.sort_unstable();
    let Some(most) = bins.chunk_by(|a, b| a == b).max_by_key(|run| run.len()).map(|run| run[0]) else {
        return Common { color: [255.0; 3], share: 0.0, spread: 0.0 };
    };
    let rough = mean(colors.iter().filter(|color| bin(color) == most).copied()).unwrap_or([255.0; 3]);
    let near: Vec<Color> = colors.iter().filter(|color| difference(**color, rough) <= SAME).copied().collect();
    let color = median(&near);
    Common {
        color,
        share: near.len() as f32 / colors.len() as f32,
        spread: near.iter().map(|other| difference(*other, color)).sum::<f32>() / near.len().max(1) as f32,
    }
}

/// 把一条边上的颜色抹平，看不见的地方用最近的补上。
fn smooth(side: &[Option<Color>], reach: usize) -> Option<Vec<Color>> {
    let mut known: Vec<Color> = Vec::with_capacity(side.len());
    let mut last = side.iter().flatten().next().copied()?;
    for color in side {
        last = color.unwrap_or(last);
        known.push(last);
    }
    Some(
        (0..known.len())
            .map(|index| {
                // 两头的范围跟着收窄，左右对称，渐变才不会走样。
                let reach = reach.min(index).min(known.len() - 1 - index);
                mean(known[index - reach..=index + reach].iter().copied()).unwrap_or(known[index])
            })
            .collect(),
    )
}

/// 表格线和按钮的边框有时会穿过框，两头都伸到框外面。它们不是字，要留着。
#[derive(Default)]
struct Ruled {
    rows: Vec<u32>,
    columns: Vec<u32>,
}

impl Ruled {
    fn find(image: &RgbImage, frame: &Frame, paper: Color) -> Self {
        let [(x0, y0), _, (x1, y1), _] = frame.corners();
        let clamp = |value: f32, side: u32| value.clamp(0.0, side as f32) as u32;
        let (x0, x1) = (clamp(x0.floor(), image.width()), clamp(x1.ceil(), image.width()));
        let (y0, y1) = (clamp(y0.floor(), image.height()), clamp(y1.ceil(), image.height()));
        let marked = |x: i64, y: i64| {
            let inside = x >= 0 && y >= 0 && x < i64::from(image.width()) && y < i64::from(image.height());
            !inside || difference(color_at(image, x as u32, y as u32), paper) > SAME
        };
        // 从框外三个像素的地方起，到另一头框外三个像素，中间不断。
        let through = |low: u32, high: u32, marked: &dyn Fn(i64) -> bool| (i64::from(low) - 3..i64::from(high) + 3).all(marked);
        Self {
            rows: (y0..y1).filter(|y| through(x0, x1, &|x| marked(x, i64::from(*y)))).collect(),
            columns: (x0..x1).filter(|x| through(y0, y1, &|y| marked(i64::from(*x), y))).collect(),
        }
    }

    fn keeps(&self, x: u32, y: u32) -> bool {
        self.rows.contains(&y) || self.columns.contains(&x)
    }
}

/// 标签比框还小的时候，框里靠边的一圈是标签外面的颜色，不能跟着填。
#[derive(Default)]
struct Outside {
    x: u32,
    y: u32,
    width: u32,
    bits: Vec<bool>,
}

impl Outside {
    /// 从框的四边开始，把连成一片的外面的颜色都找出来。
    fn find(image: &RgbImage, frame: &Frame, paper: Color, around: Color) -> Self {
        if difference(paper, around) <= SAME {
            return Self::default();
        }
        let (x, y) = (frame.origin.0.max(0.0) as u32, frame.origin.1.max(0.0) as u32);
        let width = (frame.width.round() as u32).min(image.width() - x);
        let height = (frame.height.round() as u32).min(image.height() - y);
        let mut found = Self { x, y, width, bits: vec![false; (width * height) as usize] };
        let edge = |x: u32, y: u32| x == 0 || y == 0 || x + 1 == width || y + 1 == height;
        let mut queue: Vec<(u32, u32)> =
            (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).filter(|(x, y)| edge(*x, *y)).collect();
        while let Some((dx, dy)) = queue.pop() {
            let at = (dy * width + dx) as usize;
            if found.bits[at] || difference(color_at(image, x + dx, y + dy), around) > SAME {
                continue;
            }
            found.bits[at] = true;
            queue.extend([(dx.wrapping_sub(1), dy), (dx + 1, dy), (dx, dy.wrapping_sub(1)), (dx, dy + 1)]
                .into_iter()
                .filter(|(x, y)| *x < width && *y < height));
        }
        found
    }

    fn has(&self, x: u32, y: u32) -> bool {
        let (dx, dy) = (x.wrapping_sub(self.x), y.wrapping_sub(self.y));
        dx < self.width && self.bits.get(dy as usize * self.width as usize + dx as usize).copied().unwrap_or(false)
    }
}

fn middle_of(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

fn measure(
    image: &RgbImage,
    cleaned: &RgbImage,
    taken: &Mask,
    vertical: bool,
    frames: &[Frame],
    grounds: &[Ground],
) -> Spot {
    let line = middle_of(frames.iter().map(|frame| if vertical { frame.width } else { frame.height }).collect()).max(1.0);
    // 最长的一行角度最准。
    let length = |frame: &Frame| if vertical { frame.height } else { frame.width };
    let longest = frames.iter().max_by(|a, b| length(a).total_cmp(&length(b)));
    let along = longest.map_or((1.0, 0.0), |frame| frame.along);
    let whole = Frame::enclosing(along, frames.iter().flat_map(Frame::corners));

    // 每一行在整段里的位置：起点、终点、离开头那行多远。
    let mut rows: Vec<(f32, f32, f32)> = Vec::new();
    let mut boxes: Vec<Frame> = frames.iter().map(|frame| Frame::enclosing(along, frame.corners().into_iter())).collect();
    let place = |frame: &Frame| {
        let (dx, dy) = (frame.origin.0 - whole.origin.0, frame.origin.1 - whole.origin.1);
        let (u, v) = (dx * along.0 + dy * along.1, dy * along.0 - dx * along.1);
        if vertical { (v, v + frame.height, u + frame.width / 2.0) } else { (u, u + frame.width, v + frame.height / 2.0) }
    };
    boxes.sort_by(|a, b| place(a).2.total_cmp(&place(b).2));
    for frame in &boxes {
        let (start, end, middle) = place(frame);
        match rows.last_mut() {
            Some(row) if middle - row.2 < 0.5 * line => (row.0, row.1) = (row.0.min(start), row.1.max(end)),
            _ => rows.push((start, end, middle)),
        }
    }
    let pitch = if rows.len() > 1 { (rows[rows.len() - 1].2 - rows[0].2) / (rows.len() - 1) as f32 } else { 0.0 };

    let flat = match grounds.first() {
        Some(Ground::Flat { paper: first, .. }) => grounds
            .iter()
            .all(|ground| matches!(ground, Ground::Flat { paper, .. } if difference(*paper, *first) <= SAME))
            .then_some(*first),
        _ => None,
    };
    let (mut under, mut marks) = (Vec::new(), Vec::new());
    for (index, frame) in frames.iter().enumerate() {
        frame.each_pixel(image, |x, y, u, v| {
            let (ground, seen) = (color_at(cleaned, x, y), color_at(image, x, y));
            under.push(ground);
            let soft = (0..3).map(|channel| (ground[channel] - seen[channel]).abs()).sum::<f32>() / 3.0;
            let row = if vertical { u } else { v } as usize;
            marks.push(Mark { gap: difference(ground, seen), soft, color: seen, x, y, frame: index, row });
        });
    }
    let paper = flat.or_else(|| mean(under.into_iter())).unwrap_or([255.0; 3]);
    marks.sort_by(|a, b| b.gap.total_cmp(&a.gap));
    let (ink, outline) = match flat {
        Some(_) => (strokes(&marks), None),
        None => outlined(&marks),
    };
    let ink = legible(ink, outline.unwrap_or(paper));
    let (glyphs, coverage) = strength(&marks, frames, vertical);

    let room = match flat {
        Some(paper) if along.1 == 0.0 => Room::around(image, taken, &whole, paper, line),
        _ => Room::default(),
    };
    let (x, y) = whole.middle();
    Spot {
        x,
        y,
        width: whole.width,
        height: whole.height,
        angle: along.1.atan2(along.0),
        vertical,
        rows: rows.len(),
        line,
        pitch,
        glyphs,
        coverage,
        align: align(&rows, &room, line),
        left: room.left,
        right: room.right,
        below: room.below,
        ink: to_pixel(ink),
        paper: to_pixel(paper),
        outline: outline.map(to_pixel),
        busy: grounds.iter().any(|ground| matches!(ground, Ground::Uneven { rough: true })),
        quads: frames.iter().map(|frame| Quad(frame.corners())).collect(),
    }
}

/// 笔画最高的一行有多高，和整段一共有多少笔画。
fn strength(marks: &[Mark], frames: &[Frame], vertical: bool) -> (f32, f32) {
    let (full, deepest) = (strongest(marks).max(1.0), deepest(marks).max(1.0));
    let size = |frame: &Frame| if vertical { (frame.height, frame.width) } else { (frame.width, frame.height) };
    let mut rows: Vec<Vec<f32>> = frames.iter().map(|frame| vec![0.0; size(frame).1.ceil() as usize + 1]).collect();
    for mark in marks.iter().take_while(|mark| mark.gap >= 0.5 * full) {
        rows[mark.frame][mark.row] += 1.0;
    }
    // 从头连到尾的是下划线，不算字的高度和墨。
    let underline = |frame: usize, row: usize| rows[frame][row] >= 0.8 * size(&frames[frame]).0;
    let height = |frame: usize| {
        let mut inked = (0..rows[frame].len()).filter(|row| rows[frame][*row] > 0.0 && !underline(frame, *row));
        let low = inked.next()?;
        Some((inked.next_back().unwrap_or(low) + 1 - low) as f32)
    };
    let glyphs = (0..frames.len()).filter_map(height).fold(0.0, f32::max);
    let ink = marks.iter().filter(|mark| !underline(mark.frame, mark.row));
    (glyphs, ink.map(|mark| (mark.soft / deepest).min(1.0)).sum())
}

/// 擦字前后的一个像素，gap 是差多少，soft 是三个颜色平均差多少。
/// 屏幕上的字左右常带彩边，只看差得最多的那个颜色会显得更粗。
struct Mark {
    gap: f32,
    soft: f32,
    color: Color,
    x: u32,
    y: u32,
    /// 在哪个框的第几行（竖排是第几列）。
    frame: usize,
    row: usize,
}

/// 差得最远的，前面的几个可能是噪点。marks 从大到小排好了。
fn strongest(marks: &[Mark]) -> f32 {
    marks.get(marks.len() / 50).map_or(0.0, |mark| mark.gap)
}

/// 三个颜色平均下来，差得最远的那些有多远。
fn deepest(marks: &[Mark]) -> f32 {
    let mut soft: Vec<f32> = marks.iter().map(|mark| mark.soft).collect();
    soft.sort_by(|a, b| b.total_cmp(a));
    soft.get(soft.len() / 50).copied().unwrap_or(0.0)
}

/// 纯色底上，和底色差得最远的那些像素是笔画的正中，取它们里面最多的颜色。看不出来就是空的。
fn strokes(marks: &[Mark]) -> Option<Color> {
    let deepest = deepest(marks);
    let core: Vec<Color> = marks.iter().filter(|mark| mark.soft >= 0.85 * deepest).map(|mark| mark.color).collect();
    (strongest(marks) >= SAME).then(|| common(&core).color)
}

/// 渐变和花的底上，字常常带描边。取字里最多的颜色；有两种时，从外面往里先碰到的是描边。
fn outlined(marks: &[Mark]) -> (Option<Color>, Option<Color>) {
    let least = (0.3 * strongest(marks)).max(2.0 * SAME);
    let mut core: Vec<&Mark> = marks.iter().take_while(|mark| mark.gap >= least).collect();
    if core.is_empty() {
        return (None, None);
    }
    let main = common(&core.iter().map(|mark| mark.color).collect::<Vec<_>>());
    let others: Vec<Color> =
        core.iter().map(|mark| mark.color).filter(|color| difference(*color, main.color) > 4.0 * SAME).collect();
    let second = common(&others);
    let count = |common: &Common, total: usize| common.share * total as f32;
    // 影子的颜色是散开的，描边只有一种。
    if second.spread > NOISE || count(&second, others.len()) < 0.4 * count(&main, core.len()) {
        return (Some(main.color), None);
    }
    core.sort_by_key(|mark| (mark.y, mark.x));
    let is = |mark: &&&Mark, color: Color| difference(mark.color, color) <= SAME;
    let (mut main_first, mut second_first) = (0, 0);
    for row in core.chunk_by(|a, b| a.y == b.y) {
        for end in [
            row.iter().find(|mark| is(mark, main.color) || is(mark, second.color)),
            row.iter().rev().find(|mark| is(mark, main.color) || is(mark, second.color)),
        ] {
            match end {
                Some(mark) if is(&mark, main.color) => main_first += 1,
                Some(_) => second_first += 1,
                None => {}
            }
        }
    }
    if main_first > second_first {
        (Some(second.color), Some(main.color))
    } else {
        (Some(main.color), Some(second.color))
    }
}

/// 看不出原来的颜色，或者和底色太近，就换成看得清的。
fn legible(ink: Option<Color>, paper: Color) -> Color {
    match ink {
        Some(ink) if contrast(ink, paper) >= 1.6 => ink,
        _ if luminance(paper) > 0.2 => [20.0; 3],
        _ => [240.0; 3],
    }
}

fn luminance(color: Color) -> f32 {
    let [r, g, b] = color.map(|value| (value / 255.0).powf(2.2));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// 一段文字四周还空着多少底色。
#[derive(Default)]
struct Room {
    left: f32,
    right: f32,
    below: f32,
    /// 没扣留白之前，两边各到第一样东西有多远。看居中用。
    margins: (f32, f32),
}

impl Room {
    fn around(image: &RgbImage, taken: &Mask, whole: &Frame, paper: Color, line: f32) -> Self {
        let (x0, y0) = (whole.origin.0.round() as i64, whole.origin.1.round() as i64);
        let (x1, y1) = (x0 + whole.width.round() as i64, y0 + whole.height.round() as i64);
        let (width, height) = (i64::from(image.width()), i64::from(image.height()));
        let limit = (40.0 * line) as i64;
        // 从框边上往外走，直到碰上别的东西。返回走了多远，以及碰上的是不是别的文字。
        let walk = |steps: i64, clear: &dyn Fn(i64) -> Option<bool>| {
            (0..steps.min(limit)).find_map(|step| clear(step).map(|text| (step as f32, text))).unwrap_or((steps.min(limit) as f32, false))
        };
        let blocked = |x: i64, y: i64| {
            let (x, y) = (x as u32, y as u32);
            if taken.has(x, y) {
                return Some(true);
            }
            (difference(color_at(image, x, y), paper) > SAME).then_some(false)
        };
        let column = |x: i64| (y0.max(0)..y1.min(height)).find_map(|y| blocked(x, y));
        let row = |y: i64| (x0.max(0)..x1.min(width)).find_map(|x| blocked(x, y));
        let left = walk(x0.max(0), &|step| column(x0 - 1 - step));
        let right = walk((width - x1).max(0), &|step| column(x1 + step));
        let below = walk((height - y1).max(0), &|step| row(y1 + step));
        // 旁边的文字也可能要变长，各占一半。
        let usable = |(gap, text): (f32, bool)| (if text { gap / 2.0 } else { gap } - 0.4 * line).max(0.0);
        Self {
            left: usable(left),
            right: usable(right),
            below: usable(below),
            margins: (left.0, right.0),
        }
    }
}

/// 看每行的头尾对齐了哪一边。只有一行时，两边留的空一样宽就是居中，比如按钮上的字。
fn align(rows: &[(f32, f32, f32)], room: &Room, line: f32) -> Align {
    if rows.len() < 2 {
        let (left, right) = room.margins;
        let even = left.min(right) > 0.0 && (left - right).abs() <= (0.2 * left.min(right)).max(0.25 * line);
        return if even { Align::Center } else { Align::Left };
    }
    let spread = |pick: fn(&(f32, f32, f32)) -> f32| {
        let values = || rows.iter().map(pick);
        values().fold(f32::NEG_INFINITY, f32::max) - values().fold(f32::INFINITY, f32::min)
    };
    let near = 0.5 * line;
    if spread(|row| row.0) <= near {
        Align::Left
    } else if spread(|row| (row.0 + row.1) / 2.0) <= near {
        Align::Center
    } else if spread(|row| row.1) <= near {
        Align::Right
    } else {
        Align::Left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER: [u8; 3] = [240, 240, 236];
    const INK: [u8; 3] = [30, 40, 90];

    fn rect(image: &mut RgbImage, x: std::ops::Range<u32>, y: std::ops::Range<u32>, color: [u8; 3]) {
        for y in y {
            for x in x.clone() {
                image.put_pixel(x, y, Rgb(color));
            }
        }
    }

    /// 用一排竖条当作字，从 x0 到 x1，高 14。
    fn letters(image: &mut RgbImage, x: std::ops::Range<u32>, y: u32, color: [u8; 3]) {
        for x in x.step_by(6) {
            rect(image, x..x + 2, y..y + 14, color);
        }
    }

    fn area(x0: f32, y0: f32, x1: f32, y1: f32) -> Area {
        Area { quads: vec![Quad([(x0, y0), (x1, y0), (x1, y1), (x0, y1)])], vertical: false }
    }

    fn run(image: &RgbImage, areas: &[Area]) -> Erased {
        erase(image, areas, &|| false).unwrap()
    }

    #[test]
    fn strokes_outside_the_box_go_and_the_border_stays() {
        let mut image = RgbImage::from_pixel(200, 60, Rgb(PAPER));
        letters(&mut image, 60..140, 22, INK);
        rect(&mut image, 0..200, 44..45, [120, 120, 120]);
        // 框从头尾的笔画中间切过去，下边又压到了表格线。
        let erased = run(&image, &[area(61.0, 20.0, 139.0, 46.0)]);
        for (x, y, pixel) in erased.image.enumerate_pixels() {
            let expected = if y == 44 { [120, 120, 120] } else { PAPER };
            assert_eq!(pixel.0, expected, "({x}, {y})");
        }
        let spot = &erased.spots[0];
        assert_eq!((spot.ink, spot.paper, spot.busy), (INK, PAPER, false));
        assert!((spot.glyphs - 14.0).abs() <= 1.0, "{}", spot.glyphs);
    }

    #[test]
    fn a_label_smaller_than_its_box_keeps_its_shape() {
        let mut image = RgbImage::from_pixel(200, 60, Rgb(PAPER));
        rect(&mut image, 50..150, 20..40, [20, 120, 90]);
        // 白字和标签外面的颜色几乎一样，也要擦掉。
        letters(&mut image, 58..142, 23, [250, 250, 250]);
        let erased = run(&image, &[area(47.0, 17.0, 153.0, 43.0)]);
        for (x, y, pixel) in erased.image.enumerate_pixels() {
            let inside = (50..150).contains(&x) && (20..40).contains(&y);
            assert_eq!(pixel.0, if inside { [20, 120, 90] } else { PAPER }, "({x}, {y})");
        }
    }

    #[test]
    fn a_gradient_continues_under_overlapping_lines() {
        let shade = |x: u32, y: u32| [(40 + x / 2) as u8, (60 + y) as u8, 120];
        let clean = RgbImage::from_fn(300, 120, |x, y| Rgb(shade(x, y)));
        let mut image = clean.clone();
        letters(&mut image, 60..240, 34, [255, 255, 255]);
        letters(&mut image, 60..200, 56, [255, 255, 255]);
        let erased = run(&image, &[area(55.0, 28.0, 245.0, 54.0), area(55.0, 50.0, 205.0, 76.0)]);
        let worst = erased.image.enumerate_pixels().map(|(x, y, pixel)| (difference(pixel.0.map(f32::from), color_at(&clean, x, y)), x, y));
        let worst = worst.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        assert!(worst.0 <= 6.0, "{worst:?}");
        assert!(erased.spots.iter().all(|spot| !spot.busy && spot.ink == [255, 255, 255]));
    }

    #[test]
    fn only_textures_are_busy_not_compression_noise() {
        // 固定的伪随机数，amount 是上下浮动多少。
        let noisy = |amount: i32, grain: u32| {
            RgbImage::from_fn(300, 80, |x, y| {
                let seed = (x / grain).wrapping_mul(7919).wrapping_add(y.wrapping_mul(104_729)) ^ 0x5bd1;
                let shift = (seed.wrapping_mul(2_654_435_761) >> 16) as i32 % (2 * amount + 1) - amount;
                Rgb([200, 170, 130].map(|value| (value + shift) as u8))
            })
        };
        // 噪点上下差 5，木纹横着拉长、上下差 40。
        for (amount, grain, busy) in [(5, 1, false), (40, 40, true)] {
            let mut image = noisy(amount, grain);
            letters(&mut image, 60..240, 33, [20, 20, 20]);
            assert_eq!(run(&image, &[area(56.0, 28.0, 244.0, 52.0)]).spots[0].busy, busy, "{amount}");
        }
    }

    #[test]
    fn a_button_is_centered_and_text_beside_text_shares_the_gap() {
        let mut image = RgbImage::from_pixel(400, 60, Rgb(PAPER));
        rect(&mut image, 40..160, 10..50, [20, 120, 90]);
        letters(&mut image, 70..130, 23, [250, 250, 250]);
        letters(&mut image, 200..240, 23, INK);
        letters(&mut image, 300..340, 23, INK);
        let areas = [area(68.0, 20.0, 130.0, 40.0), area(198.0, 20.0, 240.0, 40.0), area(298.0, 20.0, 340.0, 40.0)];
        let spots = run(&image, &areas).spots;
        assert_eq!(spots[0].align, Align::Center);
        // 不能超出按钮，也不能把两段之间的空当占满。
        assert!(spots[0].right > 5.0 && spots[0].x + spots[0].width / 2.0 + spots[0].right < 160.0);
        assert!(spots[1].right > 10.0 && spots[1].right < 30.0, "{}", spots[1].right);
    }

    #[test]
    fn a_heading_lines_up_with_the_text_below_it() {
        // 两边的空当一样宽，单看它自己像是居中的。
        let mut image = RgbImage::from_pixel(400, 120, Rgb(PAPER));
        letters(&mut image, 170..230, 20, INK);
        letters(&mut image, 170..330, 50, INK);
        let spots = run(&image, &[area(168.0, 17.0, 230.0, 37.0), area(168.0, 47.0, 332.0, 67.0)]).spots;
        assert_eq!(spots[0].align, Align::Left);
        // 单独一行就看空当。
        assert_eq!(run(&image, &[area(168.0, 17.0, 230.0, 37.0)]).spots[0].align, Align::Center);
    }

    #[test]
    fn outlined_letters_give_both_colours() {
        let mut image = RgbImage::from_fn(300, 80, |x, y| Rgb([(90 + (x * 37 + y * 91) % 70) as u8, 140, 160]));
        for x in (60..240).step_by(20) {
            rect(&mut image, x..x + 14, 24..56, [20, 20, 20]);
            rect(&mut image, x + 3..x + 11, 27..53, [255, 240, 0]);
        }
        let spot = &run(&image, &[area(54.0, 18.0, 240.0, 62.0)]).spots[0];
        assert_eq!((spot.ink, spot.outline), ([255, 240, 0], Some([20, 20, 20])));
    }
}
