//! 本机识字：PP-OCRv6 small 的检测和识别模型，用 rten 在 CPU 上跑。图片和文字都不出本机。
//!
//! 顺序是：找出每一行在哪（detect）、把每一行读成文字（recognize）、排成人读的顺序（layout）。

mod detect;
mod layout;
mod recognize;

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use image::{metadata::Orientation, DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage, RgbaImage};
use rten::Model;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

/// 解码后单边最多这么多像素，再大多半不是正常的图片。
const MAX_SIDE: u32 = 30_000;
/// 解码时最多占这么多内存。
const MAX_DECODED_BYTES: u64 = 600 * 1024 * 1024;

/// 原图里的一个四边形，从左上角起顺时针。坐标是像素。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Quad(pub [(f32, f32); 4]);

/// 一段文字（表格是一格）在图上占的地方，一行一个框。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub quads: Vec<Quad>,
    /// 竖排。
    pub vertical: bool,
}

/// 读出来的一行，或者一行里隔得比较开的一段。
#[derive(Debug, Clone)]
pub(crate) struct Line {
    pub quad: Quad,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    /// 照图上的换行来。
    pub lines: String,
    /// 把一段话里因为排版折开的行接回去。
    pub paragraphs: String,
    /// 上面两份文字按换行和制表符切开，每一小段在图上的位置，顺序和个数都对得上。
    pub line_areas: Vec<Area>,
    pub paragraph_areas: Vec<Area>,
    /// paragraph_areas 里有些是一句话折成的几行，这里把它们的序号串在一起。每个序号出现一次。
    pub flows: Vec<Vec<usize>>,
}

pub struct Engine {
    detector: Model,
    recognizer: Model,
    alphabet: Vec<String>,
}

impl Engine {
    pub fn load(directory: &Path) -> AppResult<Self> {
        let model = |name: &str| {
            Model::load_file(directory.join(name))
                .map_err(|error| AppError::Ocr(format!("识字模型 {name} 读不出来，重新安装 TransDesk 再试：{error}")))
        };
        Ok(Self {
            detector: model("det.onnx")?,
            recognizer: model("rec.onnx")?,
            alphabet: recognize::alphabet(&fs::read_to_string(directory.join("dict.txt"))?),
        })
    }

    /// 很长的图要读十几秒，每做完一小块问一次 cancelled，要停就停。
    pub fn read(&self, image: &RgbImage, cancelled: &dyn Fn() -> bool) -> AppResult<Reading> {
        let quads = detect::detect(&self.detector, image, cancelled)?;
        let lines = recognize::recognize(&self.recognizer, &self.alphabet, image, &quads, cancelled)?;
        Ok(layout::arrange(&lines))
    }
}

/// 第一次识字时才读模型，读好就留着。
pub struct Reader {
    directory: PathBuf,
    engine: Mutex<Option<Arc<Engine>>>,
}

impl Reader {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory, engine: Mutex::new(None) }
    }

    pub fn engine(&self) -> AppResult<Arc<Engine>> {
        let mut engine = self.engine.lock().map_err(failed)?;
        if let Some(ready) = engine.as_ref() {
            return Ok(ready.clone());
        }
        let loaded = Arc::new(Engine::load(&self.directory)?);
        *engine = Some(loaded.clone());
        Ok(loaded)
    }
}

pub(crate) fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::Ocr(format!("识字时出错：{error}"))
}

/// 把图片文件的内容解成像素。手机照片按里面记的方向转正，透明的地方当白底。
pub fn decode_image(bytes: &[u8]) -> AppResult<RgbImage> {
    let unreadable = |error: image::ImageError| match error {
        image::ImageError::Limits(_) => AppError::Input("这张图片太大了，裁小一点再试。".into()),
        _ => AppError::Input("这个文件打不开。支持 PNG、JPEG、WebP、BMP、GIF 和 TIFF 图片。".into()),
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    image.apply_orientation(orientation);
    Ok(flatten(image))
}

/// 剪贴板里的图，每个像素是红、绿、蓝、透明度四个字节。
pub fn from_rgba(width: u32, height: u32, mut bytes: Vec<u8>) -> Option<RgbImage> {
    // 有些程序放进剪贴板的图不填透明度，全是 0，其实是不透明的。
    if bytes.iter().skip(3).step_by(4).all(|alpha| *alpha == 0) {
        bytes.iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 255);
    }
    RgbaImage::from_raw(width, height, bytes).map(|image| flatten(image.into()))
}

fn flatten(image: DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let source = image.into_rgba8();
    RgbImage::from_fn(source.width(), source.height(), |x, y| {
        let [r, g, b, a] = source.get_pixel(x, y).0;
        let over_white = |channel: u8| {
            ((u32::from(channel) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8
        };
        Rgb([over_white(r), over_white(g), over_white(b)])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};

    fn engine() -> Engine {
        Engine::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/ocr")).unwrap()
    }

    fn png(image: impl Into<DynamicImage>) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.into().write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn transparent_pixels_become_white_paper() {
        let image = RgbaImage::from_fn(2, 1, |x, _| if x == 0 { Rgba([0, 0, 0, 0]) } else { Rgba([10, 20, 30, 255]) });
        let decoded = decode_image(&png(image)).unwrap();
        assert_eq!(decoded.get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(decoded.get_pixel(1, 0).0, [10, 20, 30]);
    }

    #[test]
    fn a_clipboard_picture_without_transparency_info_is_opaque() {
        let picture = from_rgba(2, 1, vec![1, 2, 3, 0, 4, 5, 6, 0]).unwrap();
        assert_eq!(picture.as_raw(), &[1, 2, 3, 4, 5, 6]);
        assert!(from_rgba(9, 9, vec![0; 8]).is_none());
    }

    #[test]
    fn files_that_are_not_images_are_explained() {
        let message = decode_image(b"not an image").unwrap_err().to_string();
        assert!(message.contains("PNG"), "{message}");
    }

    #[test]
    fn a_blank_image_reads_as_nothing() {
        let blank = RgbImage::from_pixel(200, 80, Rgb([240, 240, 240]));
        assert_eq!(engine().read(&blank, &|| false).unwrap(), Reading::default());
    }

    #[test]
    fn reading_stops_when_asked_to() {
        let blank = RgbImage::from_pixel(200, 80, Rgb([240, 240, 240]));
        assert!(matches!(engine().read(&blank, &|| true), Err(AppError::Cancelled)));
    }

    #[test]
    fn a_screenshot_with_two_columns_is_read_column_by_column() {
        let image = decode_image(include_bytes!("fixtures/two-columns.png")).unwrap();
        let reading = engine().read(&image, &|| false).unwrap();
        assert_eq!(reading.paragraphs, include_str!("fixtures/two-columns.txt").replace("\r\n", "\n").trim_end());
    }
}
