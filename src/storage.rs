use crate::{engine::Work, recipe::Recipe};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf, Prefix},
};
use tempfile::NamedTempFile;
use windows_sys::Win32::{Storage::FileSystem::*, System::WindowsProgramming::DRIVE_REMOTE};

pub const MAX_FILES: usize = 256;
const MAX_RECIPES: usize = 128;
const MAX_RECIPE: u64 = 64 * 1024;
const MAX_LIBRARY: u64 = 2 * 1024 * 1024;
const SKIP: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

pub fn file_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("(unnamed)")
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn ordinary(path: &Path) -> Result<Metadata> {
    let mut parts = path.components();
    let drive = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => bail!("Choose a local drive, not a network or device path."),
        },
        _ => bail!("Choose an absolute local path."),
    };
    ensure!(
        path.is_absolute()
            && parts.all(|c| match c {
                Component::Normal(n) => n.to_str().is_some_and(|s| !s.contains(':')),
                Component::RootDir => true,
                _ => false,
            }),
        "Choose an absolute local path without parent traversal or data streams."
    );
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    ensure!(
        unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_REMOTE,
        "Use a local copy rather than a mapped network drive."
    );
    // Inspect parents before children to avoid following junctions or hydrating placeholders.
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = fs::symlink_metadata(part)
            .with_context(|| format!("Can't access {}", part.display()))?;
        ensure!(
            meta.file_attributes() & SKIP == 0,
            "Links and online-only items are not supported. Use a local copy of {}.",
            part.display()
        );
        if part == path {
            return Ok(meta);
        }
    }
    bail!("Choose a local path.")
}

pub fn folder(path: &Path) -> Result<()> {
    ensure!(ordinary(path)?.is_dir(), "Choose an existing folder.");
    Ok(())
}

pub fn open(path: &Path) -> Result<File> {
    ensure!(ordinary(path)?.is_file(), "Choose a regular file.");
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .context("Can't read this file. Close other editors and retry.")?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.file_attributes() & SKIP == 0,
        "Choose a local file, not a link or a cloud placeholder."
    );
    Ok(file)
}

pub struct Selection {
    pub paths: Vec<PathBuf>,
    pub skipped: usize,
}

pub fn collect(mut queued: Vec<PathBuf>, new: Vec<PathBuf>, work: &Work<'_>) -> Result<Selection> {
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let mut seen: HashSet<_> = queued.iter().map(|p| key(p)).collect();
    let mut skipped = 0;
    let mut visited = 0;
    for (i, path) in new.iter().enumerate() {
        work.at(i, new.len(), "Checking selections", file_name(path))?;
        let mut add = Vec::new();
        if ordinary(path).is_ok_and(|m| m.is_dir()) {
            ensure!(
                path.file_name().is_some(),
                "Choose a folder, not a drive root."
            );
            for entry in fs::read_dir(path).context("Can't read this folder. Add files instead.")? {
                work.check()?;
                visited += 1;
                ensure!(
                    visited <= 4096,
                    "Too many folder entries. Select individual files."
                );
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    skipped += 1;
                } else {
                    add.push(entry.path());
                }
            }
            add.sort_by_cached_key(|p| key(p));
        } else {
            // Leave bad individual files in the queue: Review explains each failure.
            add.push(path.clone());
        }
        for item in add {
            if seen.insert(key(&item)) {
                ensure!(
                    queued.len() < MAX_FILES,
                    "Choose up to {MAX_FILES} files. The queue was not changed."
                );
                queued.push(item);
            } else {
                skipped += 1;
            }
        }
    }
    Ok(Selection {
        paths: queued,
        skipped,
    })
}

pub fn new_folder(parent: &Path, name: &str) -> Result<PathBuf> {
    folder(parent)?;
    for i in 1..=9999 {
        let path = parent.join(if i == 1 {
            name.into()
        } else {
            format!("{name} ({i})")
        });
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(e)
                    .context("Can't create the results folder. Choose a writable location.");
            }
        }
    }
    bail!("Too many results folders with this name. Choose another location.")
}

pub fn stage(path: &Path) -> Result<NamedTempFile> {
    ensure!(
        path.file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| !s.contains(':')),
        "Choose a regular output name without data streams."
    );
    let root = path.parent().context("Missing output folder.")?;
    folder(root)?;
    tempfile::Builder::new()
        .prefix(".recipes-")
        .suffix(".part")
        .tempfile_in(root)
        .context("Can't stage a file. Check folder permissions and free space.")
}

pub fn publish(file: NamedTempFile, path: &Path) -> Result<File> {
    file.as_file().sync_all()?;
    folder(path.parent().context("Missing output folder.")?)?;
    file.persist_noclobber(path)
        .map_err(|e| e.error)
        .with_context(|| {
            format!(
                "Couldn't create {}. Existing files are never replaced.",
                path.display()
            )
        })
}

fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = open(path)?;
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= max,
        "File exceeds the {} KiB limit.",
        max / 1024
    );
    Ok(bytes)
}

pub fn import(path: &Path) -> Result<Recipe> {
    let bytes = read_bounded(path, MAX_RECIPE)?;
    let recipe: Recipe =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .context("Not a valid Recipes JSON file")?;
    recipe.validate()?;
    Ok(recipe)
}

pub fn export(recipe: &Recipe, path: &Path) -> Result<()> {
    recipe.validate()?;
    ensure!(
        extension(path) == "json",
        "Save the recipe as a .json file."
    );
    let mut file = stage(path)?;
    serde_json::to_writer_pretty(&mut file, recipe)?;
    publish(file, path)?;
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    recipes: Vec<Recipe>,
}

pub struct Library {
    path: PathBuf,
    original: Option<Vec<u8>>,
    pub recipes: Vec<Recipe>,
}

impl Library {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("library.json");
        let (original, recipes) = if path.try_exists()? {
            let bytes = read_bounded(&path, MAX_LIBRARY)?;
            let book: Book = serde_json::from_slice(&bytes).context("Invalid library JSON")?;
            ensure!(
                book.recipes.len() <= MAX_RECIPES,
                "The library has too many recipes."
            );
            let mut names = HashSet::new();
            for recipe in &book.recipes {
                recipe.validate()?;
                ensure!(
                    names.insert(recipe.name.to_lowercase()),
                    "Duplicate names in the library."
                );
            }
            (Some(bytes), book.recipes)
        } else {
            (None, Vec::new())
        };
        Ok(Self {
            path,
            original,
            recipes,
        })
    }

    pub fn save(&mut self, recipe: &Recipe, update: Option<&str>) -> Result<()> {
        recipe.validate()?;
        let mut recipes = self.recipes.clone();
        if let Some(old) = update {
            let i = recipes
                .iter()
                .position(|r| r.name == old)
                .context("That recipe is no longer in the library. Save a copy.")?;
            recipes.remove(i);
        }
        ensure!(
            recipes.len() < MAX_RECIPES,
            "Library full. Export a recipe and remove it first."
        );
        ensure!(
            !recipes
                .iter()
                .any(|r| r.name.to_lowercase() == recipe.name.to_lowercase()),
            "A saved recipe already has this name. Change the name to save a copy."
        );
        recipes.insert(0, recipe.clone());
        self.commit(recipes)
    }

    pub fn remove(&mut self, name: &str) -> Result<()> {
        let mut recipes = self.recipes.clone();
        let i = recipes
            .iter()
            .position(|r| r.name == name)
            .context("This recipe is not in the library.")?;
        recipes.remove(i);
        self.commit(recipes)
    }

    fn commit(&mut self, recipes: Vec<Recipe>) -> Result<()> {
        let book = Book { recipes };
        let bytes = serde_json::to_vec_pretty(&book)?;
        ensure!(
            bytes.len() as u64 <= MAX_LIBRARY,
            "Library full. Export some recipes first."
        );
        let mut file = stage(&self.path)?;
        file.write_all(&bytes)?;
        if let Some(expected) = &self.original {
            ensure!(
                &read_bounded(&self.path, MAX_LIBRARY)? == expected,
                "The library changed outside Recipes. Reload it before saving."
            );
            file.as_file().sync_all()?;
            file.persist(&self.path).map_err(|e| e.error)?;
        } else {
            publish(file, &self.path)?;
        }
        self.recipes = book.recipes;
        self.original = Some(bytes);
        Ok(())
    }
}
