use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_STEPS: usize = 16;
pub const TOKENS: [&str; 7] = [
    "{stem}",
    "{index}",
    "{modified}",
    "{date}",
    "{month}",
    "{number}",
    "{vendor}",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub version: u8,
    pub name: String,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Resize { width: u32, height: u32 },
    Adjust { effect: Effect },
    Convert { format: Format, quality: u8 },
    Extract { dates: DateOrder },
    Rename { pattern: String },
    Organize { by: Group },
    Spreadsheet { name: String, excerpt: bool },
    Compress { name: String, level: u8 },
    Handoff { tool: Tool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    RotateLeft,
    RotateRight,
    Flip,
    Grayscale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    WebP,
    #[serde(rename = "JPEG")]
    Jpeg,
    #[serde(rename = "PNG")]
    Png,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DateOrder {
    MonthFirst,
    DayFirst,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Group {
    InvoiceMonth,
    ModifiedMonth,
    FileType,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    Relay,
    ImageConverter,
    FileCompressor,
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Relay, Self::ImageConverter, Self::FileCompressor];

    pub fn name(self) -> &'static str {
        match self {
            Self::Relay => "Rusty Relay",
            Self::ImageConverter => "Rusty Image Converter",
            Self::FileCompressor => "Rusty File Compressor",
        }
    }
}

impl Step {
    pub fn choices() -> [Self; 9] {
        [
            Self::Resize {
                width: 1920,
                height: 1920,
            },
            Self::Adjust {
                effect: Effect::RotateRight,
            },
            Self::Convert {
                format: Format::WebP,
                quality: 88,
            },
            Self::Extract {
                dates: DateOrder::MonthFirst,
            },
            Self::Rename {
                pattern: "{index} - {stem}".into(),
            },
            Self::Organize {
                by: Group::ModifiedMonth,
            },
            Self::Spreadsheet {
                name: "Register".into(),
                excerpt: false,
            },
            Self::Compress {
                name: "Bundle".into(),
                level: 6,
            },
            Self::Handoff { tool: Tool::Relay },
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Resize { .. } => "Resize",
            Self::Adjust { .. } => "Adjust image",
            Self::Convert { .. } => "Convert image",
            Self::Extract { .. } => "Extract text",
            Self::Rename { .. } => "Rename",
            Self::Organize { .. } => "Organize",
            Self::Spreadsheet { .. } => "Export spreadsheet",
            Self::Compress { .. } => "Compress",
            Self::Handoff { .. } => "Open with Rusty",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::Resize { width, height } => format!("Fit within {width} × {height} px"),
            Self::Adjust { effect } => match effect {
                Effect::RotateLeft => "Rotate 90° left",
                Effect::RotateRight => "Rotate 90° right",
                Effect::Flip => "Mirror horizontally",
                Effect::Grayscale => "Grayscale",
            }
            .into(),
            Self::Convert { format, quality } => match format {
                Format::Jpeg => format!("JPEG · quality {quality}"),
                Format::WebP => "WebP · lossless".into(),
                Format::Png => "PNG · lossless".into(),
            },
            Self::Extract { dates } => match dates {
                DateOrder::MonthFirst => "Text + fields · MM/DD/YYYY",
                DateOrder::DayFirst => "Text + fields · DD/MM/YYYY",
            }
            .into(),
            Self::Rename { pattern } => pattern.clone(),
            Self::Organize { by } => match by {
                Group::InvoiceMonth => "Invoice month",
                Group::ModifiedMonth => "Modified month · UTC",
                Group::FileType => "File extension",
            }
            .into(),
            Self::Spreadsheet { name, .. } => format!("{name}.csv"),
            Self::Compress { name, level } => format!("{name}.zip · level {level}"),
            Self::Handoff { tool } => format!("{} · ask first", tool.name()),
        }
    }

    pub fn image_operation(&self) -> bool {
        matches!(
            self,
            Self::Resize { .. } | Self::Adjust { .. } | Self::Convert { .. }
        )
    }

    pub fn phase(&self) -> u8 {
        match self {
            Self::Spreadsheet { .. } => 1,
            Self::Compress { .. } => 2,
            Self::Handoff { .. } => 3,
            _ => 0,
        }
    }
}

impl Recipe {
    pub fn empty() -> Self {
        Self {
            version: 1,
            name: "My recipe".into(),
            steps: Vec::new(),
        }
    }

    pub fn photos() -> Self {
        Self {
            name: "Photos for Relay".into(),
            steps: vec![
                Step::Resize {
                    width: 1920,
                    height: 1920,
                },
                Step::Convert {
                    format: Format::WebP,
                    quality: 88,
                },
                Step::Compress {
                    name: "Photos".into(),
                    level: 6,
                },
                Step::Handoff { tool: Tool::Relay },
            ],
            ..Self::empty()
        }
    }

    pub fn invoices() -> Self {
        Self {
            name: "Monthly invoices".into(),
            steps: vec![
                Step::Extract {
                    dates: DateOrder::MonthFirst,
                },
                Step::Rename {
                    pattern: "{date} - {vendor} - {number}".into(),
                },
                Step::Organize {
                    by: Group::InvoiceMonth,
                },
                Step::Spreadsheet {
                    name: "Invoices".into(),
                    excerpt: false,
                },
            ],
            ..Self::empty()
        }
    }

    pub fn archive() -> Self {
        Self {
            name: "Monthly backup".into(),
            steps: vec![
                Step::Organize {
                    by: Group::ModifiedMonth,
                },
                Step::Spreadsheet {
                    name: "Contents".into(),
                    excerpt: false,
                },
                Step::Compress {
                    name: "Archive".into(),
                    level: 7,
                },
            ],
            ..Self::empty()
        }
    }

    pub fn add(&mut self, step: Step) -> usize {
        let index = self
            .steps
            .iter()
            .position(|s| {
                s.phase() > step.phase()
                    || matches!(step, Step::Extract { .. })
                        && matches!(s, Step::Rename { .. } | Step::Organize { .. })
            })
            .unwrap_or(self.steps.len());
        self.steps.insert(index, step);
        index
    }

    pub fn accepts(&self, step: &Step) -> bool {
        matches!(step, Step::Adjust { .. }) || !self.steps.iter().any(|s| s.label() == step.label())
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "Unsupported recipe version. Use version 1."
        );
        check_component(&self.name).context("Choose a valid recipe name")?;
        ensure!(
            (1..=MAX_STEPS).contains(&self.steps.len()),
            "Add 1–{MAX_STEPS} steps."
        );
        let mut seen = HashSet::new();
        let mut phase = 0;
        let mut extracted = false;
        for (i, step) in self.steps.iter().enumerate() {
            let n = i + 1;
            ensure!(
                matches!(step, Step::Adjust { .. }) || seen.insert(step.label()),
                "Step {n}: use {} only once.",
                step.label()
            );
            ensure!(
                step.phase() >= phase,
                "Step {n}: put file steps first, then CSV, ZIP and the Rusty handoff."
            );
            phase = step.phase();
            match step {
                Step::Resize { width, height } => ensure!(
                    (1..=8192).contains(width) && (1..=8192).contains(height),
                    "Step {n}: set each edge to 1–8,192 pixels."
                ),
                Step::Convert { quality, .. } => ensure!(
                    (1..=100).contains(quality),
                    "Step {n}: use JPEG quality 1–100."
                ),
                Step::Extract { .. } => extracted = true,
                Step::Rename { pattern } => {
                    check_component(pattern).context("Check the rename pattern")?;
                    expand(pattern, |key| {
                        let position = TOKENS
                            .iter()
                            .position(|&t| t == key)
                            .with_context(|| format!("Step {n}: unknown field {key}."))?;
                        ensure!(
                            position < 3 || extracted,
                            "Step {n}: add Extract text before using {key}."
                        );
                        Ok(String::new())
                    })?;
                }
                Step::Organize {
                    by: Group::InvoiceMonth,
                } => ensure!(
                    extracted,
                    "Step {n}: add Extract text before organizing by invoice month."
                ),
                Step::Compress { name, level } => {
                    check_component(name).context("Check the ZIP name")?;
                    ensure!((1..=9).contains(level), "Step {n}: use ZIP level 1–9.");
                }
                Step::Spreadsheet { name, excerpt } => {
                    check_component(name).context("Check the CSV name")?;
                    ensure!(
                        !excerpt || extracted,
                        "Step {n}: add Extract text to include a text excerpt."
                    );
                }
                Step::Handoff { .. } => ensure!(i > 0, "Add a processing step before the handoff."),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn handoff(&self) -> Option<Tool> {
        match self.steps.last()? {
            Step::Handoff { tool } => Some(*tool),
            _ => None,
        }
    }

    pub fn csv(&self) -> Option<(String, bool)> {
        self.steps.iter().find_map(|step| match step {
            Step::Spreadsheet { name, excerpt } => Some((format!("{name}.csv"), *excerpt)),
            _ => None,
        })
    }

    pub fn zip(&self) -> Option<(String, u8)> {
        self.steps.iter().find_map(|step| match step {
            Step::Compress { name, level } => Some((format!("{name}.zip"), *level)),
            _ => None,
        })
    }

    pub fn folder(&self) -> String {
        format!("Recipes - {}", self.name)
    }
}

// Read only the original template, never reinterpret braces from OCR or file names.
pub fn expand(mut template: &str, field: impl Fn(&str) -> Result<String>) -> Result<String> {
    let mut output = String::new();
    while let Some(i) = template.find(['{', '}']) {
        output.push_str(&template[..i]);
        template = &template[i..];
        if template.starts_with('}') {
            bail!("Remove the unmatched closing brace in Rename.");
        }
        let end = template
            .find('}')
            .context("Close the field with } in Rename.")?;
        output.push_str(&field(&template[..=end])?);
        template = &template[end + 1..];
    }
    output.push_str(template);
    Ok(output)
}

fn forbidden(c: char) -> bool {
    c.is_control()
        || r#"<>:"/\|?*"#.contains(c)
        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn reserved(value: &str) -> bool {
    let base = value
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        base.as_str(),
        "AUX" | "PRN" | "CON" | "NUL" | "CONIN$" | "CONOUT$"
    ) || base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
}

fn check_component(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty() && value.trim() == value && value.chars().count() <= 80,
        "Use 1–80 characters without leading or trailing spaces."
    );
    ensure!(
        !value.chars().any(forbidden) && !value.ends_with('.') && !reserved(value),
        "Use a Windows file name, not a path or a reserved name."
    );
    Ok(())
}

pub fn safe_stem(value: &str) -> String {
    let mut stem = String::new();
    let mut units = 0;
    for c in value.trim().chars() {
        units += c.len_utf16();
        if units > 140 {
            break;
        }
        stem.push(if forbidden(c) { '_' } else { c });
    }
    let stem = stem.trim_end_matches(['.', ' ']);
    if stem.is_empty() {
        "Item".into()
    } else if reserved(stem) {
        format!("_{stem}")
    } else {
        stem.into()
    }
}
