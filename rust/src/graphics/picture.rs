use std::io::{self, Cursor, Read};
use std::path::Path;
use std::sync::Arc;

use flate2::read::ZlibDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, ImageFormat};

use super::Pixmap;
use crate::song::SongResource;

/// スプライトシートの大きさの上限。GPUの上限が分からないときに使う値と同じ
const MAX_SHEET_SIZE: u32 = 4096;

/// 読み込んだ画像。動く画像はコマを並べた一枚にする
#[derive(Debug, Clone)]
pub struct Picture {
    pub pixmap: Arc<Pixmap>,
    pub frame_count: usize,
    pub frame_width: u32,
    pub frame_height: u32,
    pub columns: usize,
    pub rows: usize,
}

impl From<Pixmap> for Picture {
    fn from(pixmap: Pixmap) -> Self {
        Self {
            frame_count: 1,
            frame_width: pixmap.width(),
            frame_height: pixmap.height(),
            columns: 1,
            rows: 1,
            pixmap: Arc::new(pixmap),
        }
    }
}

impl Picture {
    /// 読めない場合は `None`
    pub fn load(resource: &SongResource) -> Option<Self> {
        let is_file = match resource.local_path() {
            Some(path) => path.is_file(),
            None => !resource.is_directory() && resource.exists().unwrap_or(false),
        };
        if !is_file {
            return None;
        }
        let name = resource.name();
        resource
            .read()
            .and_then(|data| Self::decode(&data, &name))
            .inspect_err(|error| {
                let path = resource.display_path();
                log::warn!("BGAファイル読み込み失敗。{path} : {error}");
            })
            .ok()
    }

    pub fn load_file(path: &Path) -> Option<Self> {
        Self::load(&SongResource::from(path))
    }

    /// 拡張子で決める形式以外は、中身から形式を判断する
    pub fn decode(data: &[u8], name: &str) -> io::Result<Self> {
        let name = name.to_lowercase();
        if name.ends_with(".cim") {
            return decode_cim(data).map(Self::from);
        }
        let format = if name.ends_with(".tga") {
            ImageFormat::Tga
        } else {
            image::guess_format(data).map_err(io::Error::other)?
        };
        if format == ImageFormat::WebP {
            return decode_webp(data);
        }
        let image = image::load_from_memory_with_format(data, format).map_err(io::Error::other)?;
        Ok(to_pixmap(image.into_rgba8())?.into())
    }
}

fn to_pixmap(image: image::RgbaImage) -> io::Result<Pixmap> {
    let (width, height) = image.dimensions();
    let pixmap = Pixmap::from_rgba(width, height, image.into_raw());
    pixmap.ok_or_else(|| io::Error::other("invalid image size"))
}

/// libGDX の圧縮した `Pixmap`
fn decode_cim(data: &[u8]) -> io::Result<Pixmap> {
    let mut input = ZlibDecoder::new(data);
    let mut read_int = || {
        let mut value = [0; 4];
        input.read_exact(&mut value)?;
        Ok::<_, io::Error>(u32::from_be_bytes(value))
    };
    let (width, height, format) = (read_int()?, read_int()?, read_int()?);
    let mut pixels = Vec::new();
    input.read_to_end(&mut pixels)?;
    // libGDX の gdx2d の形式番号
    let rgba: Vec<u8> = match format {
        1 => pixels.iter().flat_map(|&a| [255, 255, 255, a]).collect(),
        2 => pixels
            .as_chunks()
            .0
            .iter()
            .flat_map(|&[l, a]| [l, l, l, a])
            .collect(),
        3 => pixels
            .as_chunks()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        4 => pixels,
        5 | 6 => {
            let expand = |value: u16, bits: u32| {
                let maximum = (1_u32 << bits) - 1;
                ((u32::from(value) & maximum) * 255 / maximum) as u8
            };
            let colors = pixels.as_chunks().0.iter().map(|&c| u16::from_le_bytes(c));
            colors
                .flat_map(|c| match format {
                    5 => [expand(c >> 11, 5), expand(c >> 5, 6), expand(c, 5), 255],
                    _ => [12, 8, 4, 0].map(|shift| expand(c >> shift, 4)),
                })
                .collect()
        }
        _ => return Err(io::Error::other(format!("unknown pixmap format {format}"))),
    };
    Pixmap::from_rgba(width, height, rgba)
        .ok_or_else(|| io::Error::other("Couldn't read Pixmap from file"))
}

fn decode_webp(data: &[u8]) -> io::Result<Picture> {
    let decoder = WebPDecoder::new(Cursor::new(data)).map_err(io::Error::other)?;
    if !decoder.has_animation() {
        let image = image::load_from_memory_with_format(data, ImageFormat::WebP);
        return Ok(to_pixmap(image.map_err(io::Error::other)?.into_rgba8())?.into());
    }
    let frames = decoder.into_frames().collect_frames();
    let frames = frames.map_err(io::Error::other)?;
    let frames: Vec<_> = frames
        .into_iter()
        .map(|frame| to_pixmap(frame.into_buffer()))
        .collect::<io::Result<_>>()?;
    sprite_sheet(&frames).ok_or_else(|| io::Error::other("no frames"))
}

fn sprite_sheet(frames: &[Pixmap]) -> Option<Picture> {
    let frame_width = frames.iter().map(Pixmap::width).max()?;
    let frame_height = frames.iter().map(Pixmap::height).max()?;
    let limit = |size: u32| (MAX_SHEET_SIZE / size.max(1)).max(1) as usize;
    let (columns, rows) = sheet_grid(
        frames.len(),
        [frame_width, frame_height].map(u64::from),
        [limit(frame_width), limit(frame_height)],
    );
    let (width, height) = (frame_width * columns as u32, frame_height * rows as u32);
    if width > MAX_SHEET_SIZE || height > MAX_SHEET_SIZE {
        log::warn!(
            "WebPのスプライトシートサイズが最大テクスチャサイズを超えています : {width}x{height} max={MAX_SHEET_SIZE}"
        );
    }
    let mut pixmap = Pixmap::new(width, height);
    for (index, frame) in frames.iter().enumerate() {
        let x = (index % columns) as i32 * frame_width as i32;
        let y = (index / columns) as i32 * frame_height as i32;
        pixmap.draw(frame, x, y);
    }
    Some(Picture {
        pixmap: Arc::new(pixmap),
        frame_count: frames.len(),
        frame_width,
        frame_height,
        columns,
        rows,
    })
}

/// 正方形に近く、余りの出ない並べ方(列, 行)。無ければ上限に収まる並べ方
fn sheet_grid(
    frames: usize,
    [width, height]: [u64; 2],
    [max_columns, max_rows]: [usize; 2],
) -> (usize, usize) {
    let exact = (1..=frames.min(max_columns))
        .filter(|columns| frames.is_multiple_of(*columns) && frames / columns <= max_rows)
        .map(|columns| (columns, frames / columns))
        .min_by_key(|&(columns, rows)| (width * columns as u64).abs_diff(height * rows as u64));
    if let Some(grid) = exact {
        return grid;
    }
    let mut columns = frames.min(max_columns);
    while columns > 1
        && (columns as u64 - 1) * width >= frames.div_ceil(columns) as u64 * height
        && frames.div_ceil(columns - 1) <= max_rows
    {
        columns -= 1;
    }
    (columns, frames.div_ceil(columns))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_are_close_to_square() {
        assert_eq!(sheet_grid(12, [100, 100], [40, 40]), (3, 4));
        assert_eq!(sheet_grid(12, [100, 300], [40, 13]), (6, 2));
        assert_eq!(sheet_grid(7, [1000, 1000], [4, 4]), (3, 3));
        assert_eq!(sheet_grid(1, [5000, 10], [1, 409]), (1, 1));
    }

    #[test]
    fn decodes_png_and_cim() {
        let pixels = [255, 0, 0, 255, 0, 255, 0, 128];
        let mut png = Vec::new();
        let image = image::RgbaImage::from_raw(2, 1, pixels.to_vec()).unwrap();
        image
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let picture = Picture::decode(&png, "a.bmp").unwrap();
        assert_eq!(picture.pixmap.pixels(), pixels);

        let mut raw = Vec::new();
        for value in [2_u32, 1, 4] {
            raw.extend(value.to_be_bytes());
        }
        raw.extend(pixels);
        let mut cim = Vec::new();
        let level = flate2::Compression::default();
        flate2::read::ZlibEncoder::new(&raw[..], level)
            .read_to_end(&mut cim)
            .unwrap();
        let picture = Picture::decode(&cim, "a.cim").unwrap();
        assert_eq!(picture.pixmap.pixels(), pixels);
        assert!(Picture::decode(b"not an image", "a.png").is_err());
    }
}
