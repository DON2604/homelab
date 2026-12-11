use std::{
    fs::File,
    io::{BufRead, BufReader, Cursor, Seek},
    path::Path,
};

use anyhow::Context;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, metadata::Orientation};
use mozjpeg::{ColorSpace, Decompress, Marker};

/// Decodes an image and applies its EXIF orientation, matching what
/// `cv2.imread`/`cv2.imdecode` hand to the face models.
pub fn decode_oriented<R: BufRead + Seek>(reader: ImageReader<R>) -> anyhow::Result<DynamicImage> {
    let mut decoder = reader.with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(img)
}

pub fn open_oriented(path: &Path) -> anyhow::Result<DynamicImage> {
    decode_oriented(ImageReader::open(path)?)
}

pub fn decode_bytes_oriented(bytes: &[u8]) -> anyhow::Result<DynamicImage> {
    decode_oriented(ImageReader::new(Cursor::new(bytes)))
}

/// Decodes an image for downscaling, returning it with its EXIF orientation
/// still to be applied (cheaper once it is small). JPEGs are decoded by
/// libjpeg-turbo with DCT scaling at the smallest size where a side is at
/// least `min_size`, which skips most of the work for large photos. At 1/8
/// scale each pixel is the exact average of an 8x8 block, so the result is a
/// clean box-filtered downscale.
pub fn open_reduced(path: &Path, min_size: usize) -> anyhow::Result<(DynamicImage, Orientation)> {
    let mut reader = BufReader::new(File::open(path)?);
    if reader.fill_buf()?.starts_with(&[0xFF, 0xD8, 0xFF]) {
        match decode_jpeg_scaled(path, min_size) {
            Ok(Some(decoded)) => return Ok(decoded),
            Ok(None) => {}
            Err(err) => tracing::debug!("Scaled JPEG decode failed for {}: {err:#}", path.display()),
        }
    }
    let mut decoder = ImageReader::new(reader).with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation()?;
    Ok((DynamicImage::from_decoder(decoder)?, orientation))
}

/// `None` for CMYK JPEGs, which libjpeg can't convert to RGB and are left to
/// the `image` crate.
fn decode_jpeg_scaled(path: &Path, min_size: usize) -> anyhow::Result<Option<(DynamicImage, Orientation)>> {
    // libjpeg reports errors by unwinding out of its callbacks.
    let decoded = std::panic::catch_unwind(|| -> std::io::Result<_> {
        let mut decoder = Decompress::with_markers(&[Marker::APP(1)]).from_path(path)?;
        if matches!(decoder.color_space(), ColorSpace::JCS_CMYK | ColorSpace::JCS_YCCK) {
            return Ok(None);
        }
        let orientation = decoder
            .markers()
            .find_map(|m| m.data.strip_prefix(b"Exif\0\0"))
            .and_then(Orientation::from_exif_chunk)
            .unwrap_or(Orientation::NoTransforms);
        let (width, height) = decoder.size();
        let scaled = |len: usize, n: usize| (len * n).div_ceil(8);
        let numerator = [1, 2, 4]
            .into_iter()
            .find(|&n| scaled(width, n) >= min_size || scaled(height, n) >= min_size)
            .unwrap_or(8);
        decoder.scale(numerator as u8);

        let mut started = decoder.rgb()?;
        let (width, height) = (started.width() as u32, started.height() as u32);
        let pixels: Vec<u8> = started.read_scanlines()?;
        Ok(Some((width, height, pixels, orientation)))
    })
    .map_err(|panic| anyhow::anyhow!("{}", panic_message(&panic)))??;

    let Some((width, height, pixels, orientation)) = decoded else {
        return Ok(None);
    };
    let img = RgbImage::from_raw(width, height, pixels).context("JPEG decoder returned a truncated buffer")?;
    Ok(Some((DynamicImage::ImageRgb8(img), orientation)))
}

fn panic_message(panic: &Box<dyn std::any::Any + Send>) -> &str {
    panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("JPEG decoding failed")
}
