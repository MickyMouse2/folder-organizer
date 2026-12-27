//! The organizing logic. Nothing in this file knows about the window.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local};
use serde::Deserialize;
use serde_json::{Map, Value, json};

const HISTORY_NAME: &str = ".organizer_history.json";

// ---------- 1. TYPES ----------

#[derive(Clone, Copy, PartialEq)]
pub enum SortBy {
    Type,
    Date,
    Both,
}

/// One planned move: where a file is, and where it should go.
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// What happened when files were moved or restored.
pub struct Outcome {
    pub done: usize,
    pub total: usize,
    pub problems: Vec<String>,
}

/// The contents of organizer_rules.json. `Map` keeps the order you wrote.
#[derive(Deserialize)]
pub struct Rules {
    keywords: Map<String, Value>,
    types: Map<String, Value>,
    ignore: Vec<String>,
}

/// One run is a list of (old name, new name) pairs.
type Run = Vec<(String, String)>;

// ---------- 2. CHECKS AND RULES ----------

/// Returns a message if this folder shouldn't be organized.
pub fn find_problem(folder: &Path) -> Option<&'static str> {
    if !folder.is_dir() {
        return Some("I can't find that folder.");
    }
    let Ok(real) = folder.canonicalize() else {
        return Some("I can't open that folder.");
    };
    let is_home = dirs::home_dir().and_then(|home| home.canonicalize().ok()) == Some(real.clone());
    if is_home || real.parent().is_none() || real.join(".git").exists() {
        return Some("That's a home, system or project folder, so I won't touch it.");
    }
    None
}

fn default_rules() -> Value {
    json!({
        "keywords": {
            "invoice": "Finance",
            "receipt": "Finance",
            "screenshot": "Screenshots"
        },
        "types": {
            "Images": [".jpg", ".jpeg", ".png", ".gif", ".webp", ".heic", ".svg"],
            "Documents": [".pdf", ".doc", ".docx", ".txt", ".md", ".rtf", ".odt"],
            "Spreadsheets": [".xls", ".xlsx", ".csv", ".ods"],
            "Presentations": [".ppt", ".pptx", ".key", ".odp"],
            "Music": [".mp3", ".wav", ".flac", ".m4a", ".ogg"],
            "Videos": [".mp4", ".mov", ".mkv", ".avi", ".webm"],
            "Archives": [".zip", ".rar", ".7z", ".tar", ".gz"],
            "Installers": [".exe", ".msi", ".dmg", ".pkg", ".deb"],
            "Code": [".py", ".rs", ".js", ".html", ".css", ".java", ".c", ".cpp"]
        },
        "ignore": [".crdownload", ".part", ".download", ".tmp", ".ini"]
    })
}

/// Creates the rules file with the defaults if it doesn't exist yet.
pub fn ensure_rules_file(rules_file: &Path) -> Result<(), String> {
    if rules_file.exists() {
        return Ok(());
    }
    if let Some(parent) = rules_file.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(rules_file, format!("{:#}\n", default_rules())).map_err(|error| error.to_string())
}

pub fn load_rules(rules_file: &Path) -> Result<Rules, String> {
    ensure_rules_file(rules_file)?;
    let text = fs::read_to_string(rules_file).map_err(|error| error.to_string())?;
    let rules: Rules = serde_json::from_str(&text)
        .map_err(|error| format!("There's a mistake in your rules file: {error}"))?;

    // Every keyword needs a folder name, and every type needs a list.
    let mut folder_names: Vec<&str> = rules.types.keys().map(String::as_str).collect();
    for (keyword, name) in &rules.keywords {
        folder_names.push(name.as_str().ok_or(format!("'{keyword}' needs a folder name"))?);
    }
    if let Some((name, _)) = rules.types.iter().find(|(_, list)| !list.is_array()) {
        return Err(format!("'{name}' needs a list of file types"));
    }
    for name in folder_names {
        let is_plain = Path::new(name).components().all(|part| matches!(part, Component::Normal(_)));
        if name.is_empty() || !is_plain {
            return Err(format!("'{name}' must be a plain folder name"));
        }
    }
    Ok(rules)
}

/// "Photo.JPG" becomes ".jpg". Files without an extension give "".
fn extension_of(file: &Path) -> String {
    match file.extension() {
        Some(extension) => format!(".{}", extension.to_string_lossy().to_lowercase()),
        None => String::new(),
    }
}

fn choose_category(file: &Path, rules: &Rules) -> String {
    let name = file_name(file).to_lowercase();
    let extension = extension_of(file);

    // Keywords are checked first, so invoice.pdf goes to Finance, not Documents.
    for (keyword, category) in &rules.keywords {
        if name.contains(&keyword.to_lowercase()) {
            return category.as_str().unwrap_or("Other").to_string();
        }
    }
    for (category, extensions) in &rules.types {
        let extensions = extensions.as_array().into_iter().flatten();
        if extensions.filter_map(Value::as_str).any(|known| known == extension) {
            return category.clone();
        }
    }
    "Other".to_string()
}

// ---------- 3. PLANNING (nothing moves here) ----------

pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// True if anything has this path, including a broken shortcut.
fn is_taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Tries photo.jpg, then photo (1).jpg, then photo (2).jpg...
fn get_free_path(path: &Path, reserved: &HashSet<PathBuf>) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = match path.extension() {
        Some(extension) => format!(".{}", extension.to_string_lossy()),
        None => String::new(),
    };

    let mut new_path = path.to_path_buf();
    let mut counter = 1;
    while is_taken(&new_path) || reserved.contains(&new_path) {
        new_path = path.with_file_name(format!("{stem} ({counter}){extension}"));
        counter += 1;
    }
    new_path
}

pub fn make_plan(
    folder: &Path,
    rules: &Rules,
    sort_by: SortBy,
    skip_days: u32,
) -> Result<Vec<Move>, String> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).map_err(|error| error.to_string())? {
        files.push(entry.map_err(|error| error.to_string())?.path());
    }
    files.sort();

    let this_program = std::env::current_exe().and_then(|path| path.canonicalize()).ok();
    let mut plan = Vec::new();
    let mut reserved = HashSet::new();

    for file in files {
        // Unlike metadata, symlink_metadata doesn't follow shortcuts.
        let Ok(info) = file.symlink_metadata() else { continue };
        let hidden = file_name(&file).starts_with('.');
        if !info.is_file() || hidden || rules.ignore.contains(&extension_of(&file)) {
            continue;
        }
        if this_program.is_some() && file.canonicalize().ok() == this_program {
            continue;
        }

        let modified = info.modified().map_err(|error| error.to_string())?;
        let age = SystemTime::now().duration_since(modified).unwrap_or_default();
        if age.as_secs() < u64::from(skip_days) * 86_400 {
            continue;
        }

        let category = choose_category(&file, rules);
        let date = DateTime::<Local>::from(modified);
        let date = Path::new(&date.format("%Y").to_string()).join(date.format("%m").to_string());

        let destination = match sort_by {
            SortBy::Type => folder.join(category),
            SortBy::Date => folder.join(date),
            SortBy::Both => folder.join(category).join(date),
        };

        let to = get_free_path(&destination.join(file_name(&file)), &reserved);
        reserved.insert(to.clone());
        plan.push(Move { from: file, to });
    }
    Ok(plan)
}

// ---------- 4. MOVING AND UNDOING ----------

fn load_history(folder: &Path) -> Result<Vec<Run>, String> {
    let history_file = folder.join(HISTORY_NAME);
    if !history_file.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(history_file).map_err(|error| error.to_string())?;
    serde_json::from_str(&text).map_err(|error| format!("The undo record is damaged: {error}"))
}

fn save_history(folder: &Path, history: &[Run]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(history).map_err(|error| error.to_string())?;
    fs::write(folder.join(HISTORY_NAME), text)
        .map_err(|error| format!("Could not save the undo record: {error}"))
}

/// The (old name, new name) pair to remember, or None if it can't be saved as text.
fn record(folder: &Path, from: &Path, to: &Path) -> Option<(String, String)> {
    let old_name = from.file_name()?.to_str()?;
    let new_name = to.strip_prefix(folder).ok()?.to_str()?;
    Some((old_name.to_string(), new_name.to_string()))
}

fn move_one(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(from, to)
}

pub fn move_files(folder: &Path, plan: &[Move]) -> Result<Outcome, String> {
    let mut history = load_history(folder)?;

    // Save the plan first, so a crash halfway through can still be undone.
    history.push(plan.iter().filter_map(|step| record(folder, &step.from, &step.to)).collect());
    save_history(folder, &history)?;
    history.pop();

    let mut run = Run::new();
    let mut problems = Vec::new();
    for step in plan {
        let to = get_free_path(&step.to, &HashSet::new());
        let Some(pair) = record(folder, &step.from, &to) else {
            problems.push(format!("Skipped {}: unusual name", file_name(&step.from)));
            continue;
        };
        match move_one(&step.from, &to) {
            Ok(()) => run.push(pair),
            Err(error) => problems.push(format!("Could not move {}: {error}", pair.0)),
        }
    }

    // Replace the plan with what really happened.
    let done = run.len();
    if done > 0 {
        history.push(run);
    }
    save_history(folder, &history)?;
    Ok(Outcome { done, total: plan.len(), problems })
}

/// Reverses the last run. Returns None if there is nothing to undo.
pub fn undo(folder: &Path) -> Result<Option<Outcome>, String> {
    let mut history = load_history(folder)?;
    let Some(run) = history.pop() else {
        return Ok(None);
    };

    let total = run.len();
    let mut done = 0;
    let mut problems = Vec::new();
    let mut try_again_later = Run::new();

    for (old_name, new_name) in run {
        let original = folder.join(&old_name);
        let current = folder.join(&new_name);

        if !is_taken(&current) {
            problems.push(format!("Skipped {new_name}: it's no longer there"));
        } else if is_taken(&original) {
            problems.push(format!("Skipped {new_name}: its old name is taken"));
            try_again_later.push((old_name, new_name));
        } else if let Err(error) = fs::rename(&current, &original) {
            problems.push(format!("Could not restore {new_name}: {error}"));
            try_again_later.push((old_name, new_name));
        } else {
            done += 1;
        }
    }

    if !try_again_later.is_empty() {
        history.push(try_again_later);
    }
    save_history(folder, &history)?;
    Ok(Some(Outcome { done, total, problems }))
}

// ---------- 5. TESTS (run them with: cargo test) ----------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{TempDir, tempdir};

    fn sample() -> (TempDir, PathBuf, Rules) {
        let temp = tempdir().unwrap();
        let folder = temp.path().join("my files");
        fs::create_dir_all(folder.join("Images")).unwrap();
        for (name, text) in [
            ("Images/photo.jpg", "old"), ("photo.jpg", "new"), ("photo (1).jpg", "third"),
            ("Invoice March.PDF", ""), ("essay.docx", ""), ("mystery.xyz", ""),
            ("no_extension", ""), ("x.crdownload", ""), (".hidden", ""),
        ] {
            fs::write(folder.join(name), text).unwrap();
        }
        let rules = load_rules(&temp.path().join("rules.json")).unwrap();
        (temp, folder, rules)
    }

    fn read(folder: &Path, name: &str) -> String {
        fs::read_to_string(folder.join(name)).unwrap()
    }

    #[test]
    fn sorts_without_overwriting_then_undoes() {
        let (_temp, folder, rules) = sample();
        let plan = make_plan(&folder, &rules, SortBy::Type, 0).unwrap();
        assert!(folder.join("photo.jpg").exists(), "planning must not move files");
        let planned: HashSet<_> = plan.iter().map(|step| &step.to).collect();
        assert_eq!(planned.len(), 6, "every file gets its own target");

        let outcome = move_files(&folder, &plan).unwrap();
        assert_eq!((outcome.done, outcome.problems.len()), (6, 0));
        assert!(plan.iter().all(|step| step.to.exists()));
        assert_eq!(read(&folder, "Images/photo.jpg"), "old");
        for name in ["Finance/Invoice March.PDF", "Documents/essay.docx", "Other/mystery.xyz",
                     "Other/no_extension", "x.crdownload", ".hidden"] {
            assert!(folder.join(name).exists(), "{name}");
        }

        assert_eq!(undo(&folder).unwrap().unwrap().done, 6);
        assert_eq!(read(&folder, "photo.jpg"), "new");
        assert_eq!(read(&folder, "photo (1).jpg"), "third");
        assert_eq!(read(&folder, "Images/photo.jpg"), "old");
        assert!(undo(&folder).unwrap().is_none());
    }

    #[test]
    fn undo_never_overwrites_and_deleted_files_dont_block_it() {
        let (_temp, folder, rules) = sample();
        move_files(&folder, &make_plan(&folder, &rules, SortBy::Type, 0).unwrap()).unwrap();
        fs::write(folder.join("essay.docx"), "mine").unwrap();
        fs::remove_file(folder.join("Other/mystery.xyz")).unwrap();

        let outcome = undo(&folder).unwrap().unwrap();
        assert_eq!((outcome.done, outcome.problems.len()), (4, 2));
        assert_eq!(read(&folder, "essay.docx"), "mine");

        fs::remove_file(folder.join("essay.docx")).unwrap();
        let outcome = undo(&folder).unwrap().unwrap();
        assert_eq!((outcome.done, outcome.total), (1, 1));
        assert!(undo(&folder).unwrap().is_none());
    }

    #[test]
    fn sorts_by_date_and_skips_recent_files() {
        let (_temp, folder, rules) = sample();
        let old = SystemTime::now() - std::time::Duration::from_secs(400 * 86_400);
        let file = fs::File::options().write(true).open(folder.join("photo.jpg")).unwrap();
        file.set_modified(old).unwrap();

        let plan = make_plan(&folder, &rules, SortBy::Both, 30).unwrap();
        let month = DateTime::<Local>::from(old).format("%Y/%m").to_string();
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].to, folder.join("Images").join(month).join("photo.jpg"));
    }

    #[test]
    fn one_missing_file_doesnt_stop_the_rest() {
        let (_temp, folder, rules) = sample();
        let plan = make_plan(&folder, &rules, SortBy::Type, 0).unwrap();
        fs::remove_file(folder.join("essay.docx")).unwrap();
        let outcome = move_files(&folder, &plan).unwrap();
        assert_eq!((outcome.done, outcome.problems.len()), (5, 1));
        assert_eq!(undo(&folder).unwrap().unwrap().done, 5);
    }

    #[test]
    fn rejects_bad_rules_and_risky_folders() {
        let temp = tempdir().unwrap();
        let file = temp.path().join("rules.json");
        for bad in ["{bad", r#"{"keywords":{"a":"../x"},"types":{},"ignore":[]}"#,
                    r#"{"keywords":{"a":1},"types":{},"ignore":[]}"#,
                    r#"{"keywords":{},"types":{"/x":[]},"ignore":[]}"#,
                    r#"{"keywords":{},"types":{"x":".a"},"ignore":[]}"#] {
            fs::write(&file, bad).unwrap();
            assert!(load_rules(&file).is_err(), "{bad}");
        }
        assert!(find_problem(temp.path()).is_none());
        assert!(find_problem(&dirs::home_dir().unwrap()).is_some());
        assert!(find_problem(temp.path().ancestors().last().unwrap()).is_some());
        assert!(find_problem(&temp.path().join("nope")).is_some());
        fs::create_dir(temp.path().join(".git")).unwrap();
        assert!(find_problem(temp.path()).is_some());
    }
}
