use crate::{App, Change, Prompt, builder::pane, choose_tool, line};
use pulse_ui::{self as p, Palette, egui::*};
use recipes::{
    handoff::Request,
    recipe::Tool,
    run::{Artifact, Report, ResultItem, State},
    storage::file_name,
};
use std::path::PathBuf;

#[derive(PartialEq, Eq, Default)]
enum Scope {
    #[default]
    Selected,
    Copies,
    Contents,
}

pub struct Inspector {
    run: usize,
    selected: usize,
    problems: bool,
    tool: Tool,
    scope: Scope,
    text: bool,
}

impl Default for Inspector {
    fn default() -> Self {
        Self {
            run: 0,
            selected: 0,
            problems: false,
            tool: Tool::Relay,
            scope: Scope::Selected,
            text: false,
        }
    }
}

enum Event {
    Reveal(PathBuf),
    Queue(Vec<PathBuf>),
    Retry(Vec<PathBuf>),
    Open(Tool, Vec<Artifact>),
    Details(String),
}

enum Row<'a> {
    Batch(&'static str, &'a Artifact),
    Input(&'a ResultItem),
}

impl Row<'_> {
    fn artifact(&self, text: bool) -> Option<&Artifact> {
        match self {
            Self::Batch(_, output) => Some(output),
            Self::Input(item) => item
                .files
                .get(usize::from(text))
                .or_else(|| item.files.first()),
        }
    }

    fn problem(&self) -> bool {
        matches!(self, Self::Input(item) if item.state.retry())
    }

    fn labels(&self) -> (String, String) {
        match self {
            Self::Batch(kind, file) => (
                format!("{kind} · {}", file_name(&file.path)),
                p::bytes(file.bytes),
            ),
            Self::Input(item) => {
                let title = format!("{} · {}", item.state.label(), file_name(&item.source));
                let detail = match &item.state {
                    State::Written => item
                        .files
                        .first()
                        .map(|f| file_name(&f.path).to_owned())
                        .unwrap_or_default(),
                    State::Failed(message) => message.clone(),
                    State::Excluded => "Left out in Review".into(),
                    State::Cancelled => "Not completed · retry available".into(),
                };
                (title, detail)
            }
        }
    }
}

impl Inspector {
    pub fn for_report(report: &Report) -> Self {
        let tool = report.recipe.handoff().unwrap_or(Tool::Relay);
        let copies = matches!(tool, Tool::ImageConverter | Tool::FileCompressor)
            || (report.recipe.handoff().is_some() && report.archive.is_none());
        Self {
            tool,
            scope: if copies {
                Scope::Copies
            } else {
                Scope::Selected
            },
            ..Self::default()
        }
    }

    fn rows(&mut self, ui: &mut Ui, t: Palette, rows: &[Row<'_>]) {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.problems, false, "All results");
            ui.selectable_value(&mut self.problems, true, "Needs attention");
        });
        let visible: Vec<_> = (0..rows.len())
            .filter(|&i| !self.problems || rows[i].problem())
            .collect();
        if visible.is_empty() {
            ui.label("No failed or cancelled items.");
            return;
        }
        if !visible.contains(&self.selected) {
            self.selected = visible[0];
            self.text = false;
        }
        ScrollArea::vertical()
            .id_salt(("results", self.run, self.problems))
            .show_rows(ui, 62., visible.len(), |ui, range| {
                for &i in &visible[range] {
                    let (title, detail) = rows[i].labels();
                    if p::item(ui, t, &title, &detail, i == self.selected)
                        .on_hover_text(&detail)
                        .clicked()
                    {
                        self.selected = i;
                        self.text = false;
                        self.scope = Scope::Selected;
                    }
                }
            });
    }

    fn handoff(
        &mut self,
        ui: &mut Ui,
        t: Palette,
        report: &Report,
        selected: Option<&Artifact>,
        event: &mut Option<Event>,
    ) {
        ui.label(p::section("Open with Rusty"));
        choose_tool(ui, &mut self.tool);
        let count = report.saved();
        let all = report.collected().count();
        let scope = match self.scope {
            Scope::Selected => "Selected file".into(),
            Scope::Copies => format!("All {count} copies"),
            Scope::Contents => format!("Copies, text and CSV ({all})"),
        };
        ComboBox::from_id_salt("handoff-files")
            .width(ui.available_width().min(300.))
            .selected_text(scope)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.scope, Scope::Selected, "Selected file");
                ui.selectable_value(
                    &mut self.scope,
                    Scope::Copies,
                    format!("All {count} copies"),
                );
                if all > count {
                    ui.selectable_value(
                        &mut self.scope,
                        Scope::Contents,
                        format!("Copies, text and CSV ({all})"),
                    );
                }
            });
        let available = match self.scope {
            Scope::Selected => selected.is_some(),
            Scope::Copies | Scope::Contents => count != 0,
        };
        if ui
            .add_enabled_ui(available, |ui| p::primary(ui, t, "Review handoff…"))
            .inner
            .clicked()
        {
            let files = match self.scope {
                Scope::Selected => selected.into_iter().cloned().collect(),
                Scope::Copies => report.copies().cloned().collect(),
                Scope::Contents => report.collected().cloned().collect(),
            };
            *event = Some(Event::Open(self.tool, files));
        }
        ui.label(p::small(t, if self.tool == Tool::Relay {
            "Queue files for another PC. Select a ZIP to share one bundle. Sending still requires approval in Relay."
        } else {
            "Queue the chosen results in the installed app. No action runs there until you request it."
        }));
    }

    fn detail(
        &mut self,
        ui: &mut Ui,
        t: Palette,
        report: &Report,
        row: &Row<'_>,
        event: &mut Option<Event>,
    ) {
        ScrollArea::vertical().id_salt(("result-detail", self.run, self.selected)).show(ui, |ui| {
            if let Row::Input(item) = row {
                line(ui, format!("Input: {}", item.source.display()), t.sub);
                if let State::Failed(error) = &item.state {
                    ui.colored_label(t.danger, "This item failed");
                    ui.add(Label::new(error).wrap().selectable(true));
                } else if item.state == State::Cancelled {
                    ui.colored_label(t.warning, "Cancelled before completion.");
                } else if item.state == State::Excluded {
                    ui.label("Not included in this run.");
                }
                if item.state.retry() {
                    if ui.button("Retry this file").clicked() {
                        *event = Some(Event::Retry(vec![item.source.clone()]));
                    }
                    ui.label(p::small(t, "Retry starts a new preview. You can also edit the recipe or inputs first."));
                }
                if item.files.len() > 1 {
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(&mut self.text, false, "Copy");
                        ui.selectable_value(&mut self.text, true, "Extracted text");
                    });
                }
            }
            let artifact = row.artifact(self.text);
            if let Some(output) = artifact {
                let relative = output.path.strip_prefix(&report.root).unwrap_or(&output.path);
                ui.add(Label::new(RichText::new(relative.display().to_string()).color(t.accent).font(p::bold(16.))).wrap());
                ui.label(p::small(t, p::bytes(output.bytes)));
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Show in folder").clicked() {
                        *event = Some(Event::Reveal(output.path.clone()));
                    }
                    if ui.button("Copy path").clicked() {
                        ui.ctx().copy_text(output.path.display().to_string());
                    }
                });
                ui.separator();
            }
            if artifact.is_some() || report.saved() > 0 {
                self.handoff(ui, t, report, artifact, event);
            }
        });
    }
}

impl App {
    pub fn results_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        if self.reports.is_empty() {
            ui.heading("Results");
            p::empty(
                ui,
                t,
                "\u{e73e}",
                "No runs this session",
                "After you review and create copies, inspect individual results here, retry failures or open selected files in a Rusty tool.",
            );
            if p::primary(ui, t, "Go to review").clicked() {
                self.page = 2;
            }
            return;
        }
        let ctx = ui.ctx().clone();
        let mut event = None;
        let mut selected_run = self.results.run;
        let report = &self.reports[selected_run];
        let retry = report.retry();
        p::header(ui, "Results", |ui| {
            if p::primary(ui, t, "Open folder").clicked() {
                event = Some(Event::Reveal(report.root.clone()));
            }
            if !retry.is_empty()
                && ui
                    .button(format!("Retry {}", retry.len()))
                    .on_hover_text("Preview only failed or cancelled inputs")
                    .clicked()
            {
                event = Some(Event::Retry(retry));
            }
            if ui
                .add_enabled(report.saved() > 0, Button::new("Use copies…"))
                .on_hover_text("Use successful copies as new inputs")
                .clicked()
            {
                event = Some(Event::Queue(
                    report.copies().map(|f| f.path.clone()).collect(),
                ));
            }
        });
        ui.horizontal(|ui| {
            ComboBox::from_id_salt("run-history")
                .width((ui.available_width() * 0.42).min(360.))
                .selected_text(file_name(&report.root))
                .show_ui(ui, |ui| {
                    for (i, run) in self.reports.iter().enumerate() {
                        ui.selectable_value(
                            &mut selected_run,
                            i,
                            format!("{} · {}", self.reports.len() - i, file_name(&run.root)),
                        )
                        .on_hover_text(run.root.display().to_string());
                    }
                })
                .response
                .on_hover_text("Up to ten runs from this session");
            let saved = report.saved();
            let failed = report
                .items
                .iter()
                .filter(|i| matches!(i.state, State::Failed(_)))
                .count();
            line(
                ui,
                format!(
                    "{saved} saved · {failed} failed · {} skipped",
                    report.items.len() - saved - failed
                ),
                if failed > 0 { t.warning } else { t.accent },
            );
        });
        if selected_run != self.results.run {
            self.results = Inspector::for_report(&self.reports[selected_run]);
            self.results.run = selected_run;
            return;
        }
        if report.cancelled {
            line(
                ui,
                "Cancelled. Completed files were kept. Review again to recreate missing batch outputs.",
                t.warning,
            );
        } else if !report.errors.is_empty() {
            if ui
                .link("Some batch outputs were not created. View details…")
                .clicked()
            {
                event = Some(Event::Details(format!(
                    "{}\n\nCheck space and permissions, then return to Review and create a new set.",
                    report.errors.join("\n")
                )));
            }
        } else {
            line(ui, report.root.display().to_string(), t.sub);
        }
        let mut rows = Vec::new();
        if let Some(zip) = &report.archive {
            rows.push(Row::Batch("ZIP", zip));
        }
        if let Some(csv) = &report.spreadsheet {
            rows.push(Row::Batch("CSV", csv));
        }
        rows.extend(report.items.iter().map(Row::Input));
        ui.columns(2, |cols| {
            pane(&mut cols[0], t, |ui| self.results.rows(ui, t, &rows));
            pane(&mut cols[1], t, |ui| {
                if let Some(row) = rows.get(self.results.selected) {
                    self.results.detail(ui, t, report, row, &mut event);
                }
            });
        });
        match event {
            Some(Event::Reveal(path)) => self.reveal(&path),
            Some(Event::Queue(paths)) => self.prompt = Some(Prompt::Queue(paths)),
            Some(Event::Retry(paths)) => {
                self.request(&ctx, Change::Retry(report.recipe.clone(), paths))
            }
            Some(Event::Open(tool, files)) => match Request::prepare(tool, files) {
                Ok(request) => self.prompt = Some(Prompt::Handoff(request)),
                Err(e) => self.error(format!("{e:#}")),
            },
            Some(Event::Details(text)) => self.error(text),
            None => {}
        }
    }
}
