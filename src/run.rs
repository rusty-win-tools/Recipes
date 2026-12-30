use crate::{
    engine::{CHUNK, Entry, Plan, Work},
    recipe::Recipe,
    storage::{self, file_name},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

#[derive(Clone)]
pub struct Artifact {
    pub path: PathBuf,
    pub bytes: u64,
    modified: SystemTime,
}

impl Artifact {
    pub fn open(&self) -> Result<File> {
        let file = storage::open(&self.path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.len() == self.bytes && meta.modified()? == self.modified,
            "{} changed since this run. Review it in Explorer first.",
            file_name(&self.path)
        );
        Ok(file)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum State {
    Written,
    Failed(String),
    Excluded,
    Cancelled,
}

impl State {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Written => "Saved",
            Self::Failed(_) => "Failed",
            Self::Excluded => "Excluded",
            Self::Cancelled => "Cancelled",
        }
    }

    pub fn retry(&self) -> bool {
        matches!(self, Self::Failed(_) | Self::Cancelled)
    }
}

pub struct ResultItem {
    pub source: PathBuf,
    pub state: State,
    pub files: Vec<Artifact>,
}

pub struct Report {
    pub recipe: Recipe,
    pub root: PathBuf,
    pub items: Vec<ResultItem>,
    pub spreadsheet: Option<Artifact>,
    pub archive: Option<Artifact>,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

impl Report {
    pub fn saved(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.state == State::Written)
            .count()
    }

    pub fn copies(&self) -> impl Iterator<Item = &Artifact> {
        self.items
            .iter()
            .filter(|i| i.state == State::Written)
            .filter_map(|i| i.files.first())
    }

    pub fn retry(&self) -> Vec<PathBuf> {
        self.items
            .iter()
            .filter(|i| i.state.retry())
            .map(|i| i.source.clone())
            .collect()
    }

    pub fn collected(&self) -> impl Iterator<Item = &Artifact> {
        self.items
            .iter()
            .filter(|i| i.state == State::Written)
            .flat_map(|i| &i.files)
            .chain(self.spreadsheet.iter())
    }
}

fn finish(file: NamedTempFile, path: PathBuf) -> Result<Artifact> {
    drop(storage::publish(file, &path)?);
    let meta = fs::metadata(&path)?;
    Ok(Artifact {
        path,
        bytes: meta.len(),
        modified: meta.modified()?,
    })
}

fn stage_bytes(path: &Path, bytes: &[u8], work: &Work<'_>) -> Result<NamedTempFile> {
    let mut file = storage::stage(path)?;
    for chunk in bytes.chunks(CHUNK) {
        work.check()?;
        file.write_all(chunk)
            .context("Couldn't write a complete file. Check free space.")?;
    }
    Ok(file)
}

fn write_item(
    item: &Entry,
    recipe: &Recipe,
    root: &Path,
    dirs: &mut HashSet<PathBuf>,
    files: &mut Vec<Artifact>,
    work: &Work<'_>,
) -> Result<()> {
    let ready = item.ready.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
    let data = ready.data(&item.source, recipe, work)?;
    work.step("Saving new copy")?;
    for path in std::iter::once(&ready.relative).chain(&ready.sidecar) {
        ensure!(
            path.components().all(|c| matches!(c, Component::Normal(_))),
            "Invalid output path. Change the rename pattern."
        );
    }
    let path = root.join(&ready.relative);
    let dir = path.parent().context("Missing result folder.")?;
    if dir != root && !dirs.contains(dir) {
        storage::folder(root)?;
        fs::create_dir(dir).with_context(|| format!("Can't create folder {}", dir.display()))?;
        dirs.insert(dir.into());
    }
    let copy = stage_bytes(&path, &data, work)?;
    let text = if let (Some(reading), Some(relative)) = (&ready.reading, &ready.sidecar) {
        let side = root.join(relative);
        Some((stage_bytes(&side, reading.text.as_bytes(), work)?, side))
    } else {
        None
    };
    // Stage both before publishing either. A publish failure still reports every completed file.
    work.check()?;
    files.push(finish(copy, path)?);
    if let Some((file, path)) = text {
        files.push(finish(file, path)?);
    }
    Ok(())
}

fn bundle(report: &Report, path: PathBuf, level: u8, work: &Work<'_>) -> Result<Artifact> {
    let mut stage = storage::stage(&path)?;
    let mut writer = ZipWriter::new(BufWriter::with_capacity(CHUNK, stage.as_file_mut()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(level.into()));
    let mut buffer = vec![0; CHUNK];
    let count = report.collected().count();
    for (i, artifact) in report.collected().enumerate() {
        work.part(
            i,
            count,
            &format!(
                "Packing {} of {count} · {}",
                i + 1,
                file_name(&artifact.path)
            ),
        )?;
        let relative = artifact.path.strip_prefix(&report.root)?;
        let name = relative
            .to_str()
            .context("Invalid ZIP entry name.")?
            .replace('\\', "/");
        writer.start_file(name, options)?;
        let mut file = artifact.open()?;
        let mut written = 0;
        loop {
            work.check()?;
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buffer[..n])?;
            written += n as u64;
        }
        ensure!(
            written == artifact.bytes,
            "A result changed while packing. Retry the batch."
        );
    }
    writer.finish()?.flush()?;
    work.check()?;
    finish(stage, path)
}

pub fn execute(plan: &Plan, parent: &Path, work: &Work<'_>) -> Result<Report> {
    plan.validate()?;
    work.check()?;
    let root = storage::new_folder(parent, &plan.recipe.folder())?;
    let mut report = Report {
        recipe: plan.recipe.clone(),
        root,
        items: Vec::with_capacity(plan.items.len()),
        spreadsheet: None,
        archive: None,
        errors: Vec::new(),
        cancelled: false,
    };
    let csv = plan.recipe.csv();
    let zip = plan.recipe.zip();
    let total = plan.items.len() + usize::from(csv.is_some()) + usize::from(zip.is_some());
    let mut dirs = HashSet::new();
    // Once the fresh folder exists, return a report even if a later item or aggregate fails.
    for (i, item) in plan.items.iter().enumerate() {
        let mut files = Vec::new();
        let state = if let Err(error) = &item.ready {
            State::Failed(error.clone())
        } else if !item.include {
            State::Excluded
        } else if work.cancelled() {
            State::Cancelled
        } else {
            let result = work
                .at(i, total, "Checking original", file_name(&item.source))
                .and_then(|_| {
                    write_item(
                        item,
                        &plan.recipe,
                        &report.root,
                        &mut dirs,
                        &mut files,
                        work,
                    )
                });
            match result {
                Ok(()) => State::Written,
                Err(_) if work.cancelled() => State::Cancelled,
                Err(e) => State::Failed(format!("{e:#}")),
            }
        };
        report.items.push(ResultItem {
            source: item.source.clone(),
            state,
            files,
        });
    }
    if report.saved() > 0
        && !work.cancelled()
        && let Some((name, _)) = csv
    {
        let result = work
            .at(plan.items.len(), total, "Writing spreadsheet", &name)
            .and_then(|_| {
                let csv = plan.spreadsheet(|i| report.items[i].state == State::Written);
                let path = report.root.join(&name);
                let file = stage_bytes(&path, csv.as_bytes(), work)?;
                work.check()?;
                finish(file, path)
            });
        match result {
            Ok(artifact) => report.spreadsheet = Some(artifact),
            Err(e) if !work.cancelled() => report.errors.push(format!("CSV not saved: {e:#}")),
            Err(_) => {}
        }
    }
    if report.saved() > 0
        && !work.cancelled()
        && let Some((name, level)) = zip
    {
        let result = work
            .at(total - 1, total, "Creating ZIP", &name)
            .and_then(|_| bundle(&report, report.root.join(&name), level, work));
        match result {
            Ok(artifact) => report.archive = Some(artifact),
            Err(e) if !work.cancelled() => report.errors.push(format!("ZIP not saved: {e:#}")),
            Err(_) => {}
        }
    }
    report.cancelled = work.cancelled();
    Ok(report)
}
