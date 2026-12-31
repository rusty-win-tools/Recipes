use anyhow::{Context, Result, ensure};
use rusty_recipes_engine::{
    handoff::Request,
    recipe::Tool,
    run::{Artifact, Report, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    Selected,
    Copies,
    Contents,
}

fn artifacts(report: &Report) -> impl Iterator<Item = &Artifact> {
    report.archive.iter().chain(report.collected())
}

pub fn artifact(report: &Report, index: usize) -> Result<&Artifact> {
    artifacts(report)
        .nth(index)
        .context("Select a saved output from this run.")
}

pub fn handoff(report: &Report, tool: Tool, scope: Scope, indices: Vec<usize>) -> Result<Request> {
    let files = match scope {
        Scope::Selected => {
            ensure!(
                !indices.is_empty() && indices.len() <= artifacts(report).count(),
                "Choose saved files from this run."
            );
            let mut seen = HashSet::new();
            indices
                .into_iter()
                .map(|i| {
                    ensure!(seen.insert(i), "Select each output only once.");
                    Ok(artifact(report, i)?.clone())
                })
                .collect::<Result<Vec<_>>>()?
        }
        Scope::Copies => report.copies().cloned().collect(),
        Scope::Contents => report.collected().cloned().collect(),
    };
    for file in &files {
        file.open()?;
    }
    Request::prepare(tool, files)
}

pub fn summary(report: &Report, id: u64) -> Value {
    let rows: Vec<_> = report.items.iter().enumerate().map(|(index, item)| {
        let problem = match &item.state {
            State::Failed(reason) => Some(reason),
            _ => None
        };
        json!({"index":index,"source":item.source,"status":item.state.label(),"error":problem,
            "retry":item.state.retry(),"files":item.files.iter().map(|f| &f.path).collect::<Vec<_>>()})
    }).collect();
    let files: Vec<_> = artifacts(report)
        .enumerate()
        .map(|(index, file)| json!({"path":file.path,"bytes":file.bytes,"index":index}))
        .collect();
    json!({"running":false,"id":id,"root":report.root,"recipe":report.recipe,
        "tool":report.recipe.handoff(),"saved":report.saved(),"cancelled":report.cancelled,
        "rows":rows,"files":files,"errors":report.errors,"retry":report.retry(),
        "zip":report.archive.as_ref().map(|file|&file.path),
        "csv":report.spreadsheet.as_ref().map(|file|&file.path)})
}
