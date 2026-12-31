use anyhow::{Result, ensure};
use image::ImageFormat;
use rusty_recipes_engine::{
    engine::Work,
    photo,
    storage::{self, Selection},
};
use std::{
    io::Read,
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::{
    Storage::FileSystem::GetDriveTypeW,
    System::WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
};

pub fn local(path: &Path) -> Result<()> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        anyhow::bail!("Choose a full local drive path.");
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        anyhow::bail!("Network and device paths are not supported.");
    };
    ensure!(
        path.is_absolute()
            && path
                .to_str()
                .is_some_and(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
            && path.components().skip(2).all(|part| match part {
                Component::Normal(n) => n
                    .to_str()
                    .is_some_and(|s| !s.contains(':') && !s.ends_with(['.', ' '])),
                _ => false,
            }),
        "Use an absolute local path of up to 4,096 bytes without traversal or data streams."
    );
    let drive = [letter.into(), b':'.into(), b'\\'.into(), 0];
    // SAFETY: drive is a null-terminated UTF-16 volume root.
    ensure!(
        matches!(
            unsafe { GetDriveTypeW(drive.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK | DRIVE_CDROM
        ),
        "Choose an available local drive."
    );
    Ok(())
}

pub fn directory(path: &Path) -> Result<()> {
    local(path)?;
    storage::folder(path)
}

pub fn file(path: &Path) -> Result<u64> {
    local(path)?;
    let ext = storage::extension(path);
    ensure!(
        photo::supported(&ext)
            || matches!(
                ext.as_str(),
                "pdf" | "txt" | "csv" | "md" | "log" | "docx" | "xlsx" | "pptx" | "zip"
            ),
        "Use a still photo, PDF, plain text, Office document or ZIP. Import recipe JSON separately."
    );
    let file = storage::open(path)?;
    let len = file.metadata()?.len();
    ensure!(len <= 128 << 20, "File exceeds 128 MiB.");
    let mut header = Vec::new();
    file.take(1024).read_to_end(&mut header)?;
    let matches = match ext.as_str() {
        "pdf" => header.windows(5).any(|bytes| bytes == b"%PDF-"),
        "zip" | "docx" | "xlsx" | "pptx" => {
            header.starts_with(b"PK\x03\x04") || header.starts_with(b"PK\x05\x06")
        }
        "jpg" | "jpeg" | "jfif" => image::guess_format(&header).ok() == Some(ImageFormat::Jpeg),
        "png" => image::guess_format(&header).ok() == Some(ImageFormat::Png),
        "webp" => image::guess_format(&header).ok() == Some(ImageFormat::WebP),
        "bmp" => image::guess_format(&header).ok() == Some(ImageFormat::Bmp),
        _ => {
            !header.contains(&0)
                || header.starts_with(&[0xff, 0xfe])
                || header.starts_with(&[0xfe, 0xff])
        }
    };
    ensure!(matches, "Contents do not match the .{ext} file type.");
    Ok(len)
}

pub fn collect(queued: Vec<PathBuf>, paths: Vec<PathBuf>, work: &Work<'_>) -> Result<Selection> {
    ensure!(
        (1..=storage::MAX_FILES).contains(&paths.len()) && queued.len() <= storage::MAX_FILES,
        "Select up to 256 files or folders."
    );
    for path in paths.iter().chain(&queued) {
        local(path)?;
    }
    let selection = storage::collect(queued, paths, work)?;
    let mut total = 0;
    let mut failures = Vec::new();
    for (index, path) in selection.paths.iter().enumerate() {
        work.at(
            index,
            selection.paths.len(),
            "Checking input type and size",
            storage::file_name(path),
        )?;
        match file(path) {
            Ok(len) => total += len,
            Err(error) => failures.push(format!("{}: {error:#}", path.display())),
        }
        ensure!(
            total <= 2 << 30,
            "Queue unchanged. The selection exceeds 2 GiB."
        );
    }
    if !failures.is_empty() {
        let count = failures.len();
        failures.truncate(4);
        if count > failures.len() {
            failures.push(format!("… and {} more.", count - failures.len()));
        }
        anyhow::bail!(
            "Queue unchanged. Check these inputs:\n{}",
            failures.join("\n")
        );
    }
    Ok(selection)
}
