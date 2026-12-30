use crate::{App, Change, Prompt, choose_tool, line};
use pulse_ui::{self as p, Palette, egui::*};
use recipes::{
    recipe::{DateOrder, Effect, Format, Group, MAX_STEPS, Recipe, Step, TOKENS},
    storage::{Library, MAX_FILES, file_name},
};

struct Grip(usize);

fn node(ui: &mut Ui, t: Palette, i: usize, total: usize, selected: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(32., 62.), Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    let link = Stroke::new(2_f32, t.line);
    if i > 0 {
        painter.line_segment([rect.center_top() - vec2(0., 3.), center], link);
    }
    if i + 1 < total {
        painter.line_segment([center, rect.center_bottom() + vec2(0., 3.)], link);
    }
    painter.circle_filled(center, 14., if selected { t.accent } else { t.surface });
    painter.circle_stroke(center, 14., Stroke::new(1_f32, t.accent));
    painter.text(
        center,
        Align2::CENTER_CENTER,
        (i + 1).to_string(),
        p::bold(p::CAPTION),
        if selected { t.contrast } else { t.accent },
    );
}

pub fn pane(ui: &mut Ui, t: Palette, content: impl FnOnce(&mut Ui)) {
    p::card(t).inner_margin(12).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.set_min_height(ui.available_height().max(0.));
        content(ui);
    });
}

fn field(ui: &mut Ui, value: &mut String, hint: &str) {
    ui.add(
        TextEdit::singleline(value)
            .char_limit(80)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(8, 8)),
    );
}

fn settings(ui: &mut Ui, t: Palette, step: &mut Step) {
    match step {
        Step::Resize { width, height } => {
            ui.label("Fit within · width × height");
            ui.horizontal(|ui| {
                ui.add(DragValue::new(width).speed(4).range(1..=8192).suffix(" px"));
                ui.label("×");
                ui.add(
                    DragValue::new(height)
                        .speed(4)
                        .range(1..=8192)
                        .suffix(" px"),
                );
            });
            ui.horizontal_wrapped(|ui| {
                for n in [800, 1280, 1920, 2560] {
                    if ui
                        .small_button(n.to_string())
                        .on_hover_text(format!("Limit long edge to {n} px"))
                        .clicked()
                    {
                        *width = n;
                        *height = n;
                    }
                }
            });
            ui.label(p::small(t, "Keeps proportions and never enlarges. Click a value to type pixels or drag to adjust."));
            ui.label(p::small(t, "Image steps use still JPEG, PNG, BMP or WebP. Copies are oriented, re-encoded and stripped of metadata."));
        }
        Step::Adjust { effect } => {
            for (setting, label) in [
                (Effect::RotateLeft, "Rotate 90° left"),
                (Effect::RotateRight, "Rotate 90° right"),
                (Effect::Flip, "Mirror horizontally"),
                (Effect::Grayscale, "Grayscale"),
            ] {
                ui.radio_value(effect, setting, label);
            }
            ui.label(p::small(t, "Add more Adjust steps to combine effects. Moving this step before Resize can change the dimensions."));
        }
        Step::Convert { format, quality } => {
            ui.label("Output format");
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(format, Format::WebP, "WebP");
                ui.selectable_value(format, Format::Jpeg, "JPEG");
                ui.selectable_value(format, Format::Png, "PNG");
            });
            if *format == Format::Jpeg {
                ui.label("JPEG quality · 1–100");
                ui.add(Slider::new(quality, 1..=100));
                ui.label(p::small(t, "Higher quality usually means larger files. Transparent areas are filled with white."));
            } else {
                ui.label(p::small(
                    t,
                    "Lossless encoding with transparency. Depending on the source, files may grow.",
                ));
            }
            ui.label(p::small(t, "Sets the final format. Images are encoded once after all edits, with 8-bit color and no embedded metadata."));
        }
        Step::Extract { dates } => {
            ui.label("Ambiguous numeric dates");
            ui.radio_value(dates, DateOrder::MonthFirst, "Month first · 03/07 = Mar 7");
            ui.radio_value(dates, DateOrder::DayFirst, "Day first · 03/07 = Jul 3");
            ui.label(p::small(t, "Reads TXT, CSV, MD and logs. Scans photos and up to 24 PDF pages with offline Windows OCR. Install an OCR language in Windows if needed."));
            ui.label(p::small(t, "Adds a UTF-8 .text.txt file. Check invoice date, vendor, number and total in Review. For best results, extract before resizing."));
        }
        Step::Rename { pattern } => {
            ui.label("File name · extension kept automatically");
            field(ui, pattern, "{index} - {stem}");
            ui.label(p::small(t, "Click a field to append it."));
            ui.horizontal_wrapped(|ui| {
                for token in &TOKENS[..3] {
                    if ui.small_button(*token).clicked() {
                        pattern.push_str(token);
                    }
                }
            });
            ui.label(p::small(t, "After Extract text"));
            ui.horizontal_wrapped(|ui| {
                for token in &TOKENS[3..] {
                    if ui.small_button(*token).clicked() {
                        pattern.push_str(token);
                    }
                }
            });
            ui.label(p::small(t, "{index} follows the file list. {modified} uses UTC. Unsafe characters are cleaned and duplicate names numbered in Review."));
        }
        Step::Organize { by } => {
            ui.label("Put copies in subfolders by");
            ui.radio_value(by, Group::InvoiceMonth, "Invoice month");
            ui.radio_value(by, Group::ModifiedMonth, "Modified month · UTC");
            ui.radio_value(by, Group::FileType, "Output file type");
            ui.label(p::small(t, "Months use YYYY-MM. Invoice month needs Extract text. Missing dates go to Undated unless you correct them in Review."));
        }
        Step::Spreadsheet { name, excerpt } => {
            ui.label("Spreadsheet name · .csv added");
            field(ui, name, "Register");
            ui.checkbox(excerpt, "Include first 240 text characters");
            ui.label(p::small(t, "One row per successful copy: source, relative output, size in bytes, invoice fields and text file. Excerpts require Extract text."));
            ui.label(p::small(t, "UTF-8 comma-separated values. Check that sensitive fields are appropriate before sharing."));
        }
        Step::Compress { name, level } => {
            ui.label("Archive name · .zip added");
            field(ui, name, "Bundle");
            ui.label("Compression · 1 fast to 9 dense");
            ui.add(Slider::new(level, 1..=9));
            ui.label(p::small(t, "Creates one ZIP with successful copies, extracted text and the CSV if present. Individual files are kept."));
            ui.label(p::small(
                t,
                "ZIP is not encrypted. Already compressed images may not shrink further.",
            ));
        }
        Step::Handoff { tool } => {
            ui.label("Suggest a tool in Results");
            choose_tool(ui, tool);
            ui.label(p::small(t, "Nothing opens automatically. After the run, review exactly which files to queue, then confirm the tool."));
            ui.label(p::small(t, "To send a ZIP to another PC, choose Rusty Relay. You still choose the recipient and confirm sending in Relay."));
        }
    }
}

impl App {
    pub fn move_step(&mut self, from: usize, to: usize) {
        if from != to && from < self.recipe.steps.len() && to < self.recipe.steps.len() {
            let step = self.recipe.steps.remove(from);
            self.recipe.steps.insert(to, step);
            self.step = to;
            self.focus_step = true;
        }
    }

    fn steps(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui.horizontal(|ui| {
            ui.label(p::section(format!("Steps · {}", self.recipe.steps.len())));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(self.recipe.steps.len() < MAX_STEPS, |ui| {
                    ui.menu_button("+ Add step", |ui| {
                        ui.spacing_mut().item_spacing.y = 3.;
                        ScrollArea::vertical().max_height(272.).show(ui, |ui| {
                            for choice in Step::choices() {
                                if ui
                                    .add_enabled(
                                        self.recipe.accepts(&choice),
                                        Button::new(choice.label()),
                                    )
                                    .on_hover_text(choice.detail())
                                    .clicked()
                                {
                                    self.step = self.recipe.add(choice);
                                    self.focus_step = true;
                                    ui.close();
                                }
                            }
                        });
                    });
                });
            });
        });
        if self.recipe.steps.is_empty() {
            ui.label("Add a step to start, or choose a template from Library.");
            if ui.button("Browse templates").clicked() {
                self.page = 4;
            }
            return;
        }
        ui.label(p::small(t, "Drag numbered steps to reorder."));
        let mut reorder = None;
        ScrollArea::vertical()
            .id_salt("steps")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                for (i, step) in self.recipe.steps.iter().enumerate() {
                    let selected = i == self.step;
                    let detail = step.detail();
                    let row = ui.horizontal(|ui| {
                        let id = ui.make_persistent_id(("move", i));
                        ui.dnd_drag_source(id, Grip(i), |ui| {
                            node(ui, t, i, self.recipe.steps.len(), selected);
                        })
                        .response
                        .on_hover_text("Drag to move this step");
                        p::item(ui, t, step.label(), &detail, selected).on_hover_text(&detail)
                    });
                    if row.inner.clicked() {
                        self.step = i;
                    }
                    if self.focus_step && selected {
                        row.response.scroll_to_me(None);
                        self.focus_step = false;
                    }
                    if row.response.dnd_hover_payload::<Grip>().is_some() {
                        ui.painter().rect_stroke(
                            row.response.rect,
                            p::RADIUS,
                            Stroke::new(2_f32, t.accent),
                            StrokeKind::Inside,
                        );
                    }
                    if let Some(from) = row.response.dnd_release_payload::<Grip>() {
                        reorder = Some((from.0, i));
                    }
                }
            });
        if let Some((from, to)) = reorder {
            self.move_step(from, to);
        }
    }

    fn inspector(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let Some(selected) = self.recipe.steps.get(self.step) else {
            ui.label(p::section("Step settings"));
            ui.label(p::small(
                t,
                "Select a step on the left to change its options.",
            ));
            return;
        };
        ui.label(p::section(format!(
            "{:02}   {}",
            self.step + 1,
            selected.label()
        )));
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.step > 0, Button::new("Up"))
                .on_hover_text("Move up (Ctrl+Up)")
                .clicked()
            {
                self.move_step(self.step, self.step.saturating_sub(1));
            }
            if ui
                .add_enabled(self.step + 1 < self.recipe.steps.len(), Button::new("Down"))
                .on_hover_text("Move down (Ctrl+Down)")
                .clicked()
            {
                self.move_step(self.step, self.step + 1);
            }
            if ui.button("Remove").clicked() {
                self.recipe.steps.remove(self.step);
                self.step = self.step.min(self.recipe.steps.len().saturating_sub(1));
                self.focus_step = true;
            }
        });
        ui.separator();
        if let Some(step) = self.recipe.steps.get_mut(self.step) {
            ScrollArea::vertical()
                .id_salt(("settings", self.step, step.label()))
                .show(ui, |ui| {
                    ui.push_id((self.step, step.label()), |ui| settings(ui, t, step));
                });
        }
    }

    pub fn builder(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let ctx = ui.ctx().clone();
        p::header(ui, "Builder", |ui| {
            if p::primary(ui, t, "Preview")
                .on_hover_text("Dry run (Ctrl+Enter)")
                .clicked()
            {
                self.preview(&ctx);
            }
            if ui
                .button("Save")
                .on_hover_text("Save to Library (Ctrl+S)")
                .clicked()
            {
                self.save(self.recipe.clone(), self.source.clone());
            }
            ui.menu_button("More", |ui| {
                if ui.button("New recipe").clicked() {
                    ui.close();
                    self.request(&ctx, Change::Open(Recipe::empty(), None));
                }
                if ui.button("Save a copy…").clicked() {
                    ui.close();
                    self.save_as();
                }
                if ui.button("Import JSON…").clicked() {
                    ui.close();
                    self.import(&ctx);
                }
                if ui.button("Export JSON…").clicked() {
                    ui.close();
                    self.export();
                }
            });
            if ui.button("Library").clicked() {
                self.page = 4;
            }
        });
        ui.horizontal(|ui| {
            p::badge(
                ui,
                t,
                if self.dirty() {
                    "Edited"
                } else if self.source.is_some() {
                    "Saved"
                } else {
                    "Draft"
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Add files…").on_hover_text("Ctrl+O").clicked() {
                    self.browse(&ctx, false);
                }
                if ui
                    .button(crate::file_count(self.files.len()))
                    .on_hover_text("Manage files and destination")
                    .clicked()
                {
                    self.page = 1;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    field(ui, &mut self.recipe.name, "Recipe name");
                });
            });
        });
        if let Err(e) = self.recipe.validate() {
            line(ui, format!("{e:#}"), t.warning);
        } else if self.files.is_empty() {
            line(
                ui,
                "Drop files or folders here. Preview is offline and creates no output.",
                t.sub,
            );
        } else if self.current_plan() {
            if ui.link("Return to the current review").clicked() {
                self.page = 2;
            }
        } else {
            line(
                ui,
                "Preview to inspect names, sizes and extracted fields before writing.",
                t.sub,
            );
        }
        ui.columns(2, |cols| {
            pane(&mut cols[0], t, |ui| self.steps(ui));
            pane(&mut cols[1], t, |ui| self.inspector(ui));
        });
    }

    pub fn files_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let t = self.shell.t;
        p::header(ui, "Files", |ui| {
            if p::primary(ui, t, "Preview").clicked() {
                self.preview(&ctx);
            }
            if ui.button("Add files…").on_hover_text("Ctrl+O").clicked() {
                self.browse(&ctx, false);
            }
            if ui
                .button("Add folder…")
                .on_hover_text("Top-level files only (Ctrl+Shift+O)")
                .clicked()
            {
                self.browse(&ctx, true);
            }
        });
        self.destination(ui);
        if self.files.is_empty() {
            p::empty(
                ui,
                t,
                "\u{e8b7}",
                "Drop files or folders here",
                "Add up to 256 local files. Folders add top-level files only. Choosing files never runs a recipe.",
            );
            ui.label(p::small(t, "Photos: JPEG, PNG, BMP or WebP. Invoices: scans, PDFs or text. File steps also accept DOCX, PPTX, XLSX and ZIP."));
            if ui.button("Choose a recipe").clicked() {
                self.page = 4;
            }
            return;
        }
        p::filter_bar(
            ui,
            t,
            &mut self.file_query,
            "Filter files  (Ctrl+F)",
            &format!("{} / {MAX_FILES}", self.files.len()),
        );
        let mut filter = p::TextFilter::new(&self.file_query);
        let indices: Vec<_> = self
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, path)| filter.matches(&path.to_string_lossy()).then_some(i))
            .collect();
        if !indices.contains(&self.input_index)
            && let Some(first) = indices.first()
        {
            self.input_index = *first;
        }
        if indices.is_empty() {
            ui.label(p::small(
                t,
                "No matches. Clear the filter to see the full queue.",
            ));
            return;
        }
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(p::small(t, "Queue"));
            if ui
                .button("Remove")
                .on_hover_text("Remove the selected file from this queue only")
                .clicked()
            {
                self.files.remove(self.input_index);
                self.input_index = self.input_index.min(self.files.len().saturating_sub(1));
                changed = true;
            }
            ui.add_enabled_ui(self.file_query.is_empty(), |ui| {
                if ui
                    .button("Clear")
                    .on_hover_text("Empty the entire queue, not the folder")
                    .clicked()
                {
                    self.set_files(Vec::new());
                    changed = true;
                }
                if ui
                    .add_enabled(self.input_index > 0, Button::new("Up"))
                    .clicked()
                {
                    self.files.swap(self.input_index, self.input_index - 1);
                    self.input_index -= 1;
                }
                if ui
                    .add_enabled(self.input_index + 1 < self.files.len(), Button::new("Down"))
                    .clicked()
                {
                    self.files.swap(self.input_index, self.input_index + 1);
                    self.input_index += 1;
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                line(ui, &self.recipe.name, t.accent);
            });
        });
        if changed {
            ctx.request_repaint();
            return;
        }
        ScrollArea::vertical().id_salt("queue").show_rows(
            ui,
            p::ROW,
            indices.len(),
            |ui, range| {
                for &i in &indices[range] {
                    let path = &self.files[i];
                    let folder = path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    let response = p::row(
                        ui,
                        t,
                        &[
                            (&format!("{:03}", i + 1), 0.1, Align::Min),
                            (file_name(path), 0.42, Align::Min),
                            (&folder, 0.48, Align::Min),
                        ],
                        false,
                        self.input_index == i,
                    )
                    .on_hover_text(path.display().to_string());
                    if response.clicked() {
                        self.input_index = i;
                    }
                }
            },
        );
    }

    fn starters(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui.label(p::section("Start with a recipe"));
        ScrollArea::vertical().id_salt("starters").show(ui, |ui| {
            for (recipe, description) in [
                (Recipe::photos(), "Resize → WebP → ZIP → Relay"),
                (Recipe::invoices(), "Extract → rename → month → CSV"),
                (Recipe::archive(), "Modified month → CSV → ZIP"),
            ] {
                if p::item(ui, t, &recipe.name, description, false).on_hover_text(description).clicked() {
                    self.request(ui.ctx(), Change::Open(recipe, None));
                }
            }
            ui.label(p::small(t, "Templates are always available. Save edits under a library name to use them again."));
        });
    }

    fn saved_recipes(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui.horizontal(|ui| {
            ui.label(p::section("Your recipes"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Reload").clicked() {
                    self.library = Library::load(&self.shell.dir).map_err(|e| format!("{e:#}"));
                    self.saved = 0;
                }
            });
        });
        let book = match &self.library {
            Ok(library) => library,
            Err(e) => {
                ui.colored_label(t.danger, "Library unavailable");
                ui.label(p::small(t, "Check library.json, then reload. Saving is disabled to protect existing recipes."));
                line(ui, e, t.sub);
                if ui.button("Show library folder").clicked() {
                    self.reveal(&self.shell.dir.clone());
                }
                return;
            }
        };
        if book.recipes.is_empty() {
            ui.label("No saved recipes yet.");
            ui.label(p::small(t, "Start with a template or import JSON, edit the steps, then press Ctrl+S. Saved recipes contain no input or result paths."));
            return;
        }
        p::search(
            ui,
            &mut self.library_query,
            "Find a recipe  (Ctrl+F)",
            ui.available_width() - 22.,
        );
        let mut filter = p::TextFilter::new(&self.library_query);
        let indices: Vec<_> = book
            .recipes
            .iter()
            .enumerate()
            .filter_map(|(i, r)| filter.matches(&r.name).then_some(i))
            .collect();
        if indices.is_empty() {
            ui.label("No matching recipes.");
            return;
        }
        if !indices.contains(&self.saved) {
            self.saved = indices[0];
        }
        let mut open = false;
        ui.horizontal_wrapped(|ui| {
            open = p::primary(ui, t, "Open").clicked();
            if ui.button("Remove…").clicked() {
                self.prompt = Some(Prompt::Delete(book.recipes[self.saved].name.clone()));
            }
        });
        ScrollArea::vertical()
            .id_salt("saved")
            .show_rows(ui, 62., indices.len(), |ui, range| {
                for &i in &indices[range] {
                    let recipe = &book.recipes[i];
                    let detail = recipe
                        .steps
                        .iter()
                        .map(Step::label)
                        .collect::<Vec<_>>()
                        .join(" → ");
                    let response = p::item(ui, t, &recipe.name, &detail, self.saved == i)
                        .on_hover_text(format!("{}\n{detail}", recipe.name));
                    if response.clicked() {
                        self.saved = i;
                        open = response.double_clicked();
                    }
                }
            });
        if open {
            let recipe = book.recipes[self.saved].clone();
            let name = recipe.name.clone();
            self.request(ui.ctx(), Change::Open(recipe, Some(name)));
        }
    }

    pub fn library_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let ctx = ui.ctx().clone();
        p::header(ui, "Library", |ui| {
            if p::primary(ui, t, "New recipe")
                .on_hover_text("Ctrl+N")
                .clicked()
            {
                self.request(&ctx, Change::Open(Recipe::empty(), None));
            }
            if ui.button("Import JSON…").on_hover_text("Ctrl+I").clicked() {
                self.import(&ctx);
            }
        });
        ui.horizontal(|ui| {
            ui.label(p::small(t, "Current"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Export JSON…")
                    .on_hover_text("Export current recipe (Ctrl+E)")
                    .clicked()
                {
                    self.export();
                }
                if ui
                    .button("Save a copy…")
                    .on_hover_text("Ctrl+Shift+S")
                    .clicked()
                {
                    self.save_as();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    line(ui, &self.recipe.name, t.accent);
                });
            });
        });
        ui.columns(2, |cols| {
            pane(&mut cols[0], t, |ui| self.starters(ui));
            pane(&mut cols[1], t, |ui| self.saved_recipes(ui));
        });
    }
}
