use crate::{engine::Work, recipe::DateOrder};
use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, imageops::FilterType};
use regex::Regex;
use std::sync::LazyLock;
use time::Date;
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

const MAX_TEXT: usize = 128 * 1024;
const MAX_PAGES: u32 = 24;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Fields {
    pub vendor: String,
    pub number: String,
    pub date: String,
    pub total: String,
}

fn iso(year: i32, month: u8, day: u8) -> Option<String> {
    if !(1000..=9999).contains(&year) {
        return None;
    }
    Date::from_calendar_date(year, month.try_into().ok()?, day)
        .ok()
        .map(|d| d.to_string())
}

pub fn valid_date(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    let mut pieces = s.split('-');
    let date = (|| {
        iso(
            pieces.next()?.parse().ok()?,
            pieces.next()?.parse().ok()?,
            pieces.next()?.parse().ok()?,
        )
    })();
    date.as_deref() == Some(s)
}

fn find_date(line: &str, order: DateOrder) -> Option<String> {
    static DATES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)\b(?:([0-9]{4})[-./]([0-9]{1,2})[-./]([0-9]{1,2})|",
            r"([0-9]{1,2})[-./]([0-9]{1,2})[-./]([0-9]{4})|",
            r"([a-z]{3,9})[ -]+([0-9]{1,2}),?[ -]+([0-9]{4})|",
            r"([0-9]{1,2})[ -]+([a-z]{3,9}),?[ -]+([0-9]{4}))\b"
        ))
        .unwrap()
    });
    DATES.captures_iter(line).find_map(|cap| {
        let part = |i| cap.get(i).and_then(|s| s.as_str().parse::<u8>().ok());
        let year = |i| cap.get(i).and_then(|s| s.as_str().parse::<i32>().ok());
        if let Some(y) = year(1) {
            iso(y, part(2)?, part(3)?)
        } else if let Some(y) = year(6) {
            let (a, b) = (part(4)?, part(5)?);
            if a > 12 || b <= 12 && order == DateOrder::DayFirst {
                iso(y, b, a)
            } else {
                iso(y, a, b)
            }
        } else {
            let (m, d, y) = if cap.get(7).is_some() {
                (7, 8, 9)
            } else {
                (11, 10, 12)
            };
            let name = cap[m].to_ascii_lowercase();
            let month = [
                "january",
                "february",
                "march",
                "april",
                "may",
                "june",
                "july",
                "august",
                "september",
                "october",
                "november",
                "december",
            ]
            .iter()
            .position(|s| s.starts_with(&name))?;
            iso(year(y)?, month as u8 + 1, part(d)?)
        }
    })
}

fn compact(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(96)
        .collect()
}

pub fn parse(text: &str, order: DateOrder) -> Fields {
    static VENDOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:vendor|supplier|from|merchant)\s*[:\-]\s*(.+)").unwrap()
    });
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:invoice|inv|receipt|bill)\.?\s*(?:(?:id|number|num|no)\b\.?)?\s*[:#\-]*\s*([a-z0-9][a-z0-9._/-]{0,63})").unwrap()
    });
    static TOTAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(grand total|total due|amount due|balance due|total)\b\s*[:=]?\s*((?:[a-z]{3}\s*)?[-+€$£¥₹]?\s*[0-9][0-9., ]*(?:\s*[a-z]{3}\b)?)").unwrap()
    });
    let mut fields = Fields::default();
    let mut first_line = None;
    let (mut date_rank, mut total_rank) = (0, 0);
    for line in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        let line = compact(line);
        let lower = line.to_ascii_lowercase();
        if fields.vendor.is_empty()
            && let Some(cap) = VENDOR.captures(&line)
        {
            fields.vendor = compact(&cap[1]);
        }
        if first_line.is_none()
            && line.chars().any(char::is_alphabetic)
            && !["inv", "receipt", "date", "bill", "total", "due", "amount"]
                .iter()
                .any(|s| lower.starts_with(s))
        {
            first_line = Some(line.clone());
        }
        if fields.number.is_empty()
            && let Some(cap) = NUMBER.captures(&line)
            && cap[1].chars().any(|c| c.is_ascii_digit())
        {
            fields.number = cap[1].trim_end_matches('.').into();
        }
        let rank = if lower.contains("due") {
            1
        } else if lower.contains("invoice date") || lower.contains("issued") {
            4
        } else if lower.contains("date") {
            3
        } else {
            2
        };
        if rank > date_rank
            && let Some(date) = find_date(&line, order)
        {
            fields.date = date;
            date_rank = rank;
        }
        if let Some(cap) = TOTAL.captures(&line) {
            let rank = match cap[1].to_ascii_lowercase().as_str() {
                "grand total" => 3,
                "total" => 1,
                _ => 2,
            };
            if rank >= total_rank {
                fields.total = compact(&cap[2]);
                total_rank = rank;
            }
        }
    }
    if fields.vendor.is_empty() {
        fields.vendor = first_line.unwrap_or_default();
    }
    fields
}

fn plain(data: &[u8]) -> Result<String> {
    ensure!(
        data.len() <= MAX_TEXT * 2,
        "Text source too large. Choose up to 128 KiB of UTF-8 text."
    );
    let text = if data.starts_with(b"\xff\xfe") || data.starts_with(b"\xfe\xff") {
        ensure!(data.len().is_multiple_of(2), "Incomplete UTF-16 text.");
        let read = if data[0] == 0xff {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let units: Vec<_> = data[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(read)
            .collect();
        String::from_utf16(&units)?
    } else {
        std::str::from_utf8(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data))
            .context("Save this text as UTF-8 or UTF-16 with a byte order mark.")?
            .to_owned()
    };
    ensure!(
        !text.contains('\0'),
        "This appears to be binary data, not a text file."
    );
    Ok(text)
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn recognize(engine: &OcrEngine, bitmap: SoftwareBitmap) -> Result<String> {
    let result = engine
        .RecognizeAsync(&bitmap)?
        .get()
        .context("Windows OCR could not read these pixels.")?;
    bitmap.Close()?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        lines.push(line.Text()?.to_string());
    }
    Ok(lines.join("\n"))
}

fn from_image(engine: &OcrEngine, image: &DynamicImage) -> Result<String> {
    let edge = OcrEngine::MaxImageDimension()?.min(3600);
    let smaller;
    let image = if image.width().max(image.height()) > edge {
        smaller = image.resize(edge, edge, FilterType::Triangle);
        &smaller
    } else {
        image
    };
    let gray = image.to_luma_alpha8();
    let mut pixels = Vec::with_capacity((gray.width() * gray.height()) as usize);
    for p in gray.pixels() {
        let alpha = u16::from(p[1]);
        pixels.push((255 - ((255 - u16::from(p[0])) * alpha + 127) / 255) as u8);
    }
    let writer = DataWriter::new()?;
    writer.WriteBytes(&pixels)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Gray8,
        gray.width() as i32,
        gray.height() as i32,
    )?;
    recognize(engine, bitmap)
}

fn from_pdf(engine: &OcrEngine, data: &[u8], work: &Work<'_>) -> Result<String> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
    writer.WriteBytes(data)?;
    ensure!(
        writer.StoreAsync()?.get()? as usize == data.len(),
        "Incomplete PDF stream."
    );
    writer.DetachStream()?;
    stream.Seek(0)?;
    let pdf = PdfDocument::LoadFromStreamAsync(&stream)?
        .get()
        .context("Can't render the PDF. Choose an unlocked, readable document.")?;
    let count = pdf.PageCount()?;
    ensure!(
        (1..=MAX_PAGES).contains(&count),
        "Choose an invoice PDF with 1–{MAX_PAGES} pages."
    );
    let edge = OcrEngine::MaxImageDimension()?.min(2600) as f32;
    let mut text = String::new();
    for i in 0..count {
        work.part(
            i as usize,
            count as usize,
            &format!("Reading PDF page {} of {count}", i + 1),
        )?;
        let page = pdf.GetPage(i)?;
        let size = page.Size()?;
        ensure!(
            size.Width.is_finite()
                && size.Height.is_finite()
                && size.Width > 0.
                && size.Height > 0.,
            "This PDF page has invalid dimensions."
        );
        let scale = edge / size.Width.max(size.Height);
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth((size.Width * scale).round().max(1.) as u32)?;
        options.SetDestinationHeight((size.Height * scale).round().max(1.) as u32)?;
        let pixels = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&pixels, &options)?
            .get()?;
        page.Close()?;
        work.check()?;
        pixels.Seek(0)?;
        let decoder = BitmapDecoder::CreateAsync(&pixels)?.get()?;
        let bitmap = decoder
            .GetSoftwareBitmapConvertedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
            )?
            .get()?;
        if i != 0 {
            text.push_str("\n\n");
        }
        text.push_str(&recognize(engine, bitmap)?);
        ensure!(
            text.len() <= MAX_TEXT,
            "Extracted text exceeds 128 KiB. Split the PDF first."
        );
    }
    Ok(text)
}

pub fn extract(
    ext: &str,
    data: &[u8],
    image: Option<&DynamicImage>,
    work: &Work<'_>,
) -> Result<String> {
    let text = if matches!(ext, "txt" | "md" | "csv" | "log") {
        plain(data)?
    } else if ext == "pdf" || image.is_some() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .context("Could not start Windows Runtime.")?;
        let _apartment = Apartment;
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().context(
            "Windows OCR is unavailable. Install an OCR language for your Windows profile.",
        )?;
        if let Some(image) = image {
            from_image(&engine, image)?
        } else {
            from_pdf(&engine, data, work)?
        }
    } else {
        bail!("Extract text needs a PDF, still image, TXT, CSV, Markdown or log file.");
    };
    ensure!(
        !text.trim().is_empty(),
        "No text found. Check the scan or OCR language, or try a clearer image."
    );
    ensure!(
        text.len() <= MAX_TEXT,
        "Extracted text exceeds 128 KiB. Split the document first."
    );
    Ok(text)
}
