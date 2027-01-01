use crate::{engine::Work, photo, recipe::Tool, run::Artifact, storage};
use anyhow::{Context, Result, ensure};
use std::{
    env,
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};

impl Tool {
    fn app(self) -> &'static str {
        match self {
            Self::Relay => "Relay",
            Self::ImageConverter => "ImageConverter",
            Self::FileCompressor => "FileCompressor",
        }
    }

    fn resolve(self) -> Result<PathBuf> {
        let app = self.app();
        let exe = format!("{app}.exe");
        let mut candidates = Vec::new();
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            candidates.push(local.join("Rusty Apps").join(app).join(&exe));
            candidates.push(
                local
                    .join(r"Rusty\Hub.WinUI\Rusty\apps")
                    .join(app)
                    .join(&exe),
            );
            candidates.push(local.join(r"Rusty\apps").join(app).join(&exe));
        }
        let current = env::current_exe()?;
        let here = current.parent().context("Can't locate Recipes.")?;
        candidates.push(here.join(&exe));
        if storage::file_name(here).eq_ignore_ascii_case("Recipes")
            && let Some(parent) = here.parent()
        {
            candidates.push(parent.join(app).join(&exe));
        }
        candidates.into_iter().find(|path| storage::open(path).is_ok()).with_context(||
            format!("{} not found. Install it or put a trusted {exe} beside Recipes.exe, then try again. You can also drag files from the results folder.", self.name()))
    }

    fn arguments<'a>(
        self,
        paths: impl ExactSizeIterator<Item = &'a Path>,
    ) -> Result<Vec<&'a OsStr>> {
        ensure!(paths.len() > 0, "Select a saved result first.");
        let mut args = Vec::with_capacity(paths.len() + 1);
        if matches!(self, Self::ImageConverter | Self::FileCompressor) {
            ensure!(
                paths.len() <= 64,
                "{} accepts up to 64 files per handoff. Choose fewer results.",
                self.name()
            );
            args.push(OsStr::new("--handoff"));
        }
        for path in paths {
            if self == Self::ImageConverter {
                ensure!(
                    photo::supported(&storage::extension(path)),
                    "Choose only image copies for Rusty Image Converter."
                );
            }
            args.push(path.as_os_str());
        }
        let units: usize = args.iter().map(|arg| arg.encode_wide().count() + 3).sum();
        ensure!(
            units <= 30_000,
            "Too many paths for Windows. Choose a ZIP or fewer results."
        );
        Ok(args)
    }
}

pub struct Request {
    pub tool: Tool,
    pub files: Vec<Artifact>,
    pub executable: PathBuf,
}

impl Request {
    pub fn prepare(tool: Tool, files: Vec<Artifact>) -> Result<Self> {
        tool.arguments(files.iter().map(|file| file.path.as_path()))?;
        let executable = tool.resolve()?;
        Ok(Self {
            tool,
            files,
            executable,
        })
    }

    pub fn launch(self, work: &Work<'_>) -> Result<()> {
        let _program = storage::open(&self.executable)?;
        for (i, file) in self.files.iter().enumerate() {
            work.at(
                i,
                self.files.len(),
                "Checking result",
                storage::file_name(&file.path),
            )?;
            file.open()?;
        }
        work.check()?;
        Command::new(&self.executable)
            .current_dir(
                self.executable
                    .parent()
                    .context("Missing tool directory.")?,
            )
            .args(
                self.tool
                    .arguments(self.files.iter().map(|file| file.path.as_path()))?,
            )
            .spawn()
            .with_context(|| {
                format!(
                    "Can't open {}. Close any running copy and retry.",
                    self.tool.name()
                )
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_handoffs_use_the_receiving_apps_protocol_and_limit() -> Result<()> {
        let image = Path::new(r"C:\Results\Day & Night.PNG");
        let zip = Path::new(r"C:\Results\set.zip");
        for tool in [Tool::ImageConverter, Tool::FileCompressor] {
            assert_eq!(
                tool.arguments([image].into_iter())?,
                [OsStr::new("--handoff"), image.as_os_str()]
            );
            assert!(tool.arguments([image; 64].into_iter()).is_ok());
            assert!(tool.arguments([image; 65].into_iter()).is_err());
        }
        assert!(
            Tool::ImageConverter
                .arguments([image, zip].into_iter())
                .is_err()
        );
        assert_eq!(Tool::Relay.arguments([zip].into_iter())?, [zip.as_os_str()]);
        assert_eq!(Tool::Relay.arguments([image; 65].into_iter())?.len(), 65);
        Ok(())
    }
}
