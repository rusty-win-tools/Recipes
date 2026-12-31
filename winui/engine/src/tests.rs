use super::*;
use image::{Rgba, RgbaImage};
use std::fs;

#[test]
fn reviewed_corrections_change_names_and_csv_not_raw_text() -> Result<()> {
    let dir = tempfile::tempdir_in(std::env::current_dir()?)?;
    let root = dir.path();
    let input = root.join("invoice.txt");
    let original = "Vendor: Original\nInvoice #18\nTotal: $12.34";
    fs::write(&input, original)?;
    let recipe = Recipe::invoices();
    let mut engine = Engine::default();
    engine.handle(&json!({"op":"preview","recipe":recipe,"paths":[input]}))?;
    let preview = engine.finish()?;
    let revision = &preview["revision"];
    let mut correction = json!({"op":"correct","revision":revision,"index":0,
        "fields":{"vendor":"New","date":"2026-02-30","number":"19","total":"=2+3"}});
    assert!(engine.handle(&correction).is_err());
    correction["fields"]["date"] = json!("2026-02-28");
    let edited = engine.handle(&correction)?;
    assert_eq!(
        edited["rows"][0]["copy"],
        r"2026-02\2026-02-28 - New - 19.txt"
    );
    let mut prepare =
        json!({"op":"prepare","revision":revision,"recipe":recipe,"paths":[input],"parent":root});
    assert!(engine.handle(&prepare).is_err());
    prepare["revision"] = edited["revision"].clone();
    let plan = engine.handle(&prepare)?;
    assert_eq!(fs::read_dir(root)?.count(), 1);
    assert_eq!(plan["files"].as_array().unwrap().len(), 3);
    assert_eq!(plan["files"][1]["kind"], "Extracted text");
    assert_eq!(plan["files"][2]["kind"], "CSV");
    let run = json!({"op":"run","token":plan["token"]});
    engine.handle(&run)?;
    let report = engine.finish()?;
    assert_eq!(report["saved"], 1);
    assert!(engine.handle(&run).is_err());
    let text_path = report["rows"][0]["files"][1].as_str().unwrap();
    assert_eq!(fs::read_to_string(text_path)?, original);
    assert_eq!(fs::read_to_string(input)?, original);
    let csv = fs::read_to_string(report["csv"].as_str().unwrap())?;
    assert!(csv.contains("\"'=2+3\""));
    let output = json!({"op":"output","report":report["id"],"index":0});
    let saved = engine.handle(&output)?;
    assert_eq!(saved, report["rows"][0]["files"][0]);
    let from_outcome = json!({"op":"outcomeFile","report":report["id"],"item":0,"file":0});
    assert_eq!(engine.handle(&from_outcome)?, saved);
    assert_eq!(
        engine.handle(&json!({"op":"outcomeFile","report":report["id"],"item":0,"file":1}))?,
        text_path
    );
    let handoff = json!({"op":"handoff","report":report["id"],"tool":"Relay","scope":"selected","indices":[0,0]});
    assert!(engine.handle(&handoff).is_err());
    engine.handle(&json!({"op":"copies","report":report["id"]}))?;
    assert_eq!(engine.finish()?["paths"], json!([saved]));
    fs::write(saved.as_str().unwrap(), "Changed since run")?;
    assert!(engine.handle(&output).is_err());
    assert!(engine.handle(&from_outcome).is_err());
    Ok(())
}

#[test]
fn rejected_or_cancelled_queue_keeps_prior_review_and_creates_nothing() -> Result<()> {
    let dir = tempfile::tempdir_in(std::env::current_dir()?)?;
    let root = dir.path();
    let folder = root.join("files");
    fs::create_dir(&folder)?;
    fs::create_dir(folder.join("subfolder"))?;
    let first = root.join("first.txt");
    let second = folder.join("another.txt");
    fs::write(&first, "one")?;
    fs::write(&second, "two")?;
    let mut engine = Engine::default();
    let paths = json!({"op":"collect","queued":[first],"paths":[folder,first]});
    engine.handle(&paths)?;
    let collected = engine.finish()?;
    assert_eq!(collected["paths"], json!([first, second]));
    assert_eq!(collected["skipped"], 2);
    let recipe = Recipe::archive();
    engine.handle(&json!({"op":"preview","recipe":recipe,"paths":[first]}))?;
    let plan = engine.finish()?;
    let revision = &plan["revision"];
    let review = engine.handle(
        &json!({"op":"prepare","revision":revision,"recipe":recipe,"paths":[first],"parent":root}),
    )?;
    let bad = root.join("renamed.png");
    fs::write(&bad, "not a photo")?;
    engine.handle(
        &json!({"op":"collect","queued":[first],"paths":[second,bad,root.join("missing.txt")]}),
    )?;
    let problem = engine.finish().unwrap_err().to_string();
    assert!(problem.contains("renamed.png") && problem.contains("missing.txt"));
    for invalid in [
        json!([first, bad]),
        json!([folder, "..\\missing.txt"]),
        json!([root.join("missing.txt")]),
        json!([]),
    ] {
        engine.handle(&json!({"op":"collect","queued":[],"paths":invalid}))?;
        assert!(engine.finish().is_err());
    }
    engine.handle(&paths)?;
    engine.handle(&json!({"op":"cancel"}))?;
    assert!(engine.finish().is_err());
    assert!(
        engine
            .handle(&json!({"op":"spreadsheet","revision":revision}))?
            .as_str()
            .unwrap()
            .contains("first.txt")
    );
    assert!(engine.pending.is_some());
    assert!(!std::path::Path::new(review["folder"].as_str().unwrap()).exists());
    Ok(())
}

#[test]
fn numbered_destination_is_reviewed_and_cannot_silently_move_on_retry() -> Result<()> {
    let dir = tempfile::tempdir_in(std::env::current_dir()?)?;
    let root = dir.path();
    let source = root.join("source.txt");
    fs::write(&source, "Original")?;
    let recipe = Recipe::archive();
    fs::create_dir(root.join(recipe.folder()))?;
    let mut engine = Engine::default();
    engine.handle(&json!({"op":"preview","recipe":recipe,"paths":[source]}))?;
    let revision = engine.finish()?["revision"].clone();
    let review = engine.handle(
        &json!({"op":"prepare","revision":revision,"recipe":recipe,"paths":[source],"parent":root}),
    )?;
    let folder = root.join(format!("{} (2)", recipe.folder()));
    assert_eq!(review["folder"], json!(folder));
    assert!(!folder.exists());
    fs::create_dir(&folder)?;
    engine.handle(&json!({"op":"run","token":review["token"]}))?;
    assert!(engine.finish().is_err());
    let stop = AtomicBool::new(false);
    let work = Work::new(&stop, &|_| {});
    let plan = engine.plan(revision.as_u64().unwrap())?;
    assert!(storage::execute_reviewed(plan, root, folder.clone(), &work).is_err());
    assert_eq!(fs::read_dir(&folder)?.count(), 0);
    assert_eq!(fs::read_dir(root)?.count(), 3);
    let review = engine.handle(
        &json!({"op":"prepare","revision":revision,"recipe":recipe,"paths":[source],"parent":root}),
    )?;
    engine.handle(&json!({"op":"run","token":review["token"]}))?;
    let report = engine.finish()?;
    assert_eq!(report["root"], review["folder"]);
    assert_eq!(report["saved"], 1);
    Ok(())
}

#[test]
fn recipe_import_is_bounded_and_export_never_overwrites() -> Result<()> {
    let dir = tempfile::tempdir_in(std::env::current_dir()?)?;
    let root = dir.path();
    let mut engine = Engine::default();
    let recipe = Recipe::archive();
    let export = json!({"op":"export","recipe":recipe,"parent":root,"name":"Daily.recipe"});
    let saved = engine.handle(&export)?;
    assert!(engine.handle(&export).is_err());
    assert_eq!(
        engine.handle(&json!({"op":"import","path":saved}))?,
        json!(recipe)
    );
    assert!(
        engine
            .handle(&json!({"op":"export","recipe":recipe,"parent":root,"name":"..\\outside"}))
            .is_err()
    );
    let too_large = root.join("large.json");
    fs::write(&too_large, vec![b' '; 65537])?;
    assert!(
        engine
            .handle(&json!({"op":"import","path":too_large}))
            .is_err()
    );
    Ok(())
}

#[test]
fn changed_order_or_exclusion_invalidates_write_and_modified_input_is_skipped() -> Result<()> {
    let dir = tempfile::tempdir_in(std::env::current_dir()?)?;
    let root = dir.path();
    let first = root.join("a.txt");
    let second = root.join("b.txt");
    fs::write(&first, "first")?;
    fs::write(&second, "second")?;
    let recipe = Recipe::archive();
    let mut engine = Engine::default();
    engine.handle(&json!({"op":"preview","recipe":recipe,"paths":[first,second]}))?;
    let preview = engine.finish()?;
    let revision = &preview["revision"];
    let mut prepare = json!({"op":"prepare","revision":revision,"recipe":recipe,"paths":[second,first],"parent":root});
    assert!(engine.handle(&prepare).is_err());
    prepare["paths"] = json!([first, second]);
    let old = engine.handle(&prepare)?;
    let updated =
        engine.handle(&json!({"op":"include","revision":revision,"index":1,"include":false}))?;
    assert!(
        engine
            .handle(&json!({"op":"run","token":old["token"]}))
            .is_err()
    );
    assert_eq!(fs::read_dir(root)?.count(), 2);
    prepare["revision"] = updated["revision"].clone();
    let current = engine.handle(&prepare)?;
    fs::write(&first, "changed")?;
    engine.handle(&json!({"op":"run","token":current["token"]}))?;
    let report = engine.finish()?;
    assert_eq!(report["rows"][0]["status"], "Failed");
    assert_eq!(report["rows"][1]["status"], "Excluded");
    assert_eq!(report["retry"], json!([first]));
    assert_eq!(report["files"], json!([]));
    Ok(())
}

#[test]
fn photo_inspector_reports_actual_dimensions_and_never_auto_hands_off() -> Result<()> {
    let dir = tempfile::tempdir_in(std::env::current_dir()?)?;
    let path = dir.path().join("sample.png");
    RgbaImage::from_pixel(32, 16, Rgba([22, 33, 44, 255])).save(&path)?;
    let mut engine = Engine::default();
    let mut recipe = Recipe::photos();
    recipe.steps[0] = Step::Resize {
        width: 16,
        height: 16,
    };
    engine.handle(&json!({"op":"preview","recipe":recipe,"paths":[path]}))?;
    let preview = engine.finish()?;
    let data = engine.handle(&json!({"op":"inspect","index":0,"revision":preview["revision"]}))?;
    assert_eq!(data["photos"][0]["width"], 32);
    assert_eq!(data["photos"][1]["width"], 16);
    assert!(
        data["photos"][1]["png"]
            .as_str()
            .unwrap()
            .starts_with("iVBOR")
    );
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    assert!(engine.pending.is_none());
    Ok(())
}
