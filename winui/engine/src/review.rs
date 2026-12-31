use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use rusty_recipes_engine::{
    documents::{Fields, valid_date},
    engine::Plan,
    photo::Thumbnail,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Deserialize)]
pub struct Correction {
    vendor: String,
    number: String,
    date: String,
    total: String,
}

impl Correction {
    pub fn apply(self, plan: &mut Plan, index: usize) -> Result<()> {
        ensure!(
            valid_date(&self.date),
            "Enter a real date as YYYY-MM-DD, or leave it blank."
        );
        for value in [&self.vendor, &self.number, &self.total] {
            ensure!(
                value.chars().count() <= 96 && !value.chars().any(char::is_control),
                "Use a single line of up to 96 characters per field."
            );
        }
        let reading = plan
            .items
            .get_mut(index)
            .and_then(|item| item.ready.as_mut().ok())
            .and_then(|entry| entry.reading.as_mut())
            .context("Select an input with extracted text.")?;
        reading.fields = Fields {
            vendor: self.vendor,
            number: self.number,
            date: self.date,
            total: self.total,
        };
        Ok(())
    }
}

pub fn summary(plan: &Plan, revision: u64) -> Value {
    let mut bytes = 0;
    let mut sidecars = 0;
    let rows: Vec<_> = plan.items.iter().enumerate().map(|(index, item)| {
        match &item.ready {
            Ok(entry) => {
                if item.include {
                    bytes += entry.output_bytes;
                    if entry.sidecar.is_some() { sidecars += 1; }
                }
                json!({"index":index,"source":item.source,"include":item.include,"error":null,
                    "copy":entry.relative,"sidecar":entry.sidecar,"collision":entry.collision,
                    "before":entry.input_bytes,"after":entry.output_bytes,"reading":entry.reading.is_some(),
                    "photos":entry.photos.is_some()})
            }
            Err(error) => json!({"index":index,"source":item.source,"include":false,"error":error}),
        }
    }).collect();
    json!({"running":false,"revision":revision,"rows":rows,"count":plan.count(),"bytes":bytes,
        "sidecars":sidecars,"csv":plan.recipe.csv().map(|(name,_)| name),
        "tool":plan.recipe.handoff().map(|tool| tool.name()),
        "errors":plan.items.iter().filter(|item|item.ready.is_err()).count(),
        "zip":plan.recipe.zip().map(|(name,_)| name),"folder":plan.recipe.folder(),
        "problem":plan.validate().err().map(|e|format!("{e:#}"))})
}

pub fn destinations(plan: &Plan, folder: &Path) -> Value {
    let mut files = Vec::new();
    for item in plan.items.iter().filter(|item| item.include) {
        if let Ok(entry) = &item.ready {
            files.push(
                json!({"kind":"Copy","path":folder.join(&entry.relative),"source":item.source}),
            );
            if let Some(sidecar) = &entry.sidecar {
                files.push(json!({"kind":"Extracted text","path":folder.join(sidecar),"source":item.source}));
            }
        }
    }
    if let Some((csv, _)) = plan.recipe.csv() {
        files.push(json!({"kind":"CSV","path":folder.join(csv),"source":null}));
    }
    if let Some((zip, _)) = plan.recipe.zip() {
        files.push(json!({"kind":"Unencrypted ZIP","path":folder.join(zip),"source":null}));
    }
    json!({"folder":folder,"count":plan.count(),"files":files})
}

fn thumbnail(image: &Thumbnail) -> Result<Value> {
    let pixels = &image.pixels;
    let mut buffer = Vec::new();
    PngEncoder::new(&mut buffer).write_image(
        pixels,
        pixels.width(),
        pixels.height(),
        ExtendedColorType::Rgba8,
    )?;
    Ok(json!({"width":image.width,"height":image.height,"png":STANDARD.encode(buffer)}))
}

pub fn inspect(plan: &Plan, index: usize) -> Result<Value> {
    let entry = plan
        .items
        .get(index)
        .and_then(|item| item.ready.as_ref().ok())
        .context("Choose a ready file.")?;
    let photos = entry
        .photos
        .as_ref()
        .map(|pair| pair.iter().map(thumbnail).collect::<Result<Vec<_>>>())
        .transpose()?;
    let reading = entry.reading.as_ref().map(|reading| {
        let f = &reading.fields;
        json!({"text":reading.text,"vendor":f.vendor,"number":f.number,"date":f.date,"total":f.total})
    });
    Ok(json!({"photos":photos,"reading":reading}))
}
