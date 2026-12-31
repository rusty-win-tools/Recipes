use crate::{
    engine::Work,
    recipe::{Effect, Format, Step},
};
use anyhow::{Context, Result, bail, ensure};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage, RgbaImage,
    codecs::{jpeg::JpegEncoder, png::PngDecoder},
    imageops::FilterType,
    metadata::Orientation,
};
use std::io::Cursor;

const SIDE: u32 = 16_384;
const MAX_BYTES: u64 = 160 * 1024 * 1024;

pub fn supported(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "jfif" | "png" | "bmp" | "webp")
}

fn bounds((width, height): (u32, u32), bytes: u64) -> Result<()> {
    ensure!(
        (1..=SIDE).contains(&width)
            && (1..=SIDE).contains(&height)
            && u64::from(width) * u64::from(height) <= 32_000_000
            && bytes <= MAX_BYTES,
        "Image is {width} × {height}. Use up to 32 megapixels, 16,384 px per side and 160 MiB decoded."
    );
    Ok(())
}

fn webp(bytes: &[u8]) -> Result<(DynamicImage, Orientation)> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes))?;
    decoder.set_memory_limit(16 * 1024 * 1024);
    ensure!(
        !decoder.is_animated(),
        "Animated WebP isn't supported. Select a still photo."
    );
    let (width, height) = decoder.dimensions();
    let len = decoder.output_buffer_size().context("Image too large.")?;
    bounds((width, height), len as u64)?;
    let orientation = decoder
        .exif_metadata()?
        .and_then(|v| Orientation::from_exif_chunk(&v))
        .unwrap_or(Orientation::NoTransforms);
    let mut pixels = vec![0; len];
    decoder.read_image(&mut pixels)?;
    let image = if decoder.has_alpha() {
        DynamicImage::ImageRgba8(
            RgbaImage::from_raw(width, height, pixels).context("Invalid WebP pixels.")?,
        )
    } else {
        DynamicImage::ImageRgb8(
            RgbImage::from_raw(width, height, pixels).context("Invalid WebP pixels.")?,
        )
    };
    Ok((image, orientation))
}

fn decode(bytes: &[u8], format: ImageFormat) -> Result<(DynamicImage, Orientation)> {
    if format == ImageFormat::WebP {
        return webp(bytes);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(SIDE);
    limits.max_image_height = Some(SIDE);
    limits.max_alloc = Some(MAX_BYTES);
    let mut decoder: Box<dyn ImageDecoder + '_> = if format == ImageFormat::Png {
        let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits)?;
        ensure!(
            !decoder.is_apng()?,
            "Animated PNG isn't supported. Select a still photo."
        );
        Box::new(decoder)
    } else {
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        reader.limits(limits);
        Box::new(reader.into_decoder()?)
    };
    bounds(decoder.dimensions(), decoder.total_bytes())?;
    let orientation = decoder.orientation()?;
    Ok((DynamicImage::from_decoder(decoder)?, orientation))
}

pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub pixels: RgbaImage,
}

pub struct Photo {
    pub image: DynamicImage,
    format: ImageFormat,
    quality: u8,
}

impl Photo {
    pub fn read(bytes: &[u8], ext: &str) -> Result<Self> {
        let format = match ext {
            "jpg" | "jpeg" | "jfif" => ImageFormat::Jpeg,
            "png" => ImageFormat::Png,
            "webp" => ImageFormat::WebP,
            "bmp" => ImageFormat::Bmp,
            _ => bail!("Image steps require a still JPEG, PNG, BMP or WebP."),
        };
        ensure!(
            image::guess_format(bytes).ok() == Some(format),
            "The photo contents don't match its extension. Check the original file."
        );
        let (mut image, orientation) =
            decode(bytes, format).context("Can't decode this still image")?;
        image.apply_orientation(orientation);
        let image = if image.color().has_alpha() {
            DynamicImage::ImageRgba8(image.into_rgba8())
        } else {
            DynamicImage::ImageRgb8(image.into_rgb8())
        };
        Ok(Self {
            image,
            format,
            quality: 90,
        })
    }

    pub fn thumbnail(&self) -> Thumbnail {
        Thumbnail {
            width: self.image.width(),
            height: self.image.height(),
            pixels: self.image.thumbnail(148, 96).into_rgba8(),
        }
    }

    pub fn apply(&mut self, step: &Step, work: &Work<'_>) -> Result<()> {
        work.step(step.label())?;
        match *step {
            Step::Resize { width, height } => {
                if self.image.width() > width || self.image.height() > height {
                    // Filter premultiplied colors so transparent pixels don't tint visible edges.
                    alpha(&mut self.image, true, work)?;
                    self.image = self.image.resize(width, height, FilterType::Lanczos3);
                    alpha(&mut self.image, false, work)?;
                }
            }
            Step::Adjust { effect } => {
                self.image = match effect {
                    Effect::RotateLeft => self.image.rotate270(),
                    Effect::RotateRight => self.image.rotate90(),
                    Effect::Flip => self.image.fliph(),
                    Effect::Grayscale => self.image.grayscale().into_rgba8().into(),
                };
            }
            Step::Convert { format, quality } => {
                self.format = match format {
                    Format::Jpeg => ImageFormat::Jpeg,
                    Format::Png => ImageFormat::Png,
                    Format::WebP => ImageFormat::WebP,
                };
                self.quality = quality;
            }
            _ => bail!("Expected an image step."),
        }
        Ok(())
    }

    pub fn encode(mut self, work: &Work<'_>) -> Result<(String, Vec<u8>)> {
        work.step("Encoding photo")?;
        let mut output = Cursor::new(Vec::new());
        let ext = match self.format {
            ImageFormat::Jpeg => {
                if let Some(pixels) = self.image.as_mut_rgba8() {
                    for row in pixels.rows_mut() {
                        work.check()?;
                        for pixel in row {
                            let a = u16::from(pixel[3]);
                            for c in &mut pixel.0[..3] {
                                *c = (255 - ((255 - u16::from(*c)) * a + 127) / 255) as u8;
                            }
                        }
                    }
                }
                JpegEncoder::new_with_quality(&mut output, self.quality)
                    .encode_image(&DynamicImage::ImageRgb8(self.image.into_rgb8()))?;
                "jpg"
            }
            format => {
                if format == ImageFormat::WebP {
                    ensure!(
                        self.image.width().max(self.image.height()) <= 16_383,
                        "Resize to less than 16,384 pixels for WebP."
                    );
                }
                self.image.write_to(&mut output, format)?;
                format.extensions_str()[0]
            }
        };
        work.check()?;
        Ok((ext.into(), output.into_inner()))
    }
}

fn alpha(image: &mut DynamicImage, premultiply: bool, work: &Work<'_>) -> Result<()> {
    if let Some(pixels) = image.as_mut_rgba8() {
        for row in pixels.rows_mut() {
            work.check()?;
            for pixel in row {
                let a = u16::from(pixel[3]);
                if a != 255 {
                    for c in &mut pixel.0[..3] {
                        let v = u16::from(*c);
                        *c = if a == 0 {
                            0
                        } else if premultiply {
                            ((v * a + 127) / 255) as u8
                        } else {
                            ((v * 255 + a / 2) / a).min(255) as u8
                        };
                    }
                }
            }
        }
    }
    Ok(())
}
