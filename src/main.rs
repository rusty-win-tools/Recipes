#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod builder;
mod dialogs;
mod results;
mod review;

use anyhow::Result;
use pulse_ui::{self as p, Latest, Shell, eframe, egui::*};
use recipes::{
    engine::{self, Plan, Progress, Work},
    handoff::Request,
    recipe::{Recipe, Tool},
    run::{self, Report},
    storage::{self, Library, Selection},
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const PAGES: [(&str, &str); 5] = [
    ("\u{e943}", "Builder"),
    ("\u{e8b7}", "Files"),
    ("\u{e890}", "Review"),
    ("\u{e73e}", "Results"),
    ("\u{e8f1}", "Library"),
];

fn file_count(count: usize) -> String {
    match count {
        1 => "1 file".into(),
        _ => format!("{count} files"),
    }
}

enum Change {
    Open(Recipe, Option<String>),
    Preview,
    Retry(Recipe, Vec<PathBuf>),
    Close,
}

enum Prompt {
    Error(String),
    Discard(Change),
    Delete(String),
    SaveAs(String),
    Create,
    Queue(Vec<PathBuf>),
    Spreadsheet(String),
    Handoff(Request),
}

enum Outcome {
    Files(Selection),
    Review(Arc<Plan>),
    Done(Box<Report>),
    Opened(Tool),
}

struct Job {
    title: &'static str,
    stop: Arc<AtomicBool>,
    updates: Arc<Latest<Progress>>,
    progress: Progress,
    handle: JoinHandle<Result<Outcome>>,
}

impl Job {
    fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct App {
    shell: Shell,
    page: usize,
    recipe: Recipe,
    base: Recipe,
    source: Option<String>,
    step: usize,
    focus_step: bool,
    library: Result<Library, String>,
    saved: usize,
    library_query: String,
    files: Vec<PathBuf>,
    input_index: usize,
    file_query: String,
    folder: Option<PathBuf>,
    plan: Option<Arc<Plan>>,
    review: review::Inspector,
    reports: VecDeque<Report>,
    results: results::Inspector,
    prompt: Option<Prompt>,
    job: Option<Job>,
    close_after: bool,
    close_ok: bool,
}

fn main() {
    pulse_ui::run("Recipes", |cc, shell| App::new(&cc.egui_ctx, shell));
}

fn line(ui: &mut Ui, text: impl Into<String>, color: Color32) -> Response {
    let text = text.into();
    ui.add(Label::new(RichText::new(&text).color(color)).truncate())
        .on_hover_text(text)
}

fn choose_tool(ui: &mut Ui, tool: &mut Tool) {
    ComboBox::from_id_salt("tool")
        .width(ui.available_width().min(300.))
        .selected_text(tool.name())
        .show_ui(ui, |ui| {
            for candidate in Tool::ALL {
                ui.selectable_value(tool, candidate, candidate.name());
            }
        });
}

impl App {
    fn new(ctx: &Context, shell: Shell) -> Self {
        let library = Library::load(&shell.dir).map_err(|e| format!("{e:#}"));
        let recipe = Recipe::photos();
        let mut app = Self {
            shell,
            page: 0,
            recipe: recipe.clone(),
            base: recipe,
            source: None,
            step: 0,
            focus_step: false,
            library,
            saved: 0,
            library_query: String::new(),
            files: Vec::new(),
            input_index: 0,
            file_query: String::new(),
            folder: None,
            plan: None,
            review: Default::default(),
            reports: VecDeque::new(),
            results: Default::default(),
            prompt: None,
            job: None,
            close_after: false,
            close_ok: false,
        };
        let args = std::env::args_os().skip(1).map(PathBuf::from).collect();
        app.collect(ctx, args);
        app
    }

    fn error(&mut self, message: impl Into<String>) {
        self.prompt = Some(Prompt::Error(message.into()));
    }

    fn reveal(&mut self, path: &Path) {
        if let Err(e) = p::native::reveal(path) {
            self.error(format!(
                "Can't show {}. It may have moved.\n{e}",
                path.display()
            ));
        }
    }

    fn dirty(&self) -> bool {
        self.base != self.recipe
    }

    fn current_plan(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| {
            p.recipe == self.recipe && p.items.iter().map(|i| &i.source).eq(&self.files)
        })
    }

    fn request(&mut self, ctx: &Context, change: Change) {
        let discard_recipe = match &change {
            Change::Preview => false,
            Change::Retry(recipe, _) => self.recipe != *recipe,
            Change::Close | Change::Open(..) => true,
        };
        if discard_recipe && self.dirty() || self.review.edited {
            self.prompt = Some(Prompt::Discard(change));
        } else {
            self.perform(ctx, change);
        }
    }

    fn open(&mut self, recipe: Recipe, source: Option<String>) {
        self.recipe = recipe.clone();
        self.base = recipe;
        self.source = source;
        self.page = 0;
        self.step = 0;
        self.focus_step = true;
        self.plan = None;
        self.review = Default::default();
    }

    fn perform(&mut self, ctx: &Context, change: Change) {
        match change {
            Change::Open(recipe, source) => self.open(recipe, source),
            Change::Preview => {
                let recipe = self.recipe.clone();
                let paths = self.files.clone();
                self.start(ctx, "Previewing changes", move |work| {
                    Ok(Outcome::Review(Arc::new(engine::preview(
                        recipe, paths, work,
                    )?)))
                });
            }
            Change::Retry(recipe, paths) => {
                if self.recipe != recipe {
                    self.open(recipe, None);
                }
                self.set_files(paths);
                self.perform(ctx, Change::Preview);
            }
            Change::Close => {
                self.close_ok = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn preview(&mut self, ctx: &Context) {
        if let Err(e) = self.recipe.validate() {
            self.page = 0;
            self.error(format!("{e:#}"));
        } else if self.files.is_empty() {
            self.page = 1;
            self.shell
                .notice("First add files or drop them into Recipes.");
        } else {
            self.request(ctx, Change::Preview);
        }
    }

    fn run(&mut self, ctx: &Context) {
        if !self.current_plan() {
            self.error("The recipe or files changed. Preview again before running.");
            return;
        }
        let (Some(plan), Some(parent)) = (self.plan.clone(), self.folder.clone()) else {
            return;
        };
        self.start(ctx, "Creating results", move |work| {
            Ok(Outcome::Done(Box::new(run::execute(&plan, &parent, work)?)))
        });
    }

    fn collect(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if self.job.is_some() || self.prompt.is_some() {
            self.shell
                .notice("Finish or cancel the current action before adding files.");
            return;
        }
        let queued = self.files.clone();
        self.start(ctx, "Adding files", move |work| {
            let paths = paths
                .into_iter()
                .map(|p| {
                    if p.is_absolute() {
                        p
                    } else {
                        std::path::absolute(&p).unwrap_or(p)
                    }
                })
                .collect();
            storage::collect(queued, paths, work).map(Outcome::Files)
        });
    }

    fn set_files(&mut self, paths: Vec<PathBuf>) {
        self.files = paths;
        self.file_query.clear();
        self.input_index = 0;
        self.page = 1;
    }

    fn browse(&mut self, ctx: &Context, folders: bool) {
        let picker = rfd::FileDialog::new();
        let paths = if folders {
            picker
                .set_title("Add files from folders (top level only)")
                .pick_folders()
        } else {
            picker.set_title("Add files to Recipes").pick_files()
        };
        if let Some(paths) = paths {
            self.collect(ctx, paths);
        }
    }

    fn choose_folder(&mut self) {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Create a new results folder inside…")
            .pick_folder()
        {
            self.folder = Some(folder);
        }
    }

    fn destination(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui.horizontal(|ui| {
            ui.label(p::small(t, "New folder"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(if self.folder.is_some() {
                        "Change…"
                    } else {
                        "Choose…"
                    })
                    .on_hover_text("Choose parent folder (Ctrl+D)")
                    .clicked()
                {
                    self.choose_folder();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let target = self
                        .folder
                        .as_ref()
                        .map(|p| p.join(self.recipe.folder()).display().to_string())
                        .unwrap_or_else(|| "Choose a location before running".into());
                    line(ui, target, t.ink);
                });
            });
        });
    }

    fn start(
        &mut self,
        ctx: &Context,
        title: &'static str,
        work: impl FnOnce(&Work<'_>) -> Result<Outcome> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        let updates = Latest::new(ctx);
        let send = updates.clone();
        match thread::Builder::new()
            .name(title.into())
            .spawn(move || work(&Work::new(&signal, &|p| send.post(p))))
        {
            Ok(handle) => {
                self.job = Some(Job {
                    title,
                    stop,
                    updates,
                    progress: Progress::default(),
                    handle,
                });
                ctx.request_repaint();
            }
            Err(e) => self.error(format!("Couldn't start this task. Try again.\n{e}")),
        }
    }

    fn poll(&mut self, ctx: &Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.close_ok {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.prompt = None;
            if let Some(job) = &self.job {
                self.close_after = true;
                job.cancel();
            } else {
                self.request(ctx, Change::Close);
            }
        }
        let Some(job) = &mut self.job else { return };
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            job.cancel();
        }
        if let Some(progress) = job.updates.take() {
            job.progress = progress;
        }
        if !job.handle.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let job = self.job.take().unwrap();
        let cancelled = job.stop.load(Ordering::Relaxed);
        match job.handle.join() {
            Ok(Ok(Outcome::Done(report))) => {
                self.results = results::Inspector::for_report(&report);
                if !report.cancelled && report.errors.is_empty() && report.retry().is_empty() {
                    self.review.edited = false;
                }
                self.reports.push_front(*report);
                self.reports.truncate(10);
                self.page = 3;
            }
            Ok(Ok(Outcome::Opened(tool))) => {
                self.shell.notice(format!("Requested {}. Review its queue before continuing.", tool.name()));
            }
            Ok(_) if cancelled => self.shell.notice("Cancelled. No new results."),
            Ok(Ok(Outcome::Files(selection))) => {
                let added = selection.paths.len().saturating_sub(self.files.len());
                self.set_files(selection.paths);
                if selection.skipped > 0 || added == 0 {
                    self.shell.notice(format!("Added {added}. Skipped {} duplicates or subfolders.", selection.skipped));
                }
            }
            Ok(Ok(Outcome::Review(plan))) => {
                self.review = Default::default();
                self.plan = Some(plan);
                self.page = 2;
            }
            Ok(Err(e)) => self.error(format!("{e:#}")),
            Err(_) => self.error("The worker stopped unexpectedly. Check the output location, remove the affected file and preview again."),
        }
        if self.close_after {
            self.close_after = false;
            self.request(ctx, Change::Close);
        }
    }

    fn busy(&self, ui: &mut Ui, job: &Job) {
        let t = self.shell.t;
        let progress = &job.progress;
        let cancelled = job.stop.load(Ordering::Relaxed);
        ui.add_space((ui.available_height() * 0.18).max(0.));
        p::panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.heading(if cancelled {
                    "Stopping safely…"
                } else {
                    job.title
                });
            });
            line(ui, &progress.subject, t.ink);
            let fraction = (progress.done as f32 + progress.partial) / progress.total.max(1) as f32;
            p::meter(ui, t, fraction, t.accent);
            line(
                ui,
                format!(
                    "{} of {}  ·  {}",
                    progress.done + 1,
                    progress.total.max(1),
                    progress.stage
                ),
                t.sub,
            );
            if ui
                .add_enabled(!cancelled, Button::new("Cancel  (Esc)"))
                .clicked()
            {
                job.cancel();
            }
            ui.label(p::small(
                t,
                "An active codec or OCR call may finish first. Completed results are kept.",
            ));
        });
    }

    fn shortcuts(&mut self, ctx: &Context) {
        let ctrl = |k| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, k));
        let shifted = |k| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, k));
        for (page, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
            .into_iter()
            .enumerate()
        {
            if ctrl(key) {
                self.page = page;
            }
        }
        if shifted(Key::O) {
            self.browse(ctx, true);
        } else if ctrl(Key::O) {
            self.browse(ctx, false);
        } else if ctrl(Key::D) {
            self.choose_folder();
        } else if ctrl(Key::Enter) {
            self.preview(ctx);
        } else if ctrl(Key::N) {
            self.request(ctx, Change::Open(Recipe::empty(), None));
        } else if shifted(Key::S) {
            self.save_as();
        } else if ctrl(Key::S) {
            self.save(self.recipe.clone(), self.source.clone());
        } else if ctrl(Key::I) {
            self.import(ctx);
        } else if ctrl(Key::E) {
            self.export();
        } else if self.page == 0 && !ctx.wants_keyboard_input() {
            if ctrl(Key::ArrowUp) {
                self.move_step(self.step, self.step.saturating_sub(1));
            } else if ctrl(Key::ArrowDown) {
                self.move_step(self.step, self.step + 1);
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        self.collect(ctx, p::dropped(ctx));
        if self.job.is_none() && self.prompt.is_none() {
            self.shortcuts(ctx);
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &PAGES,
            "Ctrl+O    Add files\nCtrl+S    Save recipe\nCtrl+Enter    Preview\nCtrl+B    Sidebar",
        );
        let t = self.shell.t;
        p::body(t).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.;
            if let Some(job) = &self.job {
                self.busy(ui, job);
            } else {
                match self.page {
                    0 => self.builder(ui),
                    1 => self.files_page(ui),
                    2 => self.review_page(ui),
                    3 => self.results_page(ui),
                    _ => self.library_page(ui),
                }
            }
        });
        if self.job.is_none()
            && self.prompt.is_none()
            && ctx.input(|i| !i.raw.hovered_files.is_empty())
        {
            Area::new("drop".into())
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .order(Order::Foreground)
                .show(ctx, |ui| {
                    p::card(t)
                        .stroke(Stroke::new(2_f32, t.accent))
                        .show(ui, |ui| {
                            ui.heading("Drop to add files");
                            ui.label("Folders add top-level files only. Nothing runs yet.");
                        });
                });
        }
        self.dialog(ctx);
        self.shell.finish(ctx);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
            let _ = job.handle.join();
        }
    }
}
