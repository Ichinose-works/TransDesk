//! 把检测出来的每一行裁下来、摆正，读成文字。

use image::{imageops, imageops::FilterType, Rgb, RgbImage};
use rten::Model;
use rten_tensor::{prelude::*, NdTensor, NdTensorView};

use super::{failed, Line, Quad};
use crate::error::{AppError, AppResult};

const HEIGHT: u32 = 48;
/// 训练时一行至少有这么宽，短的在右边补空。
const MIN_WIDTH: u32 = 320;
const MAX_WIDTH: u32 = 3200;
const BATCH: usize = 4;
/// 把握低于这个数的多半不是字，丢掉。取自 PaddleOCR 的默认值。
const MIN_CONFIDENCE: f32 = 0.5;

/// 模型输出的第 0 类是“没有字”，接着是字典里的字，最后一类是空格。
pub(super) fn alphabet(dictionary: &str) -> Vec<String> {
    std::iter::once("")
        .chain(dictionary.lines())
        .chain(std::iter::once(" "))
        .map(str::to_owned)
        .collect()
}

pub(super) fn recognize(
    model: &Model,
    alphabet: &[String],
    image: &RgbImage,
    quads: &[Quad],
    cancelled: &dyn Fn() -> bool,
) -> AppResult<Vec<Line>> {
    let mut crops: Vec<(usize, RgbImage)> = Vec::new();
    for (index, quad) in quads.iter().enumerate() {
        let Some(crop) = straighten(image, quad) else { continue };
        // 高而窄的可能是竖排的一行，也可能只是一个“1”。两种都读，留把握大的那个。
        if f64::from(crop.height()) >= 1.5 * f64::from(crop.width()) {
            crops.push((index, to_model_height(&imageops::rotate270(&crop))));
        }
        crops.push((index, to_model_height(&crop)));
    }
    // 差不多长的放在一批，少补一些空白。
    crops.sort_by_key(|(_, crop)| crop.width());

    let mut best: Vec<Option<(String, f32)>> = vec![None; quads.len()];
    for batch in crops.chunks(BATCH) {
        if cancelled() {
            return Err(AppError::Cancelled);
        }
        let width = batch.iter().map(|(_, crop)| crop.width()).max().unwrap_or(0).max(MIN_WIDTH);
        let width = (width as usize).next_multiple_of(8);
        let mut input = NdTensor::<f32, 4>::zeros([batch.len(), 3, HEIGHT as usize, width]);
        for (index, (_, crop)) in batch.iter().enumerate() {
            for (x, y, pixel) in crop.enumerate_pixels() {
                for channel in 0..3 {
                    // 和检测模型一样按 BGR 的顺序。
                    let value = f32::from(pixel.0[2 - channel]) / 127.5 - 1.0;
                    input[[index, channel, y as usize, x as usize]] = value;
                }
            }
        }
        let output: NdTensor<f32, 3> = model
            .run_one(input.view().into(), None)
            .map_err(failed)?
            .try_into()
            .map_err(failed)?;
        if output.size(2) != alphabet.len() {
            return Err(failed("识别模型和字典对不上"));
        }
        for (row, (index, _)) in batch.iter().enumerate() {
            let (text, confidence) = decode(output.slice(row), alphabet);
            let better = best[*index].as_ref().is_none_or(|(_, current)| confidence > *current);
            if better && confidence >= MIN_CONFIDENCE && !text.trim().is_empty() {
                best[*index] = Some((text.trim().to_owned(), confidence));
            }
        }
    }
    let lines = quads.iter().zip(best);
    Ok(lines.filter_map(|(quad, found)| Some(Line { quad: *quad, text: found?.0 })).collect())
}

/// 逐格取最可能的字，连着重复的只算一个。返回文字和平均把握。
fn decode(steps: NdTensorView<f32, 2>, alphabet: &[String]) -> (String, f32) {
    let mut text = String::new();
    let (mut sum, mut count) = (0.0, 0);
    let mut previous = 0;
    for step in 0..steps.size(0) {
        let row = steps.slice(step);
        let (best, probability) = row
            .iter()
            .copied()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .unwrap_or((0, 0.0));
        if best != 0 && best != previous {
            text.push_str(&alphabet[best]);
            sum += probability;
            count += 1;
        }
        previous = best;
    }
    (text, if count == 0 { 0.0 } else { sum / count as f32 })
}

/// 把四边形里的内容拉正。太小的不可能有字。
fn straighten(image: &RgbImage, quad: &Quad) -> Option<RgbImage> {
    let [top_left, top_right, bottom_right, bottom_left] = quad.0;
    let distance = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
    let width = distance(top_left, top_right).max(distance(bottom_left, bottom_right)).round() as u32;
    let height = distance(top_left, bottom_left).max(distance(top_right, bottom_right)).round() as u32;
    if width < 3 || height < 3 {
        return None;
    }
    let between = |a: (f32, f32), b: (f32, f32), t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    Some(RgbImage::from_fn(width, height, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32);
        let point = between(between(top_left, top_right, u), between(bottom_left, bottom_right, u), v);
        sample(image, point.0 - 0.5, point.1 - 0.5)
    }))
}

fn to_model_height(crop: &RgbImage) -> RgbImage {
    let width = (f64::from(crop.width()) * f64::from(HEIGHT) / f64::from(crop.height())).ceil() as u32;
    imageops::resize(crop, width.clamp(1, MAX_WIDTH), HEIGHT, FilterType::Triangle)
}

/// 双线性取样，超出图片的地方取最近的边。
fn sample(image: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let x = x.clamp(0.0, (image.width() - 1) as f32);
    let y = y.clamp(0.0, (image.height() - 1) as f32);
    let (x0, y0) = (x as u32, y as u32);
    let (x1, y1) = ((x0 + 1).min(image.width() - 1), (y0 + 1).min(image.height() - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let [a, b, c, d] = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| image.get_pixel(x, y).0);
    Rgb(std::array::from_fn(|channel| {
        let top = f32::from(a[channel]) * (1.0 - fx) + f32::from(b[channel]) * fx;
        let bottom = f32::from(c[channel]) * (1.0 - fx) + f32::from(d[channel]) * fx;
        (top * (1.0 - fy) + bottom * fy).round() as u8
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_steps_collapse_but_a_gap_keeps_double_letters() {
        let alphabet = alphabet("o\nk\n");
        assert_eq!(alphabet, ["", "o", "k", " "]);
        // o o _ o k k（空格），下划线是“没有字”。
        let best = [1, 1, 0, 1, 2, 2, 3];
        let steps = NdTensor::<f32, 2>::from_fn([best.len(), 4], |[step, class]| {
            if best[step] == class { 0.9 } else { 0.0 }
        });
        let (text, confidence) = decode(steps.view(), &alphabet);
        assert_eq!(text, "ook ");
        assert!((confidence - 0.9).abs() < 1e-5);
    }
}
