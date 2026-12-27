// On Windows, don't open a black console window behind the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod organizer;

use std::path::PathBuf;
use std::process::Command;

use eframe::egui;
use organizer::{Move, Outcome, SortBy};

/// Something shown on top of the window until you answer it.
enum Dialog {
    ConfirmOrganize,
    ConfirmUndo,
    Message(String),
}

/// Everything the app remembers between clicks.
struct OrganizerApp {
    folder: String,
    sort_by: SortBy,
    skip_days: u32,
    plan: Vec<Move>,
    planned_folder: PathBuf,
    status: String,
    dialog: Option<Dialog>,
    rules_file: PathBuf,
}

// ---------- 1. WHAT EACH BUTTON DOES ----------

impl OrganizerApp {
    fn new(rules_file: PathBuf) -> Self {
        Self {
            folder: String::new(),
            sort_by: SortBy::Type,
            skip_days: 0,
            plan: Vec::new(),
            planned_folder: PathBuf::new(),
            status: "Choose a folder, then click Preview.".to_string(),
            dialog: None,
            rules_file,
        }
    }

    fn clear_preview(&mut self) {
        self.plan.clear();
        self.status = "Click Preview to see what would move.".to_string();
    }

    fn show_message(&mut self, text: impl Into<String>) {
        self.dialog = Some(Dialog::Message(text.into()));
    }

    /// The chosen folder, or an explanation of what's wrong with it.
    fn checked_folder(&self) -> Result<PathBuf, String> {
        let text = self.folder.trim().trim_matches(['"', '\'']);
        if text.is_empty() {
            return Err("Choose a folder first.".to_string());
        }
        let folder = std::path::absolute(text).map_err(|error| error.to_string())?;
        match organizer::find_problem(&folder) {
            Some(problem) => Err(problem.to_string()),
            None => Ok(folder),
        }
    }

    fn preview(&mut self) {
        self.clear_preview();
        if let Err(problem) = self.try_preview() {
            self.show_message(problem);
        }
    }

    fn try_preview(&mut self) -> Result<(), String> {
        // Each ? means: if this failed, stop here and return the error.
        let folder = self.checked_folder()?;
        let rules = organizer::load_rules(&self.rules_file)?;
        self.plan = organizer::make_plan(&folder, &rules, self.sort_by, self.skip_days)?;
        self.planned_folder = folder;
        self.status = match self.plan.len() {
            0 => "Nothing to organize.".to_string(),
            count => format!("Files ready to move: {count}. Nothing has moved yet."),
        };
        Ok(())
    }

    fn organize(&mut self) {
        let result = organizer::move_files(&self.planned_folder, &self.plan);
        self.clear_preview();
        match result {
            Ok(outcome) => self.report("Moved", outcome),
            Err(problem) => self.show_message(problem),
        }
    }

    fn undo(&mut self) {
        let result = self.checked_folder().and_then(|folder| organizer::undo(&folder));
        self.clear_preview();
        match result {
            Ok(Some(outcome)) => self.report("Restored", outcome),
            Ok(None) => self.status = "There is nothing to undo.".to_string(),
            Err(problem) => self.show_message(problem),
        }
    }

    fn report(&mut self, action: &str, outcome: Outcome) {
        self.status = format!("{action} {} of {} files.", outcome.done, outcome.total);
        if !outcome.problems.is_empty() {
            self.show_message(outcome.problems.join("\n"));
        }
    }

    fn edit_rules(&mut self) {
        self.clear_preview();
        if let Err(problem) = organizer::ensure_rules_file(&self.rules_file) {
            self.show_message(problem);
            return;
        }
        let mut command = if cfg!(target_os = "windows") {
            Command::new("notepad")
        } else if cfg!(target_os = "macos") {
            let mut open = Command::new("open");
            open.arg("-t");
            open
        } else {
            Command::new("xdg-open")
        };
        match command.arg(&self.rules_file).spawn() {
            Ok(_) => self.status = "Save your rules, then click Preview.".to_string(),
            Err(_) => self.show_message(format!("Open this file:\n{}", self.rules_file.display())),
        }
    }

    // ---------- 2. DRAWING THE WINDOW ----------

    fn draw(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("options").show(ui, |ui| self.draw_options(ui));
        egui::Panel::bottom("buttons").show(ui, |ui| self.draw_buttons(ui));
        egui::CentralPanel::default().show(ui, |ui| self.draw_table(ui));
        self.draw_dialog(ui);
    }

    fn draw_options(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let label = ui.label("Folder:");
            let width = ui.available_width() - 90.0;
            let text_box = egui::TextEdit::singleline(&mut self.folder).desired_width(width);
            changed |= ui.add(text_box).labelled_by(label.id).changed();
            if ui.button("Browse...").clicked()
                && let Some(chosen) = rfd::FileDialog::new().pick_folder()
            {
                self.folder = chosen.display().to_string();
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Sort by:");
            changed |= ui.radio_value(&mut self.sort_by, SortBy::Type, "Type").changed();
            changed |= ui.radio_value(&mut self.sort_by, SortBy::Date, "Date").changed();
            changed |= ui.radio_value(&mut self.sort_by, SortBy::Both, "Both").changed();
            ui.add_space(20.0);
            let label = ui.label("Skip files changed in the last");
            let days = egui::DragValue::new(&mut self.skip_days).range(0..=3650);
            changed |= ui.add(days).labelled_by(label.id).changed();
            ui.label("days");
        });
        ui.add_space(8.0);

        // If any choice changes, the old preview is no longer valid.
        if changed {
            self.clear_preview();
        }
    }

    fn draw_buttons(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Preview").clicked() {
                self.preview();
            }
            if ui.add_enabled(!self.plan.is_empty(), egui::Button::new("Organize")).clicked() {
                self.dialog = Some(Dialog::ConfirmOrganize);
            }
            if ui.button("Undo last run").clicked() {
                self.dialog = Some(Dialog::ConfirmUndo);
            }
            if ui.button("Edit rules").clicked() {
                self.edit_rules();
            }
        });
        ui.label(&self.status);
        ui.add_space(8.0);
    }

    fn draw_table(&self, ui: &mut egui::Ui) {
        ui.columns(2, |columns| {
            columns[0].strong("File");
            columns[1].strong("Will move to");
        });
        ui.separator();

        // show_rows only draws the visible rows, so big folders stay fast.
        let height = ui.text_style_height(&egui::TextStyle::Body);
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, height, self.plan.len(), |ui, rows| {
            for step in &self.plan[rows] {
                let target = step.to.strip_prefix(&self.planned_folder).unwrap_or(&step.to);
                ui.columns(2, |columns| {
                    columns[0].add(egui::Label::new(organizer::file_name(&step.from)).truncate());
                    columns[1].add(egui::Label::new(target.display().to_string()).truncate());
                });
            }
        });
    }

    fn draw_dialog(&mut self, ui: &mut egui::Ui) {
        // take() removes the dialog. We put it back unless it was answered.
        let Some(dialog) = self.dialog.take() else { return };
        let (text, action) = match &dialog {
            Dialog::ConfirmOrganize => (format!("Move {} files?", self.plan.len()), Some("Move files")),
            Dialog::ConfirmUndo => ("Put back the files from the last run?".to_string(), Some("Put back")),
            Dialog::Message(text) => (text.clone(), None),
        };

        let mut accepted = false;
        let mut closed = false;
        let modal = egui::Modal::new(egui::Id::unique("dialog")).show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical().max_height(250.0).show(ui, |ui| ui.label(text));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if let Some(action) = action {
                    accepted = ui.button(action).clicked();
                }
                closed = ui.button(if action.is_some() { "Cancel" } else { "OK" }).clicked();
            });
        });

        if accepted {
            match dialog {
                Dialog::ConfirmOrganize => self.organize(),
                Dialog::ConfirmUndo => self.undo(),
                Dialog::Message(_) => {}
            }
        } else if !closed && !modal.should_close() {
            self.dialog = Some(dialog);
        }
    }
}

// ---------- 3. STARTING THE APP ----------

impl eframe::App for OrganizerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

fn main() -> eframe::Result {
    let rules_file = dirs::config_dir()
        .unwrap_or_default()
        .join("folder-organizer")
        .join("organizer_rules.json");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([820.0, 540.0])
            .with_min_inner_size([560.0, 360.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Folder Organizer",
        options,
        Box::new(|_| Ok(Box::new(OrganizerApp::new(rules_file)))),
    )
}

// ---------- 4. TESTS ----------

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use std::fs;

    fn click(harness: &mut Harness<'_, OrganizerApp>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
    }

    #[test]
    fn clicking_through_the_window() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("files");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.pdf"), "").unwrap();
        fs::write(folder.join("b.mp3"), "").unwrap();

        let app = OrganizerApp::new(temp.path().join("rules.json"));
        let mut harness = Harness::new_ui_state(|ui, app: &mut OrganizerApp| app.draw(ui), app);

        click(&mut harness, "Preview");
        harness.get_by_label("Choose a folder first.");
        click(&mut harness, "OK");

        harness.state_mut().folder = folder.display().to_string();
        click(&mut harness, "Preview");
        assert_eq!(harness.state().plan.len(), 2);
        click(&mut harness, "Date");
        assert!(harness.state().plan.is_empty(), "changing an option clears the preview");
        click(&mut harness, "Type");
        click(&mut harness, "Preview");

        click(&mut harness, "Organize");
        click(&mut harness, "Cancel");
        assert!(folder.join("a.pdf").exists());
        click(&mut harness, "Organize");
        click(&mut harness, "Move files");
        assert_eq!(harness.state().status, "Moved 2 of 2 files.");
        assert!(folder.join("Documents/a.pdf").exists());

        click(&mut harness, "Undo last run");
        click(&mut harness, "Put back");
        assert_eq!(harness.state().status, "Restored 2 of 2 files.");
        assert!(folder.join("a.pdf").exists());
    }
}
