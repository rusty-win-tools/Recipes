use crate::{App, Prompt, builder::pane, line};
use pulse_ui::{self as p, Palette, egui::*};
use recipes::{
    documents,
    engine::{Entry, Plan, Reading},
    photo::Thumbnail,
    storage::file_name,
};
use std::sync::Arc;

#[derive(Default)]
pub struct Inspector {
    pub edited: bool,
    selected: usize,
    errors_only: bool,
    textures: Option<(usize, [TextureHandle; 2])>,
}

fn edit_field(ui: &mut Ui, t: Palette, label: &str, value: &mut String, hint: &str) -> bool {
    ui.label(p::small(t, label));
    ui.add(
        TextEdit::singleline(value)
            .desired_width(f32::INFINITY)
            .char_limit(96)
            .hint_text(hint)
            .margin(Margin::symmetric(6, 7)),
    )
    .changed()
}

fn review_fields(ui: &mut Ui, t: Palette, reading: &mut Reading) -> bool {
    let fields = &mut reading.fields;
    ui.separator();
    ui.label(p::section("Check invoice fields"));
    ui.label(p::small(
        t,
        "Guesses can be wrong. Corrections update names, folders and CSV, not the extracted text.",
    ));
    let mut changed = edit_field(
        ui,
        t,
        "Invoice date · YYYY-MM-DD",
        &mut fields.date,
        "Undated",
    );
    if !documents::valid_date(&fields.date) {
        ui.colored_label(
            t.danger,
            "Enter a real date as YYYY-MM-DD or clear this field.",
        );
    } else if fields.date.is_empty() {
        ui.colored_label(t.warning, "No date. Invoice month will use Undated.");
    }
    changed |= edit_field(ui, t, "Vendor", &mut fields.vendor, "Unknown");
    changed |= edit_field(
        ui,
        t,
        "Invoice number",
        &mut fields.number,
        "File stem for renaming",
    );
    changed |= edit_field(
        ui,
        t,
        "Total",
        &mut fields.total,
        "As printed, including currency",
    );
    ui.collapsing("Extracted text", |ui| {
        if ui.button("Copy full text").clicked() {
            ui.ctx().copy_text(reading.text.clone());
        }
        let excerpt = reading.text.chars().take(6000).collect::<String>();
        if excerpt.len() < reading.text.len() {
            ui.label(p::small(t, "Showing the first 6,000 characters."));
        }
        ui.add(Label::new(excerpt).wrap().selectable(true));
    });
    changed
}

impl Inspector {
    fn rows(&mut self, ui: &mut Ui, t: Palette, plan: &mut Plan) -> bool {
        let mut changed = false;
        let errors = plan.items.iter().filter(|i| i.ready.is_err()).count();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.errors_only, false, "All");
            ui.selectable_value(&mut self.errors_only, true, format!("Errors {errors}"));
            ui.menu_button("Include", |ui| {
                for (value, text) in [(true, "All ready files"), (false, "None")] {
                    if ui.button(text).clicked() {
                        for item in &mut plan.items {
                            if item.ready.is_ok() && item.include != value {
                                item.include = value;
                                changed = true;
                            }
                        }
                        ui.close();
                    }
                }
            });
        });
        let visible: Vec<_> = (0..plan.items.len())
            .filter(|&i| !self.errors_only || plan.items[i].ready.is_err())
            .collect();
        if visible.is_empty() {
            ui.label("No errors. Choose All to review files.");
            return changed;
        }
        if !visible.contains(&self.selected) {
            self.selected = visible[0];
        }
        ScrollArea::vertical()
            .id_salt(("changes", self.errors_only))
            .show_rows(ui, 62., visible.len(), |ui, range| {
                for &i in &visible[range] {
                    let item = &mut plan.items[i];
                    let source = file_name(&item.source);
                    ui.horizontal(|ui| {
                        let message = match &item.ready {
                            Ok(ready) => {
                                if ui
                                    .checkbox(&mut item.include, "")
                                    .on_hover_text(format!("Include {source}"))
                                    .changed()
                                {
                                    self.selected = i;
                                    changed = true;
                                }
                                if !item.include {
                                    "Excluded".into()
                                } else if !ready.valid() {
                                    "Correct the date before running".into()
                                } else {
                                    ready.relative.display().to_string()
                                }
                            }
                            Err(_) => {
                                ui.colored_label(t.danger, "!");
                                "Can't process · skipped".into()
                            }
                        };
                        if p::item(ui, t, source, &message, self.selected == i)
                            .on_hover_text(format!("{}\n{message}", item.source.display()))
                            .clicked()
                        {
                            self.selected = i;
                        }
                    });
                }
            });
        changed
    }

    fn gallery(&mut self, ui: &mut Ui, t: Palette, photos: &[Thumbnail; 2]) {
        if !self
            .textures
            .as_ref()
            .is_some_and(|(i, _)| *i == self.selected)
        {
            let handles = photos.each_ref().map(|image| {
                let pixels = &image.pixels;
                let size = [pixels.width() as usize, pixels.height() as usize];
                ui.ctx().load_texture(
                    "review",
                    ColorImage::from_rgba_unmultiplied(size, pixels.as_raw()),
                    TextureOptions::LINEAR,
                )
            });
            self.textures = Some((self.selected, handles));
        }
        if let Some((_, textures)) = &self.textures {
            ui.columns(2, |cols| {
                for (i, col) in cols.iter_mut().enumerate() {
                    let thumb = &photos[i];
                    col.label(p::small(t, if i == 0 { "Before" } else { "After" }));
                    let size = textures[i].size_vec2();
                    let scale = (col.available_width() / size.x).min(1.);
                    col.image((textures[i].id(), size * scale));
                    col.label(p::small(
                        t,
                        format!("{} × {} px", thumb.width, thumb.height),
                    ));
                }
            });
        }
    }

    fn detail(&mut self, ui: &mut Ui, t: Palette, item: &mut Entry) -> bool {
        let mut changed = false;
        ScrollArea::vertical().id_salt(("details", self.selected)).show(ui, |ui| {
            ui.push_id(self.selected, |ui| {
                ui.label(p::small(t, "Original"));
                ui.add(Label::new(item.source.display().to_string()).wrap().selectable(true));
                match &mut item.ready {
                    Err(error) => {
                        ui.colored_label(t.danger, "Skipped in this run");
                        ui.add(Label::new(error.as_str()).wrap());
                        ui.label(p::small(t, "Fix or remove the input in Files, or change the recipe and preview again."));
                    }
                    Ok(ready) => {
                        ui.label(p::small(t, if item.include { "New copy" } else { "Excluded · proposed name" }));
                        ui.add(Label::new(RichText::new(ready.relative.display().to_string()).color(t.accent)).wrap().selectable(true));
                        if ready.collision {
                            ui.colored_label(t.warning, "Duplicate name · numbered automatically");
                        }
                        if let Some(side) = &ready.sidecar {
                            ui.add(Label::new(p::small(t, format!("Text: {}", side.display()))).wrap());
                        }
                        ui.label(format!("{} → {}", p::bytes(ready.input_bytes), p::bytes(ready.output_bytes)));
                        if let Some(photos) = &ready.photos {
                            self.gallery(ui, t, photos);
                        }
                        if let Some(reading) = &mut ready.reading {
                            changed = review_fields(ui, t, reading);
                        }
                    }
                }
            });
        });
        changed
    }
}

impl App {
    pub fn review_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let ctx = ui.ctx().clone();
        if !self.current_plan() {
            p::header(ui, "Review", |ui| {
                if p::primary(ui, t, "Preview")
                    .on_hover_text("Ctrl+Enter")
                    .clicked()
                {
                    self.preview(&ctx);
                }
                if ui.button("Files").clicked() {
                    self.page = 1;
                }
                if ui.button("Builder").clicked() {
                    self.page = 0;
                }
            });
            self.destination(ui);
            p::empty(
                ui,
                t,
                "\u{e890}",
                if self.plan.is_some() {
                    "Files or steps changed"
                } else {
                    "Preview before running"
                },
                "Preview checks the files, performs image edits and extracts text without writing results. Check the proposed changes, exclude items and correct invoice fields here.",
            );
            line(
                ui,
                format!("{}  ·  {} inputs", self.recipe.name, self.files.len()),
                t.sub,
            );
            return;
        }
        let Some(plan) = self.plan.as_ref() else {
            return;
        };
        let count = plan.count();
        let problem = plan.validate().err().map(|e| format!("{e:#}"));
        let csv = plan.recipe.csv();
        let mut create = false;
        let mut refresh = false;
        let mut show_csv = false;
        p::header(ui, "Review", |ui| {
            let action = ui
                .add_enabled_ui(problem.is_none(), |ui| {
                    p::primary(ui, t, &format!("Create {count} copies…"))
                })
                .inner;
            create = action
                .on_disabled_hover_text(problem.as_deref().unwrap_or_default())
                .clicked();
            refresh = ui
                .button("Refresh")
                .on_hover_text("Discard review choices and preview again")
                .clicked();
            if csv.is_some() {
                show_csv = ui
                    .button("CSV…")
                    .on_hover_text("Preview spreadsheet rows")
                    .clicked();
            }
        });
        if let Some(error) = problem {
            line(ui, error, t.warning);
        } else {
            let mut notes = vec![format!(
                "{count} included · {} skipped",
                plan.items.len() - count
            )];
            if let Some((name, _)) = csv {
                notes.push(name);
            }
            if let Some((name, _)) = plan.recipe.zip() {
                notes.push(name);
            }
            if let Some(tool) = plan.recipe.handoff() {
                notes.push(format!("{} by request", tool.name()));
            }
            line(ui, notes.join("  ·  "), t.sub);
        }
        if show_csv {
            self.prompt = Some(Prompt::Spreadsheet(plan.spreadsheet(|_| true)));
        }
        self.destination(ui);
        if refresh {
            self.preview(&ctx);
            return;
        }
        if create {
            if self.folder.is_none() {
                self.choose_folder();
            }
            if self.folder.is_some() {
                self.prompt = Some(Prompt::Create);
            }
        }
        let Some(plan) = self.plan.as_mut().and_then(Arc::get_mut) else {
            return;
        };
        let mut changed = false;
        ui.columns(2, |cols| {
            pane(&mut cols[0], t, |ui| {
                changed |= self.review.rows(ui, t, plan)
            });
            pane(&mut cols[1], t, |ui| {
                if let Some(item) = plan.items.get_mut(self.review.selected) {
                    changed |= self.review.detail(ui, t, item);
                }
            });
        });
        if changed {
            self.review.edited = true;
            if let Err(e) = plan.assign() {
                self.error(format!("{e:#}"));
            }
            ctx.request_repaint();
        }
    }
}
