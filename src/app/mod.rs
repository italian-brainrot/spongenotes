mod highlight;
mod math;
mod render;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use zeroize::Zeroize;

use egui::{CentralPanel, Context, Panel, RichText, TextEdit, Ui, Visuals, Window};

use crate::{Error, Note, NoteMetadata, NoteStore, Result, markdown::Document};

use render::{Action, RenderState, render_document};

const AUTOSAVE_DELAY: Duration = Duration::from_millis(700);

struct OpenNote {
    name: String,
    content: String,
    saved_content: String,
    title: String,
    dirty: bool,
    last_edit: Option<Instant>,
}

impl OpenNote {
    fn from_note(note: Note) -> Self {
        Self {
            name: note.name.clone(),
            content: note.content.clone(),
            saved_content: note.content,
            title: note.name,
            dirty: false,
            last_edit: None,
        }
    }
}

struct Startup {
    folder: PathBuf,
    note: Option<String>,
    journal: bool,
}

/// The native SpongeNotes application.
pub struct SpongeNotesApp {
    folder_input: String,
    password: String,
    confirm_password: String,
    auth_focused: bool,
    store: Option<Arc<NoteStore>>,
    current: Option<OpenNote>,
    pending_note: Option<String>,
    journal: bool,
    view_mode: bool,
    notes: Vec<NoteMetadata>,
    journal_history: Vec<Note>,
    search: String,
    status: Option<String>,
    dark_mode: bool,
    applied_dark_mode: Option<bool>,
    show_new_note: bool,
    new_note_name: String,
    render_state: RenderState,
}

impl SpongeNotesApp {
    fn new(cc: &eframe::CreationContext<'_>, startup: Startup, render_state: RenderState) -> Self {
        cc.egui_ctx.set_visuals(Visuals::dark());
        let folder_input = startup.folder.to_string_lossy().into_owned();
        let mut app = Self {
            folder_input,
            password: String::new(),
            confirm_password: String::new(),
            auth_focused: false,
            store: None,
            current: None,
            pending_note: startup.note.clone(),
            journal: startup.journal,
            view_mode: true,
            notes: Vec::new(),
            journal_history: Vec::new(),
            search: String::new(),
            status: None,
            dark_mode: true,
            applied_dark_mode: Some(true),
            show_new_note: false,
            new_note_name: String::new(),
            render_state,
        };
        if let Some(note) = &startup.note {
            app.status = Some(format!("Unlock the notebook to open {note:?}"));
        }
        app
    }

    fn render(&mut self, ui: &mut Ui) {
        if self.store.is_none() {
            self.render_authentication(ui);
            return;
        }
        self.apply_theme(ui.ctx());
        Panel::top("spongenotes-topbar").show(ui, |ui| self.render_topbar(ui));
        Panel::left("spongenotes-sidebar")
            .default_size(220.0)
            .min_size(170.0)
            .max_size(360.0)
            .show(ui, |ui| self.render_sidebar(ui));
        Panel::bottom("spongenotes-status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    self.store
                        .as_ref()
                        .map(|store| store.root().display().to_string())
                        .unwrap_or_default(),
                );
                if let Some(status) = &self.status {
                    ui.separator();
                    ui.label(RichText::new(status.clone()).color(ui.visuals().weak_text_color()));
                }
            });
        });
        CentralPanel::default().show(ui, |ui| self.render_main(ui));
        self.render_new_note_window(ui);
    }

    fn render_authentication(&mut self, ui: &mut Ui) {
        let focus_password = !self.auth_focused;
        self.auth_focused = true;
        CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(70.0);
                ui.heading(RichText::new("SpongeNotes").size(32.0).strong());
                ui.label("Your encrypted, portable Markdown notebook");
                ui.add_space(28.0);
                let folder = PathBuf::from(self.folder_input.trim());
                let initialized = NoteStore::is_initialized(&folder);
                ui.heading(if initialized { "Unlock notebook" } else { "Create notebook" });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label("Folder");
                    ui.add_sized(
                        [460.0, 26.0],
                        TextEdit::singleline(&mut self.folder_input)
                            .hint_text("Portable notebook folder"),
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("Password");
                    let response = ui.add_sized(
                        [460.0, 26.0],
                        TextEdit::singleline(&mut self.password)
                            .password(true)
                            .hint_text("Enter once to unlock"),
                    );
                    if focus_password {
                        response.request_focus();
                    }
                });
                if !initialized {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label("Confirm");
                        ui.add_sized(
                            [460.0, 26.0],
                            TextEdit::singleline(&mut self.confirm_password).password(true),
                        );
                    });
                }
                ui.add_space(18.0);
                let action = if initialized { "Unlock" } else { "Create encrypted notebook" };
                if ui.button(RichText::new(action).strong()).clicked() {
                    if initialized {
                        self.unlock();
                    } else {
                        self.create();
                    }
                }
                ui.add_space(12.0);
                ui.label(
                    RichText::new("pages/  encrypted notes   •   assets/  images and files   •   config/  settings")
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
                if let Some(status) = &self.status {
                    ui.add_space(10.0);
                    ui.label(RichText::new(status.clone()).color(ui.visuals().error_fg_color));
                }
            });
        });
    }

    fn render_topbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.selectable_label(self.journal, "Journal").clicked() {
                self.open_journal();
            }
            if ui.button("All notes").clicked() {
                self.journal = false;
                if self.current.is_none() {
                    self.open_first_note();
                }
            }
            ui.separator();
            if self.current.is_some() {
                if ui
                    .button(if self.view_mode { "Edit" } else { "View" })
                    .clicked()
                {
                    self.toggle_view();
                }
                if ui.button("Save").clicked() {
                    self.save_current();
                }
            }
            if ui.button("New note").clicked() {
                self.show_new_note = true;
                self.new_note_name.clear();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(if self.dark_mode { "Light" } else { "Dark" })
                    .clicked()
                {
                    self.toggle_theme();
                }
                if ui.button("Lock").clicked() {
                    self.lock();
                }
            });
        });
    }

    fn render_sidebar(&mut self, ui: &mut Ui) {
        ui.heading("Notes");
        ui.add(
            TextEdit::singleline(&mut self.search)
                .hint_text("Search notes…")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(6.0);
        let notes = self.notes.clone();
        let query = self.search.to_lowercase();
        for note in &notes {
            if !query.is_empty() && !note.name.to_lowercase().contains(&query) {
                continue;
            }
            let selected = self
                .current
                .as_ref()
                .is_some_and(|current| current.name == note.name && !self.journal);
            if ui.selectable_label(selected, &note.name).clicked() {
                self.open_note(&note.name);
            }
        }
        if notes.is_empty() {
            ui.label(RichText::new("No notes yet").weak());
        }
    }

    fn render_main(&mut self, ui: &mut Ui) {
        if self.journal {
            self.render_journal(ui);
        } else if self.current.is_some() {
            self.render_current(ui);
        } else {
            ui.vertical_centered(|ui| {
                ui.add_space(100.0);
                ui.heading("Open a note or create your first journal entry");
                if ui.button("Open journal").clicked() {
                    self.open_journal();
                }
            });
        }
    }

    fn render_current(&mut self, ui: &mut Ui) {
        let header_action = self.render_note_header(ui);
        match header_action {
            HeaderAction::ToggleView => self.toggle_view(),
            HeaderAction::Save => self.save_current(),
            HeaderAction::Rename => self.rename_current(),
            HeaderAction::None => {}
        }
        if self.view_mode {
            self.render_current_view(ui);
        } else {
            self.render_editor(ui);
        }
    }

    fn render_note_header(&mut self, ui: &mut Ui) -> HeaderAction {
        let mut result = HeaderAction::None;
        let Some(note) = self.current.as_mut() else {
            return result;
        };
        ui.horizontal(|ui| {
            let old_title = note.title.clone();
            let response = ui.add(
                TextEdit::singleline(&mut note.title)
                    .desired_width(440.0)
                    .hint_text("Note name"),
            );
            let title_changed = note.title != old_title;
            let enter =
                response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let rename_clicked = ui.button("✓").on_hover_text("Rename note").clicked();
            if rename_clicked || (title_changed && (response.lost_focus() || enter)) {
                result = HeaderAction::Rename;
            }
            if note.dirty {
                ui.label(
                    RichText::new("unsaved")
                        .small()
                        .color(ui.visuals().warn_fg_color),
                );
            }
            if ui
                .button(if self.view_mode { "Edit" } else { "View" })
                .clicked()
            {
                result = HeaderAction::ToggleView;
            }
            if ui.button("Save").clicked() {
                result = HeaderAction::Save;
            }
        });
        ui.add_space(5.0);
        result
    }

    fn render_current_view(&mut self, ui: &mut Ui) {
        let Some(note) = self.current.as_ref() else {
            return;
        };
        let name = note.name.clone();
        let content = note.content.clone();
        let Some(store) = self.store.clone() else {
            return;
        };
        match Document::parse(&content) {
            Ok(document) => {
                let mut actions = Vec::new();
                render_document(
                    ui,
                    &mut self.render_state,
                    &store,
                    &name,
                    &document,
                    self.dark_mode,
                    &mut actions,
                );
                self.handle_actions(actions);
            }
            Err(error) => {
                self.status = Some(error.to_string());
                ui.label(content);
            }
        }
    }

    fn render_editor(&mut self, ui: &mut Ui) {
        let dark = self.dark_mode;
        let render_state = &mut self.render_state;
        let note = self
            .current
            .as_mut()
            .expect("current note checked by caller");
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, width: f32| {
                    render_state.editor_layout(ui, buffer.as_str(), width, dark)
                };
                let response = ui.add(
                    TextEdit::multiline(&mut note.content)
                        .desired_width(f32::INFINITY)
                        .desired_rows(28)
                        .font(egui::FontId::monospace(14.0))
                        .layouter(&mut layouter),
                );
                if response.changed() {
                    note.dirty = true;
                    note.last_edit = Some(Instant::now());
                }
            });
        if note.dirty {
            ui.ctx().request_repaint_after(AUTOSAVE_DELAY);
        }
    }

    fn render_journal(&mut self, ui: &mut Ui) {
        ui.heading(RichText::new("Journal").size(25.0).strong());
        ui.label(
            RichText::new("Today is created automatically. Earlier non-empty days stay below.")
                .weak(),
        );
        ui.add_space(8.0);
        if self.current.is_some() {
            self.render_current(ui);
        }
        let history = self.journal_history.clone();
        if !history.is_empty() {
            ui.add_space(14.0);
            ui.separator();
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        for note in history {
            ui.add_space(10.0);
            let mut actions = Vec::new();
            let entry = egui::Frame::NONE.show(ui, |ui| {
                ui.label(RichText::new(&note.name).size(18.0).strong());
                ui.add_space(4.0);
                match Document::parse(&note.content) {
                    Ok(document) => {
                        render_document(
                            ui,
                            &mut self.render_state,
                            &store,
                            &note.name,
                            &document,
                            self.dark_mode,
                            &mut actions,
                        );
                    }
                    Err(error) => self.status = Some(error.to_string()),
                }
            });
            let rect = entry.response.rect;
            ui.painter().line_segment(
                [
                    egui::pos2(rect.left() - 9.0, rect.top() + 25.0),
                    egui::pos2(rect.left() - 9.0, rect.bottom()),
                ],
                egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_fill),
            );
            for action in actions {
                let action = if action == Action::Edit {
                    Action::OpenNote(note.name.clone())
                } else {
                    action
                };
                self.handle_actions(vec![action]);
            }
        }
    }

    fn render_new_note_window(&mut self, ui: &mut Ui) {
        if !self.show_new_note {
            return;
        }
        let mut open = true;
        let mut create = false;
        Window::new("New note")
            .collapsible(false)
            .resizable(false)
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(
                        TextEdit::singleline(&mut self.new_note_name)
                            .desired_width(300.0)
                            .hint_text("Note name"),
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Create").clicked() {
                        create = true;
                    }
                    if ui.button("Cancel").clicked() {
                        open = false;
                    }
                });
            });
        self.show_new_note = open;
        if create {
            self.create_new_note();
        }
    }

    fn handle_actions(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Edit => {
                    self.save_current();
                    self.view_mode = false;
                }
                Action::OpenNote(name) => self.open_note(&name),
                Action::OpenUrl(url) => {
                    if let Err(error) = open_url(&url) {
                        self.status = Some(error.to_string());
                    }
                }
                Action::OpenAsset(url) => {
                    let Some(store) = self.store.clone() else {
                        continue;
                    };
                    match store.resolve_asset(&url) {
                        Ok(path) => {
                            if let Err(error) = open_path(&path) {
                                self.status = Some(error.to_string());
                            }
                        }
                        Err(error) => self.status = Some(error.to_string()),
                    }
                }
                Action::ResizeImage { note, asset, width } => {
                    if let Some(store) = &self.store
                        && let Err(error) = store.set_image_width(&note, &asset, width)
                    {
                        self.status = Some(error.to_string());
                    }
                }
            }
        }
    }

    fn create(&mut self) {
        if self.password.is_empty() {
            self.status = Some("Password cannot be empty".to_owned());
            return;
        }
        if self.password != self.confirm_password {
            self.status = Some("Passwords do not match".to_owned());
            return;
        }
        let folder = PathBuf::from(self.folder_input.trim());
        if folder.as_os_str().is_empty() {
            self.status = Some("Choose a notebook folder".to_owned());
            return;
        }
        match NoteStore::create(&folder, &self.password) {
            Ok(store) => self.finish_unlock(store),
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn unlock(&mut self) {
        let folder = PathBuf::from(self.folder_input.trim());
        if folder.as_os_str().is_empty() {
            self.status = Some("Choose a notebook folder".to_owned());
            return;
        }
        match NoteStore::unlock(&folder, &self.password) {
            Ok(store) => self.finish_unlock(store),
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn finish_unlock(&mut self, store: NoteStore) {
        self.dark_mode = store.settings().dark_mode;
        self.applied_dark_mode = None;
        self.store = Some(Arc::new(store));
        self.password.zeroize();
        self.confirm_password.zeroize();
        self.status = None;
        self.refresh_notes();
        if let Some(note_name) = self.pending_note.take() {
            self.open_note(&note_name);
        } else {
            self.open_journal();
        }
    }

    fn lock(&mut self) {
        self.save_current();
        self.store = None;
        self.current = None;
        self.journal_history.clear();
        self.notes.clear();
        self.password.zeroize();
        self.confirm_password.zeroize();
        self.auth_focused = false;
        self.journal = true;
        self.view_mode = true;
        self.status = Some("Notebook locked".to_owned());
    }

    fn open_journal(&mut self) {
        self.save_current();
        let Some(store) = self.store.clone() else {
            return;
        };
        let today = NoteStore::today();
        match store.open_or_create_note(&today) {
            Ok(note) => {
                self.current = Some(OpenNote::from_note(note));
                self.journal = true;
                self.view_mode = false;
                self.journal_history = load_journal_history(&store, &today);
                self.refresh_notes();
                self.status = None;
            }
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn open_note(&mut self, name: &str) {
        self.save_current();
        let Some(store) = self.store.clone() else {
            return;
        };
        match store.open_or_create_note(name) {
            Ok(note) => {
                self.current = Some(OpenNote::from_note(note));
                self.journal = false;
                self.view_mode = true;
                self.refresh_notes();
                self.status = None;
            }
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn open_first_note(&mut self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        match store.list_notes() {
            Ok(notes) if !notes.is_empty() => self.open_note(&notes[0].name),
            Ok(_) => self.open_journal(),
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn create_new_note(&mut self) {
        self.save_current();
        let name = self.new_note_name.trim().to_owned();
        let Some(store) = self.store.clone() else {
            return;
        };
        match store.create_note(&name) {
            Ok(note) => {
                self.show_new_note = false;
                self.new_note_name.clear();
                self.current = Some(OpenNote::from_note(note));
                self.journal = false;
                self.view_mode = false;
                self.refresh_notes();
                self.status = None;
            }
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn toggle_view(&mut self) {
        self.save_current();
        self.view_mode = !self.view_mode;
    }

    fn toggle_theme(&mut self) {
        self.dark_mode = !self.dark_mode;
        if let Some(store) = &self.store {
            let mut settings = store.settings();
            settings.dark_mode = self.dark_mode;
            if let Err(error) = store.save_settings(&settings) {
                self.status = Some(error.to_string());
            }
        }
    }

    fn rename_current(&mut self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let Some(note) = self.current.as_ref() else {
            return;
        };
        let old_name = note.name.clone();
        let new_name = note.title.trim().to_owned();
        if new_name == old_name {
            return;
        }
        let content = note.content.clone();
        if let Err(error) = store.update_note(&old_name, &content) {
            self.status = Some(error.to_string());
            return;
        }
        match store.rename_note(&old_name, &new_name) {
            Ok(renamed) => {
                if let Some(note) = self.current.as_mut() {
                    note.name = renamed.name.clone();
                    note.title = renamed.name;
                    note.saved_content = renamed.content.clone();
                    note.content = renamed.content;
                    note.dirty = false;
                    note.last_edit = None;
                }
                self.refresh_notes();
                self.status = None;
            }
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn save_current(&mut self) {
        self.save_current_impl(true);
    }

    fn save_current_impl(&mut self, notify: bool) {
        let should_rename = self.current.as_ref().is_some_and(|note| {
            let title = note.title.trim();
            title != note.name && crate::validate_note_name(title).is_ok()
        });
        if should_rename {
            self.rename_current();
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let Some(note) = self.current.as_mut() else {
            return;
        };
        if !note.dirty || note.content == note.saved_content {
            note.dirty = false;
            return;
        }
        match store.update_note(&note.name, &note.content) {
            Ok(()) => {
                note.saved_content = note.content.clone();
                note.dirty = false;
                note.last_edit = None;
                if notify {
                    self.status = Some(format!("Saved {:?}", note.name));
                }
            }
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn refresh_notes(&mut self) {
        if let Some(store) = &self.store {
            match store.list_notes() {
                Ok(notes) => self.notes = notes,
                Err(error) => self.status = Some(error.to_string()),
            }
        }
    }

    fn apply_theme(&mut self, ctx: &Context) {
        if self.applied_dark_mode == Some(self.dark_mode) {
            return;
        }
        ctx.set_visuals(if self.dark_mode {
            Visuals::dark()
        } else {
            Visuals::light()
        });
        self.applied_dark_mode = Some(self.dark_mode);
    }

    fn auto_save(&mut self, ctx: &Context) {
        let should_save = self.current.as_ref().is_some_and(|note| {
            note.dirty
                && note
                    .last_edit
                    .is_some_and(|last| last.elapsed() >= AUTOSAVE_DELAY)
        });
        if should_save {
            self.save_current_impl(false);
        }
        if self.current.as_ref().is_some_and(|note| note.dirty) {
            ctx.request_repaint_after(AUTOSAVE_DELAY);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &Context) {
        let (save, new_note, journal, lock, escape) = ctx.input(|input| {
            (
                input.key_pressed(egui::Key::S) && input.modifiers.command,
                input.key_pressed(egui::Key::N) && input.modifiers.command,
                input.key_pressed(egui::Key::J) && input.modifiers.command,
                input.key_pressed(egui::Key::L) && input.modifiers.command,
                input.key_pressed(egui::Key::Escape),
            )
        });
        if self.store.is_none() {
            return;
        }
        if save {
            self.save_current();
        }
        if new_note {
            self.show_new_note = true;
            self.new_note_name.clear();
        }
        if journal {
            self.open_journal();
        }
        if lock {
            self.lock();
        }
        if escape && !self.view_mode {
            self.toggle_view();
        }
    }

    fn handle_dropped_files(&mut self, ctx: &Context) {
        let files = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
        if files.is_empty() || self.store.is_none() {
            return;
        }
        if self.view_mode {
            self.save_current();
            self.view_mode = false;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        for file in files {
            let name = file
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("attachment")
                .to_owned();
            let bytes = match file.bytes() {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.status = Some(error);
                    continue;
                }
            };
            match store.save_asset(&name, &bytes) {
                Ok(url) => {
                    let extension = Path::new(&name)
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    let markdown =
                        if matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp") {
                            format!("![{name}]({url})")
                        } else {
                            format!("[{name}]({url})")
                        };
                    self.append_to_current(&markdown);
                }
                Err(error) => self.status = Some(error.to_string()),
            }
        }
    }

    fn handle_image_paste(&mut self, ctx: &Context) {
        let paste = ctx.input(|input| input.key_pressed(egui::Key::V) && input.modifiers.command);
        if !paste || self.current.is_none() || self.store.is_none() {
            return;
        }
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            return;
        };
        let Ok(image) = clipboard.get_image() else {
            return;
        };
        let Some(rgba) = image::RgbaImage::from_raw(
            image.width as u32,
            image.height as u32,
            image.bytes.to_vec(),
        ) else {
            self.status = Some("Clipboard image has invalid dimensions".to_owned());
            return;
        };
        let mut png = std::io::Cursor::new(Vec::new());
        if let Err(error) =
            image::DynamicImage::ImageRgba8(rgba).write_to(&mut png, image::ImageFormat::Png)
        {
            self.status = Some(format!("Could not encode clipboard image: {error}"));
            return;
        }
        if self.view_mode {
            self.save_current();
            self.view_mode = false;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        match store.save_asset("clipboard.png", png.get_ref()) {
            Ok(url) => self.append_to_current(&format!("![clipboard]({url})")),
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn append_to_current(&mut self, markdown: &str) {
        let Some(note) = self.current.as_mut() else {
            return;
        };
        if !note.content.is_empty() && !note.content.ends_with('\n') {
            note.content.push('\n');
        }
        note.content.push('\n');
        note.content.push_str(markdown);
        note.content.push('\n');
        note.dirty = true;
        note.last_edit = Some(Instant::now());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeaderAction {
    None,
    ToggleView,
    Save,
    Rename,
}

impl eframe::App for SpongeNotesApp {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.auto_save(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ui.ctx());
        self.handle_dropped_files(ui.ctx());
        self.handle_image_paste(ui.ctx());
        self.render(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_current();
    }
}

fn load_journal_history(store: &NoteStore, today: &str) -> Vec<Note> {
    let Ok(notes) = store.list_daily_notes() else {
        return Vec::new();
    };
    notes
        .into_iter()
        .filter(|metadata| metadata.name != today)
        .filter_map(|metadata| store.open_note(&metadata.name).ok())
        .filter(|note| !note.content.trim().is_empty())
        .collect()
}

fn open_url(url: &str) -> Result<()> {
    if url.starts_with("assets/") || url.starts_with("../assets/") {
        return Err(Error::InvalidVault(
            "asset links must be opened through the notebook".to_owned(),
        ));
    }
    open_external(url)
}

fn open_path(path: &Path) -> Result<()> {
    open_external(&path.to_string_lossy())
}

fn open_external(target: &str) -> Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg(target);
        command
    } else if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", "", target]);
        command
    } else {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(target);
        command
    };
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| Error::io(format!("opening {target}"), error))
}

/// Launch the native desktop application.
pub fn run() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let startup = parse_startup();
    let render_state =
        RenderState::new(true).map_err(|error| Box::new(error) as Box<dyn std::error::Error>)?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 800.0])
            .with_title("SpongeNotes"),
        ..Default::default()
    };
    eframe::run_native(
        "SpongeNotes",
        options,
        Box::new(move |cc| {
            let app = SpongeNotesApp::new(cc, startup, render_state);
            Ok(Box::new(app))
        }),
    )
    .map_err(|error| Box::new(error) as Box<dyn std::error::Error>)
}

fn parse_startup() -> Startup {
    let mut folder = std::env::var_os("SPONGENOTES_FOLDER")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join("spongenotes")))
        .unwrap_or_else(|| PathBuf::from("spongenotes"));
    let mut note = None;
    let mut journal = false;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--folder" => {
                if let Some(value) = arguments.next() {
                    folder = PathBuf::from(value);
                }
            }
            "--note" => note = arguments.next(),
            "--journal" => journal = true,
            "-h" | "--help" => {
                println!("Usage: spongenotes [--folder PATH] [--note NAME] [--journal]");
                std::process::exit(0);
            }
            _ if argument.starts_with("--folder=") => {
                folder = PathBuf::from(&argument["--folder=".len()..]);
            }
            _ => {
                eprintln!("Unknown argument: {argument}; use --help for usage");
            }
        }
    }
    Startup {
        folder,
        note,
        journal,
    }
}
