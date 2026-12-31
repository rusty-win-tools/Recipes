use crate::{App, Change, Outcome, Prompt};
use pulse_ui::{self as p, egui::*};
use recipes::{recipe::Recipe, storage};
use std::sync::Arc;

fn confirm(ui: &mut Ui, t: p::Palette, text: &str, apply: &mut bool) -> bool {
    ui.horizontal(|ui| {
        *apply = p::primary(ui, t, text).clicked();
        *apply || ui.button("Cancel").clicked()
    })
    .inner
}

impl App {
    pub fn save_as(&mut self) {
        let stem = self.recipe.name.chars().take(72).collect::<String>();
        self.prompt = Some(Prompt::SaveAs(format!("{stem} copy")));
    }

    pub fn save(&mut self, recipe: Recipe, source: Option<String>) {
        let Ok(library) = &mut self.library else {
            self.error("Library unavailable. Export your recipe to JSON to keep a copy, then check Library.");
            return;
        };
        if let Err(e) = library.save(&recipe, source.as_deref()) {
            self.error(format!("Recipe not saved.\n{e:#}"));
            return;
        }
        if self.current_plan()
            && let Some(plan) = self.plan.as_mut().and_then(Arc::get_mut)
        {
            plan.recipe.name.clone_from(&recipe.name);
        }
        self.saved = 0;
        self.library_query.clear();
        self.recipe = recipe.clone();
        self.source = Some(recipe.name.clone());
        self.base = recipe;
        self.shell
            .notice("Saved to your library. Inputs and results stay out of the recipe.");
    }

    pub fn import(&mut self, ctx: &Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Open a recipe in the builder")
            .add_filter("Recipe JSON", &["json"])
            .pick_file()
        {
            match storage::import(&path) {
                Ok(recipe) => self.request(ctx, Change::Open(recipe, None)),
                Err(e) => self.error(format!("Can't import this recipe.\n{e:#}")),
            }
        }
    }

    pub fn export(&mut self) {
        if let Err(e) = self.recipe.validate() {
            self.error(format!("Fix the recipe before exporting.\n{e:#}"));
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Export recipe to a new JSON file")
            .add_filter("Recipe JSON", &["json"])
            .set_file_name(format!("{}.recipe.json", self.recipe.name))
            .save_file()
        {
            match storage::export(&self.recipe, &path) {
                Ok(()) => self
                    .shell
                    .notice("Recipe exported. No inputs, destinations or results included."),
                Err(e) => self.error(format!("Choose a new .json filename.\n{e:#}")),
            }
        }
    }

    fn remove(&mut self, name: &str) {
        let Ok(library) = &mut self.library else {
            return;
        };
        match library.remove(name) {
            Ok(()) => {
                if self.source.as_deref() == Some(name) {
                    self.source = None;
                    self.base = Recipe::empty();
                }
                self.saved = 0;
                self.shell
                    .notice("Removed from the library. Files and results are unchanged.");
            }
            Err(e) => self.error(format!("Couldn't remove the saved recipe.\n{e:#}")),
        }
    }

    pub fn dialog(&mut self, ctx: &Context) {
        let Some(mut prompt) = self.prompt.take() else {
            return;
        };
        let t = self.shell.t;
        let mut apply = false;
        let closed = match &mut prompt {
            Prompt::Error(error) => p::dialog(ctx, t, "Check this action", |ui| {
                ScrollArea::vertical().max_height(224.).show(ui, |ui| {
                    ui.add(Label::new(error.as_str()).wrap());
                });
                ui.horizontal(|ui| {
                    if ui.button("Copy details").clicked() {
                        ctx.copy_text(error.clone());
                    }
                    p::primary(ui, t, "Back").clicked()
                })
                .inner
            }),
            Prompt::Discard(change) => p::dialog(ctx, t, "Discard unsaved changes?", |ui| {
                let replacing = match change {
                    Change::Preview => false,
                    Change::Retry(recipe, _) => *recipe != self.recipe,
                    Change::Open(..) | Change::Close => true,
                };
                if self.dirty() && replacing {
                    ui.label(
                        "You changed the recipe. Cancel and save it first to keep those edits.",
                    );
                }
                if self.review.edited {
                    ui.label("Your review choices and field corrections will be lost.");
                }
                ui.label(p::small(t, "Completed files will not be removed."));
                confirm(ui, t, "Discard and continue", &mut apply)
            }),
            Prompt::Delete(name) => p::dialog(ctx, t, "Remove this saved recipe?", |ui| {
                ui.label(name.as_str());
                ui.label(p::small(
                    t,
                    "This removes the library entry only. It can't be undone.",
                ));
                confirm(ui, t, "Remove", &mut apply)
            }),
            Prompt::SaveAs(name) => p::dialog(ctx, t, "Save a new recipe", |ui| {
                ui.label("Library name");
                ui.add(
                    TextEdit::singleline(name)
                        .char_limit(80)
                        .desired_width(f32::INFINITY),
                );
                ui.label(p::small(t, "Only the steps and their settings are saved."));
                confirm(ui, t, "Save copy", &mut apply)
            }),
            Prompt::Queue(paths) => p::dialog(ctx, t, "Use results as inputs?", |ui| {
                ui.label(format!(
                    "Replace the current queue with {} saved copies?",
                    paths.len()
                ));
                ui.label(p::small(
                    t,
                    "This changes the file list only. Nothing runs automatically.",
                ));
                confirm(ui, t, "Use copies", &mut apply)
            }),
            Prompt::Create => p::dialog(ctx, t, "Create these results?", |ui| {
                let (Some(plan), Some(parent)) = (&self.plan, &self.folder) else {
                    return true;
                };
                let count = plan.count();
                let bytes: u64 = plan
                    .items
                    .iter()
                    .filter(|i| i.include)
                    .filter_map(|i| i.ready.as_ref().ok())
                    .map(|i| i.output_bytes)
                    .sum();
                ui.label(format!(
                    "{count} new copies ({}) · {} skipped",
                    p::bytes(bytes),
                    plan.items.len() - count
                ));
                ScrollArea::vertical().max_height(190.).show(ui, |ui| {
                    ui.label(RichText::new(parent.join(plan.recipe.folder()).display().to_string()).color(t.accent));
                    ui.label("A number is added if this folder already exists. Originals and existing files stay untouched.");
                    if plan.items.iter().any(|i| i.include && i.ready.as_ref().is_ok_and(|v| v.reading.is_some())) {
                        ui.label("Extracted text is saved beside each copy. Corrections affect names and the spreadsheet, not the raw text.");
                    }
                    if let Some((name, _)) = plan.recipe.csv() {
                        ui.label(format!("Spreadsheet: {name}"));
                    }
                    if let Some((name, _)) = plan.recipe.zip() {
                        ui.label(format!("Archive: {name}"));
                    }
                });
                ui.label(p::small(
                    t,
                    "No other tool will open. No files will be sent.",
                ));
                confirm(ui, t, "Create results", &mut apply)
            }),
            Prompt::Spreadsheet(csv) => p::dialog(ctx, t, "Spreadsheet preview", |ui| {
                ui.label(p::small(
                    t,
                    "Only successful copies will appear in the saved CSV.",
                ));
                ScrollArea::both().max_height(240.).show(ui, |ui| {
                    ui.add(Label::new(RichText::new(csv.as_str()).monospace()).extend());
                });
                ui.horizontal(|ui| {
                    if ui.button("Copy preview").clicked() {
                        ctx.copy_text(csv.clone());
                    }
                    ui.button("Close").clicked()
                })
                .inner
            }),
            Prompt::Handoff(request) => {
                p::dialog(ctx, t, &format!("Open {}?", request.tool.name()), |ui| {
                    ui.label("Only continue if you trust this installed or portable application:");
                    ScrollArea::vertical().max_height(188.).show(ui, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(request.executable.display().to_string())
                                    .color(t.accent),
                            )
                            .wrap(),
                        );
                        ui.label(p::section(format!(
                            "{} to queue",
                            crate::file_count(request.files.len())
                        )));
                        for artifact in &request.files {
                            ui.add(Label::new(artifact.path.display().to_string()).wrap());
                        }
                    });
                    ui.label(p::small(t, "Close any running copy first. Confirm further actions, including sending to another PC, in that application."));
                    confirm(ui, t, "Open and queue", &mut apply)
                })
            }
        };
        if !closed {
            self.prompt = Some(prompt);
        } else if apply {
            match prompt {
                Prompt::Discard(change) => self.perform(ctx, change),
                Prompt::Delete(name) => self.remove(&name),
                Prompt::SaveAs(name) => self.save(
                    Recipe {
                        name,
                        ..self.recipe.clone()
                    },
                    None,
                ),
                Prompt::Create => self.run(ctx),
                Prompt::Queue(paths) => self.set_files(paths),
                Prompt::Handoff(request) => self.start(ctx, "Opening results", move |work| {
                    let tool = request.tool;
                    request.launch(work)?;
                    Ok(Outcome::Opened(tool))
                }),
                Prompt::Error(_) | Prompt::Spreadsheet(_) => {}
            }
        }
    }
}
