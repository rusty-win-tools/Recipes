#[path = r"..\..\..\src\lib.rs"]
mod classic;

pub use classic::{documents, engine, handoff, photo, recipe, run};

pub mod storage {
    pub use super::classic::storage::*;
    use super::{classic, engine, run};
    use anyhow::{Context, Result, ensure};
    use std::{
        cell::Cell,
        fs,
        path::{Path, PathBuf},
    };

    // The classic writer calls crate::storage::new_folder on its calling thread.
    // A WinUI run must reserve exactly the reviewed name, never the next free one.
    thread_local! {
        static REVIEWED: Cell<Option<PathBuf>> = const { Cell::new(None) };
    }

    pub fn execute_reviewed(
        plan: &engine::Plan,
        parent: &Path,
        target: PathBuf,
        work: &engine::Work<'_>,
    ) -> Result<run::Report> {
        let previous = REVIEWED.replace(Some(target));
        let result = run::execute(plan, parent, work);
        REVIEWED.set(previous);
        result
    }

    pub fn new_folder(parent: &Path, name: &str) -> Result<PathBuf> {
        let Some(target) = REVIEWED.take() else {
            return classic::storage::new_folder(parent, name);
        };
        ensure!(
            target.parent() == Some(parent),
            "Review the destination again."
        );
        folder(parent)?;
        fs::create_dir(&target).with_context(|| {
            format!(
                "Cannot create {}. Review the destination again.",
                target.display()
            )
        })?;
        Ok(target)
    }
}
