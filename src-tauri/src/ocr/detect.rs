//! 找出图上每一行字的位置。模型给出每个像素像不像字，这里把它们圈成一个个（可以斜着的）框。

use image::{imageops, imageops::FilterType, Rgb, RgbImage};
use rten::Model;
use rten_imageproc::{find_contours, BoundingRect, Point, PointF, RetrievalMode, RotatedRect, Vec2};
use rten_tensor::{prelude::*, NdTensor};

use super::{failed, Quad};
use crate::error::{AppError, AppResult};

// 前三个取自 PaddleOCR 通用识别流程的配置。
const PIXEL_THRESHOLD: f32 = 0.3;
const BOX_THRESHOLD: f32 = 0.6;
const UNCLIP_RATIO: f32 = 1.5;
/// 短边超过这个数就先缩小。4K 整屏截图不受影响，高像素照片里的字缩完仍然够大。
const MAX_SHORT_SIDE: u32 = 2200;
/// 贴着边的字不好认，四周先补一圈底色。
const PADDING: u32 = 32;
/// 大图切块送进模型，每块往外多看一圈，字不会在接缝处断开。
const TILE: usize = 1024;
const TILE_MARGIN: usize = 128;
/// 模型要求边长是它的倍数。
const STRIDE: usize = 32;

// 模型按 BGR 的顺序训练，均值和方差也按这个顺序对应。
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

pub(super) fn detect(model: &Model, image: &RgbImage, cancelled: &dyn Fn() -> bool) -> AppResult<Vec<Quad>> {
    if image.width() == 0 || image.height() == 0 {
        return Ok(Vec::new());
    }
    let short = image.width().min(image.height());
    let scale = (MAX_SHORT_SIDE as f32 / short as f32).min(1.0);
    let resized;
    let source = if scale < 1.0 {
        let side = |value: u32| ((value as f32 * scale).round() as u32).max(1);
        resized = imageops::resize(image, side(image.width()), side(image.height()), FilterType::Triangle);
        &resized
    } else {
        image
    };
    let padded = pad(source);
    let heat = heatmap(model, &padded, cancelled)?;
    let quads = boxes(&heat)
        .into_iter()
        .map(|rect| {
            Quad(corners(&rect).map(|(x, y)| {
                let back = |value: f32, side: u32| {
                    ((value - PADDING as f32) / scale).clamp(0.0, side as f32)
                };
                (back(x, image.width()), back(y, image.height()))
            }))
        })
        .collect();
    Ok(quads)
}

/// 用图片边缘最常见的颜色在四周补一圈。
fn pad(image: &RgbImage) -> RgbImage {
    let (width, height) = image.dimensions();
    let mut border: Vec<[u8; 3]> = Vec::with_capacity(2 * (width + height) as usize);
    for x in 0..width {
        border.push(image.get_pixel(x, 0).0);
        border.push(image.get_pixel(x, height - 1).0);
    }
    for y in 0..height {
        border.push(image.get_pixel(0, y).0);
        border.push(image.get_pixel(width - 1, y).0);
    }
    border.sort_unstable();
    let common = border
        .chunk_by(|a, b| a == b)
        .max_by_key(|run| run.len())
        .map_or([255; 3], |run| run[0]);
    let mut padded = RgbImage::from_pixel(width + 2 * PADDING, height + 2 * PADDING, Rgb(common));
    imageops::replace(&mut padded, image, i64::from(PADDING), i64::from(PADDING));
    padded
}

/// 整张图上每个像素像字的程度，0 到 1。
fn heatmap(model: &Model, image: &RgbImage, cancelled: &dyn Fn() -> bool) -> AppResult<NdTensor<f32, 2>> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut heat = NdTensor::<f32, 2>::zeros([height, width]);
    for (top, bottom) in pieces(height) {
        for (left, right) in pieces(width) {
            if cancelled() {
                return Err(AppError::Cancelled);
            }
            let (y0, x0) = (top.saturating_sub(TILE_MARGIN), left.saturating_sub(TILE_MARGIN));
            let (y1, x1) = ((bottom + TILE_MARGIN).min(height), (right + TILE_MARGIN).min(width));
            let (h, w) = ((y1 - y0).next_multiple_of(STRIDE), (x1 - x0).next_multiple_of(STRIDE));
            let mut input = NdTensor::<f32, 4>::zeros([1, 3, h, w]);
            for y in y0..y1 {
                for x in x0..x1 {
                    let pixel = image.get_pixel(x as u32, y as u32).0;
                    for channel in 0..3 {
                        let value = f32::from(pixel[2 - channel]) / 255.0;
                        input[[0, channel, y - y0, x - x0]] = (value - MEAN[channel]) / STD[channel];
                    }
                }
            }
            let output: NdTensor<f32, 4> = model
                .run_one(input.view().into(), None)
                .map_err(failed)?
                .try_into()
                .map_err(failed)?;
            for y in top..bottom {
                for x in left..right {
                    heat[[y, x]] = output[[0, 0, y - y0, x - x0]];
                }
            }
        }
    }
    Ok(heat)
}

/// 把一条边切成几段，每段不超过 TILE。
fn pieces(length: usize) -> Vec<(usize, usize)> {
    let count = length.div_ceil(TILE).max(1);
    (0..count)
        .map(|index| (length * index / count, length * (index + 1) / count))
        .collect()
}

fn boxes(heat: &NdTensor<f32, 2>) -> Vec<RotatedRect> {
    let mask = heat.map(|value| *value > PIXEL_THRESHOLD);
    find_contours(mask.view(), RetrievalMode::External)
        .iter()
        .filter_map(|contour| {
            let rect = tightest_box(contour)?;
            let (width, height) = (rect.width(), rect.height());
            if width.min(height) < 2.0 || mean_inside(heat, &rect) < BOX_THRESHOLD {
                return None;
            }
            // 模型圈的是字的中心一带，按面积和周长的比例往外扩回整个字。
            let grow = width * height * UNCLIP_RATIO / (2.0 * (width + height));
            Some(rect.expanded(2.0 * grow, 2.0 * grow))
        })
        .collect()
}

/// 能装下这些点的最小的（可以斜着的）框。
///
/// 没用 rten-imageproc 的 min_area_rect：它按 f32 的余弦给点排序，又长又扁的一行字
/// 分不清那么小的夹角，会算出高度是 1 的框。
fn tightest_box(points: &[Point]) -> Option<RotatedRect> {
    let hull = convex_hull(points);
    let edges = hull.iter().zip(hull.iter().cycle().skip(1));
    edges
        .filter(|(start, end)| start != end)
        .map(|(start, end)| {
            let along = Vec2::from_xy((end.x - start.x) as f32, (end.y - start.y) as f32).normalized();
            let across = Vec2::from_xy(-along.y, along.x);
            let (mut a0, mut a1, mut c0, mut c1) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for point in &hull {
                let offset = Vec2::from_xy((point.x - start.x) as f32, (point.y - start.y) as f32);
                (a0, a1) = (a0.min(offset.dot(along)), a1.max(offset.dot(along)));
                (c0, c1) = (c0.min(offset.dot(across)), c1.max(offset.dot(across)));
            }
            let center = along * ((a0 + a1) / 2.0) + across * ((c0 + c1) / 2.0);
            let center = PointF::from_yx(start.y as f32 + center.y, start.x as f32 + center.x);
            RotatedRect::new(center, across, a1 - a0, c1 - c0)
        })
        .min_by(|a, b| a.area().total_cmp(&b.area()))
}

/// Andrew 的单调链算法。坐标都是整数，判断转向没有误差。
fn convex_hull(points: &[Point]) -> Vec<Point> {
    let mut points = points.to_vec();
    points.sort_unstable_by_key(|point| (point.x, point.y));
    points.dedup();
    let chain = |points: &mut dyn Iterator<Item = &Point>| {
        let mut chain: Vec<Point> = Vec::new();
        for &point in points {
            while let [.., a, b] = chain[..] {
                let cross = i64::from(b.x - a.x) * i64::from(point.y - a.y)
                    - i64::from(b.y - a.y) * i64::from(point.x - a.x);
                if cross > 0 {
                    break;
                }
                chain.pop();
            }
            chain.push(point);
        }
        chain.pop();
        chain
    };
    let mut hull = chain(&mut points.iter());
    hull.extend(chain(&mut points.iter().rev()));
    hull
}

fn mean_inside(heat: &NdTensor<f32, 2>, rect: &RotatedRect) -> f32 {
    let bounds = rect.bounding_rect();
    let [height, width] = heat.shape();
    let (mut sum, mut count) = (0.0f32, 0u32);
    for y in (bounds.top().max(0.0) as usize)..=(bounds.bottom() as usize).min(height - 1) {
        for x in (bounds.left().max(0.0) as usize)..=(bounds.right() as usize).min(width - 1) {
            if rect.contains(PointF::from_yx(y as f32, x as f32)) {
                sum += heat[[y, x]];
                count += 1;
            }
        }
    }
    if count == 0 { 0.0 } else { sum / count as f32 }
}

/// 四个角，从左上角起顺时针。图片的 y 轴朝下，所以“上”是 y 变小的方向。
fn corners(rect: &RotatedRect) -> [(f32, f32); 4] {
    let mut points = rect.corners().map(|point| (point.x, point.y));
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let [a, b, c, d] = points;
    let (top_left, bottom_left) = if a.1 <= b.1 { (a, b) } else { (b, a) };
    let (top_right, bottom_right) = if c.1 <= d.1 { (c, d) } else { (d, c) };
    [top_left, top_right, bottom_right, bottom_left]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_sides_are_cut_without_gaps() {
        for length in [1, 1024, 1025, 9000] {
            let cut = pieces(length);
            assert_eq!((cut[0].0, cut.last().unwrap().1), (0, length));
            assert!(cut.windows(2).all(|pair| pair[0].1 == pair[1].0));
            assert!(cut.iter().all(|(start, end)| end - start <= TILE));
        }
    }

    #[test]
    fn a_long_flat_line_keeps_its_height() {
        // 860×13 的一行字，两头各缺一点角。
        let mut points = Vec::new();
        for x in 0..860 {
            let inset = if x < 4 { 4 - x } else if x > 855 { x - 855 } else { 0 };
            points.push(Point::from_yx(inset, x));
            points.push(Point::from_yx(12 - inset, x));
        }
        let rect = tightest_box(&points).unwrap();
        let (long, flat) = (rect.width().max(rect.height()), rect.width().min(rect.height()));
        assert!((long - 859.0).abs() < 1.0 && (flat - 12.0).abs() < 1.0, "{long}×{flat}");
    }

    #[test]
    fn corners_start_at_the_top_left_even_when_tilted() {
        let rect = RotatedRect::new(PointF::from_yx(50.0, 100.0), Vec2::from_yx(-1.0, 0.1), 80.0, 10.0);
        let [top_left, top_right, bottom_right, bottom_left] = corners(&rect);
        assert!(top_left.0 < top_right.0 && bottom_left.0 < bottom_right.0);
        assert!(top_left.1 < bottom_left.1 && top_right.1 < bottom_right.1);
    }
}
