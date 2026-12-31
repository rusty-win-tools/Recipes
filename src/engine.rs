use crate::{
    documents::{self, Fields},
    photo::{self, Photo, Thumbnail},
    recipe::{self, Group, Recipe, Step},
    storage::{self, MAX_FILES, file_name},
};
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use time::OffsetDateTime;

const FILE_LIMIT: u64 = 128 * 1024 * 1024;
const BATCH_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
pub const CHUNK: usize = 128 * 1024;

#[derive(Default, Clone)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub partial: f32,
    pub stage: String,
    pub subject: String,
}

pub struct Work<'a> {
    stop: &'a AtomicBool,
    notify: &'a dyn Fn(Progress),
    progress: RefCell<Progress>,
    phase: Cell<(usize, usize)>,
}

impl<'a> Work<'a> {
    pub fn new(stop: &'a AtomicBool, notify: &'a dyn Fn(Progress)) -> Self {
        Self {
            stop,
            notify,
            progress: RefCell::default(),
            phase: Cell::new((0, 1)),
        }
    }

    pub fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), "Cancelled.");
        Ok(())
    }

    pub fn at(&self, done: usize, total: usize, stage: &str, subject: &str) -> Result<()> {
        self.phase.set((0, 1));
        self.progress.replace(Progress {
            done,
            total,
            partial: 0.,
            stage: stage.into(),
            subject: subject.into(),
        });
        (self.notify)(self.progress.borrow().clone());
        self.check()
    }

    pub fn step(&self, stage: &str) -> Result<()> {
        self.progress.borrow_mut().stage = stage.into();
        (self.notify)(self.progress.borrow().clone());
        self.check()
    }

    fn phase(&self, index: usize, count: usize) {
        self.phase.set((index, count));
        self.progress.borrow_mut().partial = index as f32 / count as f32;
    }

    pub fn part(&self, done: usize, total: usize, stage: &str) -> Result<()> {
        let (index, count) = self.phase.get();
        self.progress.borrow_mut().partial =
            (index as f32 + done as f32 / total.max(1) as f32) / count as f32;
        self.step(stage)
    }
}

#[derive(PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    digest: [u8; 32],
}

struct Source {
    stamp: Stamp,
    bytes: Vec<u8>,
    ext: String,
}

fn source(path: &Path, remaining: u64, work: &Work<'_>) -> Result<Source> {
    let ext = storage::extension(path);
    ensure!(
        photo::supported(&ext)
            || matches!(
                ext.as_str(),
                "pdf" | "txt" | "csv" | "md" | "log" | "docx" | "xlsx" | "pptx" | "zip"
            ),
        "Unsupported type. Use a still photo, PDF, text file, Office document or ZIP."
    );
    let mut file = storage::open(path)?;
    let meta = file.metadata()?;
    let len = meta.len();
    ensure!(
        len <= FILE_LIMIT,
        "File exceeds 128 MiB. Try a smaller file."
    );
    ensure!(
        len <= remaining,
        "Batch exceeds 2 GiB. Run these files in separate batches."
    );
    let modified = meta.modified()?;
    let mut bytes = Vec::with_capacity(len as usize);
    let mut digest = Sha256::new();
    let mut buffer = vec![0; CHUNK];
    loop {
        work.check()?;
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        ensure!(
            (bytes.len() + n) as u64 <= len,
            "The file changed while reading it."
        );
        digest.update(&buffer[..n]);
        bytes.extend_from_slice(&buffer[..n]);
    }
    ensure!(
        bytes.len() as u64 == len,
        "Incomplete input. Retry when the file is available."
    );
    Ok(Source {
        stamp: Stamp {
            modified,
            digest: digest.finalize().into(),
        },
        bytes,
        ext,
    })
}

pub struct Reading {
    pub text: String,
    pub fields: Fields,
}

struct Output {
    data: Vec<u8>,
    extension: String,
    reading: Option<Reading>,
    photos: Option<[Thumbnail; 2]>,
}

fn process(
    recipe: &Recipe,
    ext: String,
    data: Vec<u8>,
    preview: bool,
    work: &Work<'_>,
) -> Result<Output> {
    let transform = recipe.steps.iter().any(Step::image_operation);
    let extract = preview
        && recipe
            .steps
            .iter()
            .any(|s| matches!(s, Step::Extract { .. }));
    let decode = transform || extract && photo::supported(&ext);
    let operations = recipe.steps.iter().filter(|s| s.image_operation()).count();
    // Reading, decoding, operations, encoding, and the final check/publication are phases of one file.
    let count =
        2 + usize::from(decode) + operations + usize::from(extract) + usize::from(transform);
    let mut phase = 1;
    let mut image = if decode {
        work.phase(phase, count);
        phase += 1;
        work.step("Decoding photo")?;
        Some(Photo::read(&data, &ext)?)
    } else {
        None
    };
    let before = image
        .as_ref()
        .filter(|_| transform && preview)
        .map(Photo::thumbnail);
    let mut reading = None;
    for step in &recipe.steps {
        work.check()?;
        if step.image_operation() {
            work.phase(phase, count);
            phase += 1;
            image
                .as_mut()
                .context("Missing photo.")?
                .apply(step, work)?;
        } else if let Step::Extract { dates } = step
            && preview
        {
            work.phase(phase, count);
            phase += 1;
            work.step("Extracting text")?;
            let text = documents::extract(&ext, &data, image.as_ref().map(|p| &p.image), work)?;
            let fields = documents::parse(&text, *dates);
            reading = Some(Reading { text, fields });
        }
    }
    let (extension, data) = if transform {
        work.phase(phase, count);
        drop(data);
        image.context("Missing photo.")?.encode(work)?
    } else {
        (ext, data)
    };
    work.phase(count - 1, count);
    let photos = if let Some(before) = before {
        work.step("Checking encoded photo")?;
        let after = Photo::read(&data, &extension)?.thumbnail();
        Some([before, after])
    } else {
        None
    };
    Ok(Output {
        data,
        extension,
        reading,
        photos,
    })
}

pub struct Ready {
    stamp: Stamp,
    output_digest: [u8; 32],
    modified: String,
    extension: String,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub photos: Option<[Thumbnail; 2]>,
    pub reading: Option<Reading>,
    pub relative: PathBuf,
    pub sidecar: Option<PathBuf>,
    pub collision: bool,
}

impl Ready {
    pub fn valid(&self) -> bool {
        self.reading
            .as_ref()
            .is_none_or(|r| documents::valid_date(&r.fields.date))
    }

    pub fn data(&self, path: &Path, recipe: &Recipe, work: &Work<'_>) -> Result<Vec<u8>> {
        let source = source(path, FILE_LIMIT, work)?;
        ensure!(
            source.stamp == self.stamp,
            "The original changed since preview. Preview this file again."
        );
        // Re-encode one file at a time; never re-run OCR or discard reviewed corrections.
        let output = process(recipe, source.ext, source.bytes, false, work)?;
        ensure!(
            <[u8; 32]>::from(Sha256::digest(&output.data)) == self.output_digest,
            "Output differs from the preview. Refresh the preview."
        );
        Ok(output.data)
    }

    fn propose(&self, recipe: &Recipe, source: &Path, index: usize) -> Result<(PathBuf, String)> {
        let original = source
            .file_stem()
            .and_then(|s| s.to_str())
            .context("Invalid file name.")?;
        let mut stem = original.to_owned();
        let mut directory = PathBuf::new();
        let fields = self.reading.as_ref().map(|r| &r.fields);
        let date = fields
            .map(|f| f.date.as_str())
            .filter(|s| !s.is_empty() && documents::valid_date(s));
        let month = date.and_then(|s| s.get(..7)).unwrap_or("Undated");
        for step in &recipe.steps {
            match step {
                Step::Rename { pattern } => {
                    stem = recipe::expand(pattern, |token| {
                        Ok(match token {
                            "{stem}" => original.into(),
                            "{index}" => format!("{index:03}"),
                            "{modified}" => self.modified.clone(),
                            "{date}" => date.unwrap_or("Undated").into(),
                            "{month}" => month.into(),
                            "{number}" => fields
                                .map(|f| f.number.trim())
                                .filter(|s| !s.is_empty())
                                .unwrap_or(original)
                                .into(),
                            "{vendor}" => fields
                                .map(|f| f.vendor.trim())
                                .filter(|s| !s.is_empty())
                                .unwrap_or("Unknown")
                                .into(),
                            _ => bail!("Unknown rename field."),
                        })
                    })?;
                }
                Step::Organize { by } => {
                    directory = match by {
                        Group::InvoiceMonth => month.into(),
                        Group::ModifiedMonth => self.modified.get(..7).unwrap_or("Undated").into(),
                        Group::FileType => self.extension.to_ascii_uppercase().into(),
                    };
                }
                _ => {}
            }
        }
        Ok((directory, recipe::safe_stem(&stem)))
    }
}

pub struct Entry {
    pub source: PathBuf,
    pub include: bool,
    pub ready: Result<Ready, String>,
}

pub struct Plan {
    pub recipe: Recipe,
    pub items: Vec<Entry>,
}

impl Plan {
    pub fn count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.include && i.ready.is_ok())
            .count()
    }

    pub fn validate(&self) -> Result<()> {
        self.recipe.validate()?;
        ensure!(self.count() > 0, "Include at least one ready file.");
        for item in self.items.iter().filter(|i| i.include) {
            ensure!(
                item.ready.as_ref().is_ok_and(Ready::valid),
                "Check {}. Enter a valid YYYY-MM-DD date, clear it or exclude the file.",
                file_name(&item.source)
            );
        }
        Ok(())
    }

    pub fn assign(&mut self) -> Result<()> {
        let mut taken = HashSet::new();
        if let Some((name, _)) = self.recipe.csv() {
            taken.insert(name.to_lowercase());
        }
        if let Some((name, _)) = self.recipe.zip() {
            taken.insert(name.to_lowercase());
        }
        for (i, item) in self.items.iter_mut().enumerate() {
            let Ok(ready) = &mut item.ready else { continue };
            let (dir, base) = ready.propose(&self.recipe, &item.source, i + 1)?;
            for n in 1..=MAX_FILES * 2 + 3 {
                let stem = if n == 1 {
                    base.clone()
                } else {
                    format!("{base} ({n})")
                };
                let main = dir.join(format!("{stem}.{}", ready.extension));
                let side = ready
                    .reading
                    .as_ref()
                    .map(|_| dir.join(format!("{stem}.text.txt")));
                let keys = std::iter::once(&main)
                    .chain(&side)
                    .map(|p| p.to_string_lossy().to_lowercase())
                    .collect::<Vec<_>>();
                if keys.iter().all(|k| !taken.contains(k)) {
                    ready.relative = main;
                    ready.sidecar = side;
                    ready.collision = n > 1;
                    if item.include {
                        taken.extend(keys);
                    }
                    break;
                }
            }
            ensure!(
                !ready.relative.as_os_str().is_empty(),
                "Could not assign a unique name. Change the rename pattern."
            );
        }
        Ok(())
    }

    pub fn spreadsheet(&self, include: impl Fn(usize) -> bool) -> String {
        let excerpt = self.recipe.csv().is_some_and(|(_, excerpt)| excerpt);
        let mut csv = String::from(
            "\u{feff}Source,Result,Bytes,Invoice date,Vendor,Invoice number,Total,Text file",
        );
        if excerpt {
            csv.push_str(",Text excerpt");
        }
        csv.push_str("\r\n");
        for (i, item) in self.items.iter().enumerate() {
            if !item.include || !include(i) {
                continue;
            }
            let Ok(ready) = &item.ready else { continue };
            let fields = ready.reading.as_ref().map(|r| &r.fields);
            let mut values = vec![
                file_name(&item.source).to_owned(),
                ready.relative.display().to_string(),
                ready.output_bytes.to_string(),
                fields.map(|f| f.date.clone()).unwrap_or_default(),
                fields.map(|f| f.vendor.clone()).unwrap_or_default(),
                fields.map(|f| f.number.clone()).unwrap_or_default(),
                fields.map(|f| f.total.clone()).unwrap_or_default(),
                ready
                    .sidecar
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            ];
            if excerpt {
                values.push(
                    ready
                        .reading
                        .as_ref()
                        .map(|r| r.text.chars().take(240).collect())
                        .unwrap_or_default(),
                );
            }
            for (column, value) in values.iter().enumerate() {
                if column > 0 {
                    csv.push(',');
                }
                csv.push('"');
                // Quoting alone doesn't prevent spreadsheet programs from interpreting formulas.
                if value
                    .trim_start_matches(|c: char| {
                        c.is_whitespace() || c.is_control() || c == '\u{feff}'
                    })
                    .starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
                {
                    csv.push('\'');
                }
                csv.push_str(&value.replace('"', "\"\""));
                csv.push('"');
            }
            csv.push_str("\r\n");
        }
        csv
    }
}

fn inspect(input: Source, recipe: &Recipe, work: &Work<'_>) -> Result<Ready> {
    let seconds = input
        .stamp
        .modified
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_else(|e| -(e.duration().as_secs() as i64));
    let modified = OffsetDateTime::from_unix_timestamp(seconds)
        .map(|d| d.date().to_string())
        .unwrap_or_else(|_| "Undated".into());
    let input_bytes = input.bytes.len() as u64;
    let output = process(recipe, input.ext, input.bytes, true, work)?;
    Ok(Ready {
        stamp: input.stamp,
        output_digest: Sha256::digest(&output.data).into(),
        modified,
        extension: output.extension,
        input_bytes,
        output_bytes: output.data.len() as u64,
        photos: output.photos,
        reading: output.reading,
        relative: PathBuf::new(),
        sidecar: None,
        collision: false,
    })
}

pub fn preview(recipe: Recipe, paths: Vec<PathBuf>, work: &Work<'_>) -> Result<Plan> {
    recipe.validate()?;
    ensure!(
        (1..=MAX_FILES).contains(&paths.len()),
        "Choose 1–{MAX_FILES} files."
    );
    let mut items = Vec::with_capacity(paths.len());
    let mut remaining = BATCH_LIMIT;
    let total = paths.len();
    for (i, path) in paths.into_iter().enumerate() {
        work.at(i, total, "Reading input", file_name(&path))?;
        let ready = source(&path, remaining, work)
            .and_then(|input| {
                remaining -= input.bytes.len() as u64;
                inspect(input, &recipe, work)
            })
            .map_err(|e| format!("{e:#}"));
        work.check()?;
        items.push(Entry {
            source: path,
            include: ready.is_ok(),
            ready,
        });
    }
    let mut plan = Plan { recipe, items };
    plan.assign()?;
    Ok(plan)
}
