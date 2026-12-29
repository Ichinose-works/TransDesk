//! 补图模型：底下是照片或花纹时，把擦掉字的地方照周围重新画出来。用 rten 在 CPU 上跑，图片不出本机。
//!
//! 模型是 LaMa，有 200 多 MB，不随安装包带，用户在设置里点了才下载。

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use image::{
    imageops::{self, FilterType},
    Rgb, RgbImage,
};
use reqwest::Client;
use rten::Model;
use rten_tensor::{prelude::*, NdTensor};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::{
    erase::{mask, Frame},
    error::{AppError, AppResult},
    ocr::Quad,
    providers::cancelled,
};

/// Carve 从原版 big-lama 转出来的 ONNX，Apache 2.0 许可。固定到这一次提交。
const SOURCE: &str =
    "https://huggingface.co/Carve/LaMa-ONNX/resolve/c3c0c9e468934d62e79c329e35d82dd09ff8c444/lama_fp32.onnx";
const SHA256: &str = "1faef5301d78db7dda502fe59966957ec4b79dd64e16f03ed96913c7a4eb68d6";
pub const BYTES: u64 = 208_044_816;
const FILE_NAME: &str = "lama_fp32.onnx";

/// 模型只收这么大的图。
const SIDE: u32 = 512;
/// 一次看的范围至少是行高的这么多倍，四周才有东西可以参照。
const VIEW_LINES: f32 = 5.0;

pub fn path(directory: &Path) -> PathBuf {
    directory.join(FILE_NAME)
}

/// 下载时核对过内容，平时只看大小。自己下载了放进来的也认。
pub fn is_ready(directory: &Path) -> bool {
    fs::metadata(path(directory)).is_ok_and(|file| file.len() == BYTES)
}

pub fn remove(directory: &Path) -> AppResult<()> {
    match fs::remove_file(path(directory)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// 下载模型，边下边报告已经收到多少字节。内容核对无误才放到正式的位置。
pub async fn download(
    directory: &Path,
    mut on_progress: impl FnMut(u64),
    cancel: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    // 下载地址会转到文件服务器，应用平时用的客户端不跟着跳转。
    let http = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()?;
    fs::create_dir_all(directory)?;
    let partial = directory.join(format!("{FILE_NAME}.part"));
    let result = fetch(&http, SOURCE, SHA256, &partial, &mut on_progress, cancel).await;
    match result {
        Ok(()) => Ok(fs::rename(&partial, path(directory))?),
        Err(error) => {
            let _ = fs::remove_file(&partial);
            Err(error)
        }
    }
}

async fn fetch(
    http: &Client,
    url: &str,
    expected: &str,
    partial: &Path,
    on_progress: &mut impl FnMut(u64),
    cancel: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    let mut response = tokio::select! {
        response = http.get(url).send() => response?,
        _ = cancelled(cancel) => return Err(AppError::Cancelled),
    };
    if !response.status().is_success() {
        return Err(AppError::Input(format!("补图模型下载不了（HTTP {}），过一会儿再试。", response.status().as_u16())));
    }
    let mut file = fs::File::create(partial)?;
    let (mut digest, mut received, mut reported) = (Sha256::new(), 0u64, 0u64);
    loop {
        let chunk = tokio::select! {
            chunk = response.chunk() => chunk?,
            _ = cancelled(cancel) => return Err(AppError::Cancelled),
        };
        let Some(chunk) = chunk else { break };
        file.write_all(&chunk)?;
        digest.update(&chunk);
        received += chunk.len() as u64;
        // 每满 1 MB 说一次就够了。
        if received - reported >= 1_000_000 {
            reported = received;
            on_progress(received);
        }
    }
    file.sync_all()?;
    let found: String = digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if found != expected {
        return Err(AppError::Input("下载到的补图模型不完整，或者内容不对，没有留下。再下载一次试试。".into()));
    }
    Ok(())
}

/// 把 quads 盖住的地方重新画。image 里别的文字已经擦掉了，不会被当成背景画进来。
/// 每画完一块说一声画了几分之几。
pub fn inpaint(
    directory: &Path,
    image: &RgbImage,
    quads: &[Quad],
    on_progress: &dyn Fn(f32),
    cancelled: &dyn Fn() -> bool,
) -> AppResult<RgbImage> {
    let broken = |error: &dyn std::fmt::Display| AppError::Ocr(format!("补图模型用不了，在设置里删掉重新下载再试：{error}"));
    let model = Model::load_file(path(directory)).map_err(|error| broken(&error))?;
    let mut run = |view: &RgbImage, hole: &NdTensor<f32, 4>| -> AppResult<RgbImage> {
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, SIDE as usize, SIDE as usize]);
        for (x, y, pixel) in view.enumerate_pixels() {
            for channel in 0..3 {
                input[[0, channel, y as usize, x as usize]] = f32::from(pixel.0[channel]) / 255.0;
            }
        }
        let id = |name: &str| model.node_id(name).map_err(|error| broken(&error));
        let inputs = vec![(id("image")?, input.view().into()), (id("mask")?, hole.view().into())];
        let output = model.run(inputs, &[id("output")?], None).map_err(|error| broken(&error))?;
        let output = output.into_iter().next().ok_or_else(|| broken(&"没有输出"))?;
        let output: NdTensor<f32, 4> = output.try_into().map_err(|error| broken(&error))?;
        if output.shape() != [1, 3, SIDE as usize, SIDE as usize] {
            return Err(broken(&"输出的大小不对"));
        }
        Ok(RgbImage::from_fn(SIDE, SIDE, |x, y| {
            Rgb(std::array::from_fn(|channel| output[[0, channel, y as usize, x as usize]].clamp(0.0, 255.0) as u8))
        }))
    };
    patch(image, quads, &mut run, on_progress, cancelled)
}

/// 一块要看的范围。
#[derive(Debug, Clone, Copy, PartialEq)]
struct View {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// 以这一点为中心、边长 side 的一块，出了图就往里挪。
fn view_at(center: (f32, f32), side: u32, image: (u32, u32)) -> View {
    let place = |middle: f32, whole: u32| {
        let length = side.min(whole);
        ((middle - length as f32 / 2.0).max(0.0) as u32).min(whole - length)
    };
    View {
        x: place(center.0, image.0),
        y: place(center.1, image.1),
        width: side.min(image.0),
        height: side.min(image.1),
    }
}

/// 沿着每一行字一块一块地画。画过的地方就是后面那块的背景，接得上。
fn patch(
    image: &RgbImage,
    quads: &[Quad],
    run: &mut dyn FnMut(&RgbImage, &NdTensor<f32, 4>) -> AppResult<RgbImage>,
    on_progress: &dyn Fn(f32),
    cancelled: &dyn Fn() -> bool,
) -> AppResult<RgbImage> {
    let mut painted = image.clone();
    // 比擦的时候多画一点，字的描边和影子常常露在框外面。
    let line = |frame: &Frame| frame.width.min(frame.height);
    let grown = |quad: &Quad| {
        let frame = Frame::of(quad);
        frame.grown(0.12 * line(&frame))
    };
    let mut holes = mask(image, quads.iter().map(grown));

    let mut steps: Vec<(Frame, u32)> = Vec::new();
    for frame in quads.iter().map(grown) {
        let side = (VIEW_LINES * line(&frame)).ceil().max(SIDE as f32);
        // 只取中间六成，边上的参照不够。
        let (across, down) = ((frame.width / (0.6 * side)).ceil().max(1.0), (frame.height / (0.6 * side)).ceil().max(1.0));
        for row in 0..down as u32 {
            for column in 0..across as u32 {
                let (width, height) = (frame.width / across, frame.height / down);
                let corner = |u: f32, v: f32| frame.at(u, v);
                let (u, v) = (column as f32 * width, row as f32 * height);
                let piece = Quad([corner(u, v), corner(u + width, v), corner(u + width, v + height), corner(u, v + height)]);
                steps.push((Frame::of(&piece), side as u32));
            }
        }
    }

    for (index, (piece, side)) in steps.iter().enumerate() {
        on_progress(index as f32 / steps.len() as f32);
        let mut left = false;
        piece.each_pixel(image, |x, y, _, _| left |= holes.has(x, y));
        if !left {
            continue;
        }
        if cancelled() {
            return Err(AppError::Cancelled);
        }
        let view = view_at(piece.at(piece.width / 2.0, piece.height / 2.0), *side, image.dimensions());
        let seen = imageops::crop_imm(&painted, view.x, view.y, view.width, view.height).to_image();
        let seen = imageops::resize(&seen, SIDE, SIDE, FilterType::Triangle);
        let (step_x, step_y) = (view.width as f32 / SIDE as f32, view.height as f32 / SIDE as f32);
        let mut hole = NdTensor::<f32, 4>::zeros([1, 1, SIDE as usize, SIDE as usize]);
        for y in 0..SIDE {
            for x in 0..SIDE {
                // 缩小时一格盖住好几个像素，有一个要画就整格都画。
                let covered = |at: u32, step: f32, start: u32, length: u32| {
                    let low = (at as f32 * step) as u32;
                    let high = (((at + 1) as f32 * step).ceil() as u32).min(length);
                    start + low.min(high - 1)..start + high
                };
                let any = covered(y, step_y, view.y, view.height)
                    .any(|py| covered(x, step_x, view.x, view.width).any(|px| holes.has(px, py)));
                if any {
                    hole[[0, 0, y as usize, x as usize]] = 1.0;
                }
            }
        }
        let drawn = imageops::resize(&run(&seen, &hole)?, view.width, view.height, FilterType::Triangle);
        // 只收中间的部分；贴着图边的那几侧外面本来就没有东西，也收。
        let keep = |at: u32, length: u32, start: u32, whole: u32| {
            let margin = length / 8;
            (start == 0 || at >= margin) && (start + length == whole || at < length - margin)
        };
        for (x, y, pixel) in drawn.enumerate_pixels() {
            let (px, py) = (view.x + x, view.y + y);
            let inside = keep(x, view.width, view.x, image.width()) && keep(y, view.height, view.y, image.height());
            if inside && holes.has(px, py) {
                painted.put_pixel(px, py, *pixel);
                holes.clear(px, py);
            }
        }
    }
    on_progress(1.0);
    Ok(painted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(x: f32, y: f32, width: f32, height: f32) -> Quad {
        Quad([(x, y), (x + width, y), (x + width, y + height), (x, y + height)])
    }

    /// 假的模型：要画的地方全涂成绿色，不该画的地方涂成红色，露出来就是错。
    fn paint_green(_: &RgbImage, hole: &NdTensor<f32, 4>) -> AppResult<RgbImage> {
        Ok(RgbImage::from_fn(SIDE, SIDE, |x, y| {
            if hole[[0, 0, y as usize, x as usize]] > 0.0 { Rgb([0, 255, 0]) } else { Rgb([255, 0, 0]) }
        }))
    }

    #[test]
    fn a_long_line_is_repainted_from_end_to_end_and_nothing_else_changes() {
        let image = RgbImage::from_pixel(2400, 300, Rgb([90, 90, 90]));
        let quad = bar(20.0, 120.0, 2340.0, 40.0);
        let painted = patch(&image, &[quad], &mut paint_green, &|_| {}, &|| false).unwrap();
        for x in (20..2360).step_by(7) {
            assert_eq!(painted.get_pixel(x, 140).0, [0, 255, 0], "x = {x}");
        }
        for (x, y) in [(5, 140), (2380, 140), (1200, 100), (1200, 180)] {
            assert_eq!(painted.get_pixel(x, y).0, [90, 90, 90], "({x}, {y})");
        }
    }

    #[test]
    fn a_big_title_does_not_widen_the_hole_around_small_text() {
        let image = RgbImage::from_pixel(900, 500, Rgb([90, 90, 90]));
        let quads = [bar(40.0, 40.0, 800.0, 200.0), bar(300.0, 400.0, 200.0, 20.0)];
        let painted = patch(&image, &quads, &mut paint_green, &|_| {}, &|| false).unwrap();
        assert_eq!(painted.get_pixel(400, 410).0, [0, 255, 0]);
        assert_eq!((painted.get_pixel(400, 392).0, painted.get_pixel(400, 428).0), ([90, 90, 90], [90, 90, 90]));
    }

    #[test]
    fn views_stay_inside_the_picture() {
        assert_eq!(view_at((10.0, 10.0), 512, (2000, 300)), View { x: 0, y: 0, width: 512, height: 300 });
        assert_eq!(view_at((1990.0, 150.0), 512, (2000, 300)).x, 2000 - 512);
    }

    #[test]
    fn repainting_stops_when_asked_to() {
        let image = RgbImage::new(600, 600);
        let result = patch(&image, &[bar(10.0, 10.0, 200.0, 30.0)], &mut paint_green, &|_| {}, &|| true);
        assert!(matches!(result, Err(AppError::Cancelled)));
    }

    #[tokio::test]
    async fn a_download_with_the_wrong_content_is_refused() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/model", server.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = server.accept().await {
                let mut request = [0; 1024];
                let _ = socket.read(&mut request).await;
                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello").await;
            }
        });
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("model.part");
        let (_keep, mut cancel) = watch::channel(false);
        // “hello” 的 SHA-256。
        let right = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        fetch(&Client::new(), &url, right, &file, &mut |_| {}, &mut cancel).await.unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"hello");
        assert!(fetch(&Client::new(), &url, SHA256, &file, &mut |_| {}, &mut cancel).await.is_err());
    }
}
