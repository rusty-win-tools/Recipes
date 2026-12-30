use crate::{
    documents,
    engine::{self, Work},
    recipe::{self, DateOrder, Effect, Format, Recipe, Step, Tool},
    run::{self, State},
    storage::{self, Library},
};
use image::{ImageFormat, Rgba, RgbaImage};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tempfile::TempDir;
use zip::ZipArchive;

fn sandbox() -> TempDir {
    tempfile::Builder::new()
        .prefix(".recipes-test-")
        .tempdir_in(std::path::absolute("src").unwrap())
        .unwrap()
}

fn write(dir: &Path, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, data).unwrap();
    path
}

fn work() -> Work<'static> {
    static STOP: AtomicBool = AtomicBool::new(false);
    Work::new(&STOP, &|_| {})
}

fn invoice() -> &'static str {
    "Vendor: North / West\nInvoice # NW-321\nDue date 4/15/2026\nInvoice date: 03/07/2026\nSubtotal 25.00\nGrand total: $29.50\n"
}

#[test]
fn native_pdf_scan_recognizes_a_generated_page_or_reports_missing_ocr() {
    use std::fmt::Write as _;
    let text = "BT /F1 27 Tf 60 690 Td (INVOICE 12345) Tj 0 -60 Td (Date 2026-11-26) Tj 0 -60 Td (Total 479.25) Tj ET\n";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".into(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        format!("<< /Length {} >>\nstream\n{text}endstream", text.len()),
    ];
    let mut pdf = "%PDF-1.4\n".to_string();
    let mut table = "xref\n0 6\n0000000000 65535 f \n".to_string();
    for (i, object) in objects.iter().enumerate() {
        writeln!(table, "{:010} 00000 n ", pdf.len()).unwrap();
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", i + 1).unwrap();
    }
    let offset = pdf.len();
    writeln!(
        pdf,
        "{table}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF"
    )
    .unwrap();
    match documents::extract("pdf", pdf.as_bytes(), None, &work()) {
        Ok(read) => {
            assert!(
                read.chars().filter(char::is_ascii_digit).count() >= 6,
                "{read}"
            );
            eprintln!("Recognized synthetic invoice using Windows PDF and OCR.");
        }
        Err(error) => {
            assert!(
                error.to_string().contains("Install an OCR language"),
                "{error:#}"
            );
            eprintln!("OCR unavailable: verified the actionable language-pack error.");
        }
    }
}

#[test]
fn relay_recipe_previews_then_writes_unique_resized_webp_copies_and_a_real_zip() {
    let root = sandbox();
    let dir = root.path();
    let a = dir.join("Lake.png");
    let b = dir.join("lake.bmp");
    let image = RgbaImage::from_fn(120, 60, |x, y| Rgba([x as u8, y as u8, 120, 255]));
    image.save(&a).unwrap();
    image.save(&b).unwrap();
    let original = fs::read(&a).unwrap();
    let mut recipe = Recipe::photos();
    recipe.steps[0] = Step::Resize {
        width: 40,
        height: 40,
    };
    let old = dir.join(recipe.folder());
    fs::create_dir(&old).unwrap();
    let marker = write(&old, "Lake.webp", "keep");
    let mut plan = engine::preview(recipe, vec![a.clone(), b], &work()).unwrap();
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
    assert_eq!(plan.count(), 2);
    assert_eq!(plan.recipe.handoff(), Some(Tool::Relay));
    assert!(plan.items[1].ready.as_ref().unwrap().collision);
    plan.items[0].include = false;
    plan.assign().unwrap();
    assert_eq!(
        plan.items[1].ready.as_ref().unwrap().relative,
        Path::new("lake.webp")
    );
    plan.items[0].include = true;
    plan.assign().unwrap();
    let report = run::execute(&plan, dir, &work()).unwrap();
    assert_eq!(report.saved(), 2);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.root, dir.join("Recipes - Photos for Relay (2)"));
    let mut zip = ZipArchive::new(File::open(&report.archive.unwrap().path).unwrap()).unwrap();
    assert_eq!(zip.len(), 2);
    for name in ["Lake.webp", "lake (2).webp"] {
        let bytes = fs::read(report.root.join(name)).unwrap();
        assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::WebP);
        let pixels = image::load_from_memory(&bytes).unwrap();
        assert_eq!((pixels.width(), pixels.height()), (40, 20));
        let mut zipped = Vec::new();
        let mut member = zip.by_name(name).unwrap();
        assert_eq!(member.compression(), zip::CompressionMethod::Deflated);
        member.read_to_end(&mut zipped).unwrap();
        assert_eq!(zipped, bytes);
    }
    assert_eq!(fs::read(a).unwrap(), original);
    assert_eq!(fs::read(marker).unwrap(), b"keep");
}

#[test]
fn invoices_extract_utf8_and_utf16_correct_fields_and_export_safe_csv() {
    let root = sandbox();
    let dir = root.path();
    let a = write(dir, "supplier.txt", invoice());
    let utf16: Vec<u8> = "\u{feff}Vendor: =1+2\nInvoice #52\nDate: 2026-01-08\nTotal: 42.50"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let b = write(dir, "second.txt", &utf16);
    let mut plan =
        engine::preview(Recipe::invoices(), vec![a.clone(), b.clone()], &work()).unwrap();
    let first = plan.items[0].ready.as_mut().unwrap();
    assert_eq!(
        first.relative,
        Path::new(r"2026-03\2026-03-07 - North _ West - NW-321.txt")
    );
    let fields = &mut first.reading.as_mut().unwrap().fields;
    assert_eq!(fields.total, "$29.50");
    fields.vendor = "ACME, \"West\" {index}".into();
    fields.date = "2026-02-29".into();
    assert!(run::execute(&plan, dir, &work()).is_err());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    plan.items[0]
        .ready
        .as_mut()
        .unwrap()
        .reading
        .as_mut()
        .unwrap()
        .fields
        .date = "2026-02-26".into();
    plan.assign().unwrap();
    let csv_preview = plan.spreadsheet(|_| true);
    let report = run::execute(&plan, dir, &work()).unwrap();
    assert_eq!(report.saved(), 2);
    let copy = report
        .root
        .join(r"2026-02\2026-02-26 - ACME, _West_ {index} - NW-321.txt");
    assert_eq!(fs::read_to_string(copy).unwrap(), invoice());
    assert_eq!(
        fs::read_to_string(&report.items[0].files[1].path).unwrap(),
        invoice()
    );
    assert!(
        fs::read_to_string(&report.items[1].files[1].path)
            .unwrap()
            .starts_with("Vendor: =1+2")
    );
    let csv = fs::read_to_string(report.spreadsheet.unwrap().path).unwrap();
    assert_eq!(csv_preview, csv);
    assert!(csv.contains("\"ACME, \"\"West\"\" {index}\""));
    assert!(csv.contains("\"'=1+2\""));
    assert!(csv.contains("2026-02-26"));
    assert_eq!(fs::read(a).unwrap(), invoice().as_bytes());
    assert_eq!(fs::read(b).unwrap(), utf16);
}

#[test]
fn bad_inputs_and_changed_files_are_isolated_and_only_successes_enter_the_aggregates() {
    let root = sandbox();
    let dir = root.path();
    let a = write(dir, "a.txt", invoice());
    let b = write(dir, "b.txt", "old content");
    let c = write(dir, "bad.txt", [0xfe, 0xf0, 0x00]);
    let d = write(dir, "broken.png", b"x");
    let e = dir.join("missing.pdf");
    let mut recipe = Recipe::invoices();
    recipe.add(Step::Compress {
        name: "Accounts".into(),
        level: 6,
    });
    let plan = engine::preview(recipe, vec![a, b.clone(), c, d, e], &work()).unwrap();
    assert_eq!(plan.count(), 2);
    let modified = fs::metadata(&b).unwrap().modified().unwrap();
    fs::write(&b, "new content").unwrap();
    File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let report = run::execute(&plan, dir, &work()).unwrap();
    assert_eq!(report.saved(), 1);
    assert_eq!(report.retry().len(), 4);
    assert!(matches!(&report.items[1].state, State::Failed(e) if e.contains("changed")));
    let csv = fs::read_to_string(report.spreadsheet.unwrap().path).unwrap();
    assert_eq!(csv.lines().count(), 2);
    assert!(csv.contains("a.txt"));
    let zip = ZipArchive::new(File::open(report.archive.unwrap().path).unwrap()).unwrap();
    assert_eq!(zip.len(), 3);
    assert!(zip.file_names().any(|n| n.unwrap().starts_with("2026-03/")));
    assert_eq!(fs::read(b).unwrap(), b"new content");
}

#[test]
fn cancellation_keeps_only_completed_items_and_removes_unpublished_zip() {
    let root = sandbox();
    let dir = root.path();
    let files = vec![write(dir, "one.txt", "one"), write(dir, "two.txt", "two")];
    let stop = AtomicBool::new(true);
    let notify = |p: engine::Progress| {
        if p.done == 1 {
            stop.store(true, Ordering::Relaxed);
        }
    };
    let controlled = Work::new(&stop, &notify);
    assert!(engine::preview(Recipe::archive(), files.clone(), &controlled).is_err());
    let plan = engine::preview(Recipe::archive(), files, &work()).unwrap();
    assert!(run::execute(&plan, dir, &controlled).is_err());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    stop.store(false, Ordering::Relaxed);
    let report = run::execute(&plan, dir, &controlled).unwrap();
    assert!(report.cancelled);
    assert_eq!(report.saved(), 1);
    assert_eq!(report.items[1].state, State::Cancelled);
    assert!(report.archive.is_none() && report.spreadsheet.is_none());
    assert_eq!(fs::read(&report.items[0].files[0].path).unwrap(), b"one");
    stop.store(false, Ordering::Relaxed);
    let cancel_zip = |p: engine::Progress| {
        if p.stage.starts_with("Packing") {
            stop.store(true, Ordering::Relaxed);
        }
    };
    let report = run::execute(&plan, dir, &Work::new(&stop, &cancel_zip)).unwrap();
    assert!(report.cancelled && report.archive.is_none() && report.spreadsheet.is_some());
    assert_eq!(report.saved(), 2);
    assert_eq!(fs::read_dir(&report.root).unwrap().count(), 2);
}

#[test]
fn saved_library_keeps_edits_imports_and_protects_external_changes() {
    let root = sandbox();
    let dir = root.path();
    let mut library = Library::load(dir).unwrap();
    let mut recipe = Recipe::invoices();
    library.save(&recipe, None).unwrap();
    assert!(library.save(&recipe, None).is_err());
    let original = recipe.name.clone();
    recipe.name = "Custom report".into();
    library.save(&recipe, Some(&original)).unwrap();
    let mut reopened = Library::load(dir).unwrap();
    assert_eq!(reopened.recipes, vec![recipe.clone()]);
    let path = dir.join("custom.recipe.json");
    storage::export(&recipe, &path).unwrap();
    assert!(storage::export(&Recipe::photos(), &path).is_err());
    assert_eq!(storage::import(&path).unwrap(), recipe);
    reopened.remove(&recipe.name).unwrap();
    assert!(Library::load(dir).unwrap().recipes.is_empty());
    fs::write(dir.join("library.json"), b"unreadable").unwrap();
    assert!(reopened.save(&recipe, None).is_err());
    assert!(Library::load(dir).is_err());
    assert_eq!(fs::read(dir.join("library.json")).unwrap(), b"unreadable");
}

#[test]
fn imports_reject_untrusted_commands_paths_fields_ranges_and_invalid_order() {
    let root = sandbox();
    for json in [
        r#"{"version":1,"name":"x","steps":[{"step":"command","command":"not-a-tool"}]}"#,
        r#"{"version":1,"name":"x","steps":[{"step":"compress","name":"x","level":1},{"step":"handoff","tool":"Relay","exe":"other"}]}"#,
        r#"{"version":1,"name":"x","steps":[{"step":"compress","name":"..\\sub","level":6}]}"#,
        r#"{"version":1,"name":"x","steps":[{"step":"rename","pattern":"{date}"}]}"#,
        r#"{"version":1,"name":"x","steps":[{"step":"rename","pattern":"{unknown}"}]}"#,
        r#"{"version":1,"name":"x","steps":[{"step":"resize","width":0,"height":400}]}"#,
        r#"{"version":1,"name":"x","steps":[{"step":"compress","name":"a","level":6},{"step":"rename","pattern":"b"}]}"#,
        r#"{"version":2,"name":"x","steps":[{"step":"rename","pattern":"y"}]}"#,
        r#"{"version":1,"name":"x","steps":[{"step":"rename","pattern":"y"}],"inputs":["file"]}"#,
    ] {
        let path = write(root.path(), "bad.json", json);
        assert!(storage::import(&path).is_err(), "Accepted {json}");
    }
    let path = write(root.path(), "large.json", vec![b' '; 65537]);
    assert!(storage::import(&path).is_err());
}

#[test]
fn changing_the_order_changes_the_actual_photo_and_jpeg_has_a_white_matte() {
    let root = sandbox();
    let a = root.path().join("test.png");
    RgbaImage::from_pixel(64, 32, Rgba([0, 0, 0, 0]))
        .save(&a)
        .unwrap();
    let mut recipe = Recipe::empty();
    recipe.add(Step::Adjust {
        effect: Effect::RotateLeft,
    });
    recipe.add(Step::Resize {
        width: 32,
        height: 64,
    });
    recipe.add(Step::Convert {
        format: Format::Jpeg,
        quality: 90,
    });
    for expected in [(32, 64), (16, 32)] {
        let plan = engine::preview(recipe.clone(), vec![a.clone()], &work()).unwrap();
        let previews = plan.items[0]
            .ready
            .as_ref()
            .unwrap()
            .photos
            .as_ref()
            .unwrap();
        assert_eq!(previews[0].pixels.get_pixel(0, 0)[3], 0);
        assert!(previews[1].pixels.get_pixel(0, 0)[0] > 250);
        let report = run::execute(&plan, root.path(), &work()).unwrap();
        let image = image::open(&report.items[0].files[0].path)
            .unwrap()
            .into_rgb8();
        assert_eq!(image.dimensions(), expected);
        assert!(image.get_pixel(0, 0)[0] > 250);
        recipe.steps.swap(0, 1);
    }
}

#[test]
fn date_selection_and_filename_rules_handle_localized_and_hostile_text() {
    for (value, order, expected) in [
        ("11/04/2024", DateOrder::DayFirst, "2024-04-11"),
        ("11/04/2024", DateOrder::MonthFirst, "2024-11-04"),
        ("17 September 2025", DateOrder::MonthFirst, "2025-09-17"),
        ("March 1, 2025", DateOrder::MonthFirst, "2025-03-01"),
        ("2024-02-30", DateOrder::MonthFirst, ""),
    ] {
        assert_eq!(documents::parse(value, order).date, expected);
    }
    assert_eq!(recipe::safe_stem("CON.txt"), "_CON.txt");
    assert_eq!(recipe::safe_stem("COM¹"), "_COM¹");
    assert_eq!(recipe::safe_stem(".."), "Item");
    assert_eq!(recipe::safe_stem(r"C:\a/b:c?. "), "C__a_b_c_");
}

#[test]
fn folder_selection_is_shallow_deduplicated_and_cannot_overwrite_a_new_collision() {
    let root = sandbox();
    let dir = root.path();
    let a = write(dir, "Contents.csv", "a");
    fs::create_dir(dir.join("skip")).unwrap();
    write(&dir.join("skip"), "child.txt", "ignored");
    let selection = storage::collect(vec![a], vec![dir.into()], &work()).unwrap();
    assert_eq!((selection.paths.len(), selection.skipped), (1, 2));
    let mut recipe = Recipe::archive();
    recipe.steps.remove(0);
    let plan = engine::preview(recipe, selection.paths, &work()).unwrap();
    assert_eq!(
        plan.items[0].ready.as_ref().unwrap().relative,
        Path::new("Contents (2).csv")
    );
    let reserve = |p: engine::Progress| {
        if p.stage == "Saving new copy" {
            write(&dir.join(plan.recipe.folder()), "Contents (2).csv", "keep");
        }
    };
    let report = run::execute(&plan, dir, &Work::new(&AtomicBool::new(false), &reserve)).unwrap();
    assert_eq!(report.saved(), 0);
    assert_eq!(report.retry().len(), 1);
    assert_eq!(
        fs::read(report.root.join("Contents (2).csv")).unwrap(),
        b"keep"
    );
    assert_eq!(fs::read_dir(&report.root).unwrap().count(), 1);
}
