#[path = "inputs.rs"]
mod inputs;
#[path = "report.rs"]
mod report;
#[path = "review.rs"]
mod review;

use anyhow::{Context, Result, bail, ensure};
use rusty_recipes_engine::{
    engine::{self, Plan, Progress, Work},
    handoff::Request,
    recipe::{MAX_STEPS, Recipe, Step, TOKENS, Tool, safe_stem},
    run::Report,
    storage::{self, Library, Selection},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Command {
    Startup,
    Draft {
        recipe: Recipe,
        add: Option<usize>,
    },
    Library {
        reload: bool,
    },
    LibraryFolder,
    Save {
        recipe: Recipe,
        previous: Option<Recipe>,
    },
    Remove {
        recipe: Recipe,
    },
    Import {
        path: PathBuf,
    },
    Export {
        recipe: Recipe,
        parent: PathBuf,
        name: String,
    },
    Destination {
        parent: PathBuf,
    },
    InputFile {
        path: PathBuf,
    },
    Collect {
        queued: Vec<PathBuf>,
        paths: Vec<PathBuf>,
    },
    Preview {
        recipe: Recipe,
        paths: Vec<PathBuf>,
    },
    Inspect {
        revision: u64,
        index: usize,
    },
    Include {
        revision: u64,
        index: Option<usize>,
        include: bool,
    },
    Correct {
        revision: u64,
        index: usize,
        fields: review::Correction,
    },
    Spreadsheet {
        revision: u64,
    },
    Prepare {
        revision: u64,
        recipe: Recipe,
        paths: Vec<PathBuf>,
        parent: PathBuf,
    },
    Run {
        token: u64,
    },
    Copies {
        report: u64,
    },
    Folder {
        report: u64,
    },
    Output {
        report: u64,
        index: usize,
    },
    OutcomeFile {
        report: u64,
        item: usize,
        file: usize,
    },
    Handoff {
        report: u64,
        tool: Tool,
        scope: report::Scope,
        indices: Vec<usize>,
    },
    Launch {
        token: u64,
    },
    Cancel,
    Status,
}

enum Pending {
    Create { parent: PathBuf, target: PathBuf },
    Queue(Request),
}

enum Outcome {
    Files(Selection),
    Review(Plan),
    Completed(Box<Report>),
    Opened(Tool),
}

struct Job {
    cancelled: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    worker: JoinHandle<Result<Outcome>>,
}

impl Job {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Engine {
    library: Option<Library>,
    plan: Option<Arc<Plan>>,
    revision: u64,
    token: u64,
    pending: Option<Pending>,
    reports: VecDeque<(u64, Report)>,
    last_report: u64,
    job: Option<Job>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
            let _ = job.worker.join();
        }
    }
}

fn draft(mut recipe: Recipe, add: Option<usize>) -> Result<Value> {
    let mut selected = None;
    if let Some(index) = add {
        ensure!(
            recipe.steps.len() < MAX_STEPS,
            "Use up to {MAX_STEPS} steps."
        );
        let step = Step::choices()
            .into_iter()
            .nth(index)
            .context("Choose a step.")?;
        ensure!(recipe.accepts(&step), "Use {} only once.", step.label());
        selected = Some(recipe.add(step));
    }
    let problem = recipe.validate().err().map(|e| format!("{e:#}"));
    let descriptions: Vec<_> = recipe
        .steps
        .iter()
        .map(|step| json!({"label":step.label(),"detail":step.detail()}))
        .collect();
    let available =
        Step::choices().map(|step| recipe.steps.len() < MAX_STEPS && recipe.accepts(&step));
    Ok(
        json!({"recipe":recipe,"descriptions":descriptions,"problem":problem,"selected":selected,"available":available}),
    )
}

fn next_folder(parent: &Path, name: &str) -> Result<PathBuf> {
    inputs::directory(parent)?;
    for index in 1..=9999 {
        let path = parent.join(if index == 1 {
            name.to_owned()
        } else {
            format!("{name} ({index})")
        });
        match std::fs::symlink_metadata(&path) {
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(path),
            Err(error) => return Err(error.into()),
        }
    }
    bail!("Choose another destination. All available folder names are taken.")
}

impl Engine {
    fn library(&mut self, reload: bool) -> Result<&mut Library> {
        if self.library.is_none() || reload {
            self.library = Some(Library::load(&crate::data_dir()?)?);
        }
        self.library.as_mut().context("Reload the library.")
    }

    fn plan(&self, revision: u64) -> Result<&Plan> {
        ensure!(
            self.revision == revision,
            "The preview changed. Review the current names first."
        );
        self.plan.as_deref().context("Preview your inputs first.")
    }

    fn edit(
        &mut self,
        revision: u64,
        update: impl FnOnce(&mut Plan) -> Result<()>,
    ) -> Result<Value> {
        self.plan(revision)?;
        let plan = self
            .plan
            .as_mut()
            .and_then(Arc::get_mut)
            .context("Wait for the current run.")?;
        update(plan)?;
        plan.assign()?;
        self.pending = None;
        self.revision += 1;
        Ok(review::summary(plan, self.revision))
    }

    fn report(&self, id: u64) -> Result<&Report> {
        self.reports
            .iter()
            .find(|(n, _)| *n == id)
            .map(|(_, report)| report)
            .context("That report is no longer in this session.")
    }

    fn prepare(&mut self, intent: Pending, mut detail: Value) -> Value {
        self.token += 1;
        self.pending = Some(intent);
        detail["token"] = json!(self.token);
        detail
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        let cmd = serde_json::from_value(request.clone())?;
        match cmd {
            Command::Status => return self.status(),
            Command::Cancel => {
                if let Some(job) = &self.job {
                    job.cancel();
                } else {
                    self.pending = None;
                }
                return Ok(json!(true));
            }
            _ => ensure!(
                self.job.is_none(),
                "Finish or cancel the current task first."
            ),
        }
        match cmd {
            Command::Startup => Ok(json!({
                "templates":[Recipe::photos(),Recipe::invoices(),Recipe::archive()],
                "blank":Recipe::empty(),
                "choices":Step::choices().map(|step| step.label()),
                "tokens":TOKENS,
                "tools":Tool::ALL.map(|tool| json!({"id":tool,"name":tool.name()}))
            })),
            Command::Draft { recipe, add } => draft(recipe, add),
            Command::Library { reload } => Ok(json!(self.library(reload)?.recipes)),
            Command::LibraryFolder => {
                let path = crate::data_dir()?;
                inputs::directory(&path)?;
                Ok(json!(path))
            }
            Command::Save { recipe, previous } => {
                let book = self.library(false)?;
                if let Some(original) = &previous {
                    ensure!(
                        book.recipes.contains(original),
                        "The saved recipe changed. Reopen it or save a copy."
                    );
                }
                book.save(&recipe, previous.as_ref().map(|item| item.name.as_str()))?;
                Ok(json!(book.recipes))
            }
            Command::Remove { recipe } => {
                let book = self.library(false)?;
                ensure!(
                    book.recipes.contains(&recipe),
                    "The library changed. Reload it before removing a recipe."
                );
                book.remove(&recipe.name)?;
                Ok(json!(book.recipes))
            }
            Command::Import { path } => {
                inputs::local(&path)?;
                ensure!(
                    storage::extension(&path) == "json",
                    "Choose one recipe JSON file."
                );
                Ok(json!(storage::import(&path)?))
            }
            Command::Export {
                recipe,
                parent,
                name,
            } => {
                recipe.validate()?;
                inputs::directory(&parent)?;
                ensure!(
                    name.chars().count() <= 80 && safe_stem(&name) == name,
                    "Use a valid Windows file name of up to 80 characters, without a folder or extension."
                );
                let path = parent.join(format!("{name}.json"));
                storage::export(&recipe, &path)?;
                Ok(json!(path))
            }
            Command::Destination { parent } => {
                inputs::directory(&parent)?;
                Ok(json!(parent))
            }
            Command::InputFile { path } => {
                inputs::file(&path)?;
                Ok(json!(path))
            }
            Command::Collect { queued, paths } => {
                self.start(move |work| inputs::collect(queued, paths, work).map(Outcome::Files))
            }
            Command::Preview { recipe, paths } => {
                recipe.validate()?;
                self.start(move |work| engine::preview(recipe, paths, work).map(Outcome::Review))
            }
            Command::Inspect { revision, index } => review::inspect(self.plan(revision)?, index),
            Command::Include {
                revision,
                index,
                include,
            } => self.edit(revision, |plan| {
                if let Some(i) = index {
                    let item = plan.items.get_mut(i).context("Choose an input.")?;
                    ensure!(item.ready.is_ok(), "That file cannot be processed.");
                    item.include = include;
                } else {
                    for item in &mut plan.items {
                        item.include = include && item.ready.is_ok();
                    }
                }
                Ok(())
            }),
            Command::Correct {
                revision,
                index,
                fields,
            } => self.edit(revision, |plan| fields.apply(plan, index)),
            Command::Spreadsheet { revision } => {
                let plan = self.plan(revision)?;
                ensure!(
                    plan.recipe.csv().is_some(),
                    "Add an Export spreadsheet step first."
                );
                Ok(json!(plan.spreadsheet(|_| true)))
            }
            Command::Prepare {
                revision,
                recipe,
                paths,
                parent,
            } => {
                self.pending = None;
                let plan = self.plan(revision)?;
                ensure!(
                    recipe == plan.recipe && plan.items.iter().map(|item| &item.source).eq(&paths),
                    "The recipe or file order changed. Preview again."
                );
                plan.validate()?;
                let target = next_folder(&parent, &plan.recipe.folder())?;
                let detail = review::destinations(plan, &target);
                Ok(self.prepare(Pending::Create { parent, target }, detail))
            }
            Command::Run { token } => {
                ensure!(self.token == token, "Review the destination again.");
                let Some(Pending::Create { parent, target }) = self.pending.take() else {
                    bail!("Review the destination first.")
                };
                let plan = self.plan.clone().context("Preview your inputs first.")?;
                self.start(move |work| {
                    ensure!(next_folder(&parent, &plan.recipe.folder())? == target,
                        "The destination changed. Review the new folder name before creating copies.");
                    Ok(Outcome::Completed(Box::new(storage::execute_reviewed(
                        &plan, &parent, target, work,
                    )?)))
                })
            }
            Command::Copies { report } => {
                let copies = self
                    .report(report)?
                    .copies()
                    .map(|file| {
                        file.open()?;
                        Ok(file.path.clone())
                    })
                    .collect::<Result<Vec<_>>>()?;
                ensure!(!copies.is_empty(), "There are no saved copies in that run.");
                self.start(move |work| inputs::collect(vec![], copies, work).map(Outcome::Files))
            }
            Command::Folder { report } => {
                let root = &self.report(report)?.root;
                inputs::directory(root)?;
                Ok(json!(root))
            }
            Command::Output { report, index } => {
                let output = report::artifact(self.report(report)?, index)?;
                output.open()?;
                Ok(json!(output.path))
            }
            Command::OutcomeFile { report, item, file } => {
                let output = self
                    .report(report)?
                    .items
                    .get(item)
                    .and_then(|outcome| outcome.files.get(file))
                    .context("Choose a completed file from this input.")?;
                output.open()?;
                Ok(json!(output.path))
            }
            Command::Handoff {
                report,
                tool,
                scope,
                indices,
            } => {
                self.pending = None;
                let request = report::handoff(self.report(report)?, tool, scope, indices)?;
                let detail = json!({"app":tool.name(),"executable":request.executable,
                    "files":request.files.iter().map(|file| &file.path).collect::<Vec<_>>()});
                Ok(self.prepare(Pending::Queue(request), detail))
            }
            Command::Launch { token } => {
                ensure!(self.token == token, "Review the handoff again.");
                let Some(Pending::Queue(request)) = self.pending.take() else {
                    bail!("Review the executable and files first.")
                };
                self.start(move |work| {
                    let tool = request.tool;
                    request.launch(work)?;
                    Ok(Outcome::Opened(tool))
                })
            }
            Command::Cancel | Command::Status => unreachable!(),
        }
    }

    fn start(
        &mut self,
        run: impl FnOnce(&Work<'_>) -> Result<Outcome> + Send + 'static,
    ) -> Result<Value> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress::default()));
        let signal = cancelled.clone();
        let updates = progress.clone();
        let worker = thread::Builder::new().spawn(move || {
            run(&Work::new(&signal, &|p| {
                if let Ok(mut current) = updates.lock() {
                    *current = p;
                }
            }))
        })?;
        self.job = Some(Job {
            cancelled,
            progress,
            worker,
        });
        Ok(json!(true))
    }

    fn status(&mut self) -> Result<Value> {
        let job = self.job.as_ref().context("No active task.")?;
        if job.worker.is_finished() {
            return self.finish();
        }
        let p = job
            .progress
            .lock()
            .map_err(|_| anyhow::anyhow!("Progress unavailable."))?;
        Ok(
            json!({"running":true,"done":p.done,"total":p.total,"partial":p.partial,
            "stage":p.stage,"subject":p.subject}),
        )
    }

    fn finish(&mut self) -> Result<Value> {
        let job = self.job.take().context("No active task.")?;
        let output = job.worker.join().map_err(|_| {
            anyhow::anyhow!("Processing stopped. Check the destination before retrying.")
        })??;
        Ok(match output {
            Outcome::Completed(report) => {
                self.last_report += 1;
                let data = report::summary(&report, self.last_report);
                self.reports.push_front((self.last_report, *report));
                self.reports.truncate(10);
                data
            }
            Outcome::Opened(tool) => json!({"running":false,"app":tool.name()}),
            _ if job.cancelled.load(Ordering::Relaxed) => bail!("Cancelled. No new results."),
            Outcome::Files(selection) => {
                json!({"running":false,"paths":selection.paths,"skipped":selection.skipped})
            }
            Outcome::Review(plan) => {
                self.pending = None;
                self.revision += 1;
                let data = review::summary(&plan, self.revision);
                self.plan = Some(Arc::new(plan));
                data
            }
        })
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
