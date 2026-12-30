use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use egui::{
    Align, Color32, FontSelection, Label, Pos2, Rect, RichText, Sense, Ui, Vec2, text::LayoutJob,
};

use crate::{
    NoteStore, Result,
    markdown::{Block, Document, Inline, ListItem},
};

use super::{
    highlight::{EditorLayoutCache, Highlighter},
    math::MathRenderer,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Edit,
    OpenNote(String),
    OpenUrl(String),
    OpenAsset(String),
    ResizeImage {
        note: String,
        asset: String,
        width: u32,
    },
}

pub struct RenderState {
    pub highlighter: Highlighter,
    pub editor_layout: EditorLayoutCache,
    math: MathRenderer,
    images: ImageCache,
    code_cache: HashMap<String, LayoutJob>,
    image_widths: HashMap<(String, String), f32>,
    resizing: Option<ResizeState>,
}

struct ResizeState {
    key: (String, String),
    width: f32,
}

impl RenderState {
    pub fn new(dark: bool) -> Result<Self> {
        Ok(Self {
            highlighter: Highlighter::new(),
            editor_layout: EditorLayoutCache::new(dark),
            math: MathRenderer::new()?,
            images: ImageCache::default(),
            code_cache: HashMap::new(),
            image_widths: HashMap::new(),
            resizing: None,
        })
    }

    pub fn editor_layout(
        &mut self,
        ui: &Ui,
        source: &str,
        wrap_width: f32,
        dark: bool,
    ) -> std::sync::Arc<egui::Galley> {
        self.editor_layout
            .layout(&self.highlighter, ui, source, wrap_width, dark)
    }
}

#[derive(Default)]
struct ImageCache {
    textures: HashMap<PathBuf, egui::TextureHandle>,
    failed: HashSet<PathBuf>,
}

impl ImageCache {
    fn texture(&mut self, ui: &Ui, store: &NoteStore, url: &str) -> Option<egui::TextureHandle> {
        let path = store.resolve_asset(url).ok()?;
        if let Some(texture) = self.textures.get(&path) {
            return Some(texture.clone());
        }
        if self.failed.contains(&path) {
            return None;
        }
        let loaded = (|| -> std::result::Result<egui::TextureHandle, String> {
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            let image = image::load_from_memory(&bytes).map_err(|error| error.to_string())?;
            let rgba = image.to_rgba8();
            let (width, height) = rgba.dimensions();
            let color = egui::ColorImage::from_rgba_unmultiplied(
                [width as usize, height as usize],
                rgba.as_raw(),
            );
            Ok(ui.ctx().load_texture(
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("note-image"),
                color,
                Default::default(),
            ))
        })();
        match loaded {
            Ok(texture) => {
                self.textures.insert(path, texture.clone());
                Some(texture)
            }
            Err(_) => {
                self.failed.insert(path);
                None
            }
        }
    }
}

#[derive(Clone, Copy)]
struct SpanStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    muted: bool,
    font_size: f32,
}

impl Default for SpanStyle {
    fn default() -> Self {
        Self {
            bold: false,
            italic: false,
            strike: false,
            code: false,
            muted: false,
            font_size: 16.0,
        }
    }
}

enum Span {
    Text {
        text: String,
        style: SpanStyle,
    },
    NoteLink {
        target: String,
        label: String,
        style: SpanStyle,
    },
    Link {
        destination: String,
        label: String,
        style: SpanStyle,
    },
    Image {
        alt: String,
        destination: String,
        title: Option<String>,
    },
    Math {
        source: String,
        display: bool,
    },
}

/// Render a parsed document and collect actions for the app to perform.
pub fn render_document(
    ui: &mut Ui,
    state: &mut RenderState,
    store: &NoteStore,
    note_name: &str,
    document: &Document,
    dark: bool,
    actions: &mut Vec<Action>,
) {
    render_blocks(ui, state, store, note_name, &document.blocks, dark, actions);
}

fn render_blocks(
    ui: &mut Ui,
    state: &mut RenderState,
    store: &NoteStore,
    note_name: &str,
    blocks: &[Block],
    dark: bool,
    actions: &mut Vec<Action>,
) {
    for (index, block) in blocks.iter().enumerate() {
        ui.push_id(index, |ui| {
            render_block(ui, state, store, note_name, block, dark, actions);
        });
    }
}

fn render_block(
    ui: &mut Ui,
    state: &mut RenderState,
    store: &NoteStore,
    note_name: &str,
    block: &Block,
    dark: bool,
    actions: &mut Vec<Action>,
) {
    match block {
        Block::Heading { level, inlines } => {
            ui.add_space(if *level == 1 { 12.0 } else { 8.0 });
            let style = SpanStyle {
                bold: true,
                font_size: match level {
                    1 => 28.0,
                    2 => 23.0,
                    3 => 20.0,
                    _ => 17.0,
                },
                ..Default::default()
            };
            render_inlines(ui, state, store, note_name, inlines, style, dark, actions);
        }
        Block::Paragraph(inlines) => {
            render_inlines(
                ui,
                state,
                store,
                note_name,
                inlines,
                SpanStyle::default(),
                dark,
                actions,
            );
            ui.add_space(5.0);
        }
        Block::Code { language, source } => {
            render_code_block(ui, state, language.as_deref(), source, dark, actions);
        }
        Block::Math { source, display } => {
            ui.vertical_centered(|ui| {
                if let Err(error) = state.math.paint(ui, source, *display, dark) {
                    ui.add(
                        Label::new(
                            RichText::new(source.clone())
                                .monospace()
                                .color(ui.visuals().warn_fg_color),
                        )
                        .selectable(true),
                    )
                    .on_hover_text(format!("LaTeX error: {error}"));
                }
            });
            ui.add_space(5.0);
        }
        Block::List {
            ordered,
            start,
            items,
        } => render_list(
            ui, state, store, note_name, *ordered, *start, items, dark, actions,
        ),
        Block::Quote(blocks) => {
            ui.indent(ui.id().with("quote"), |ui| {
                ui.separator();
                render_blocks(ui, state, store, note_name, blocks, dark, actions);
            });
        }
        Block::Table { rows } => render_table(ui, state, store, note_name, rows, dark, actions),
        Block::Rule => {
            ui.add_space(4.0);
            ui.separator();
        }
        Block::Html(source) => {
            let response = ui.add(
                Label::new(
                    RichText::new(source.clone())
                        .monospace()
                        .color(ui.visuals().weak_text_color()),
                )
                .selectable(true)
                .wrap(),
            );
            if response.clicked() && !response.dragged() {
                actions.push(Action::Edit);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inlines(
    ui: &mut Ui,
    state: &mut RenderState,
    store: &NoteStore,
    note_name: &str,
    inlines: &[Inline],
    style: SpanStyle,
    dark: bool,
    actions: &mut Vec<Action>,
) {
    let mut spans = Vec::new();
    flatten_inlines(inlines, style, &mut spans);
    ui.horizontal_wrapped(|ui| {
        render_spans(ui, state, store, note_name, spans, dark, actions);
    });
}

fn flatten_inlines(inlines: &[Inline], style: SpanStyle, output: &mut Vec<Span>) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => push_text(output, text.clone(), style),
            Inline::Code(text) => {
                let mut code_style = style;
                code_style.code = true;
                push_text(output, text.clone(), code_style);
            }
            Inline::Math(source) => output.push(Span::Math {
                source: source.clone(),
                display: false,
            }),
            Inline::NoteLink { target, label } => output.push(Span::NoteLink {
                target: target.clone(),
                label: label.clone(),
                style,
            }),
            Inline::Link { destination, label } => output.push(Span::Link {
                destination: destination.clone(),
                label: label.iter().map(Inline::plain_text).collect(),
                style,
            }),
            Inline::Image {
                alt,
                destination,
                title,
            } => output.push(Span::Image {
                alt: alt.clone(),
                destination: destination.clone(),
                title: title.clone(),
            }),
            Inline::Strong(children) => {
                let mut nested = style;
                nested.bold = true;
                flatten_inlines(children, nested, output);
            }
            Inline::Emphasis(children) => {
                let mut nested = style;
                nested.italic = true;
                flatten_inlines(children, nested, output);
            }
            Inline::Strikethrough(children) => {
                let mut nested = style;
                nested.strike = true;
                flatten_inlines(children, nested, output);
            }
            Inline::Break => push_text(output, "\n".to_owned(), style),
            Inline::Html(source) => {
                let mut nested = style;
                nested.muted = true;
                nested.code = true;
                push_text(output, source.clone(), nested);
            }
            Inline::Footnote(label) => push_text(output, format!("[^{label}]"), style),
        }
    }
}

fn push_text(output: &mut Vec<Span>, text: String, style: SpanStyle) {
    if let Some(Span::Text {
        text: previous,
        style: previous_style,
    }) = output.last_mut()
        && styles_equal(*previous_style, style)
    {
        previous.push_str(&text);
        return;
    }
    output.push(Span::Text { text, style });
}

fn styles_equal(a: SpanStyle, b: SpanStyle) -> bool {
    a.bold == b.bold
        && a.italic == b.italic
        && a.strike == b.strike
        && a.code == b.code
        && a.muted == b.muted
        && a.font_size == b.font_size
}

fn render_spans(
    ui: &mut Ui,
    state: &mut RenderState,
    store: &NoteStore,
    note_name: &str,
    spans: Vec<Span>,
    dark: bool,
    actions: &mut Vec<Action>,
) {
    let mut job = LayoutJob::default();
    let mut has_text = false;
    for span in spans {
        match span {
            Span::Text { text, style } => {
                append_text(ui, &mut job, &text, style);
                has_text = true;
            }
            Span::NoteLink {
                target,
                label,
                style,
            } => {
                flush_text(ui, &mut job, &mut has_text, actions);
                let response = ui.add(
                    Label::new(link_text(&label, style, ui))
                        .selectable(false)
                        .sense(Sense::click()),
                );
                if response.clicked() {
                    actions.push(Action::OpenNote(target.clone()));
                }
                response.on_hover_text(format!("Open note: {target}"));
            }
            Span::Link {
                destination,
                label,
                style,
            } => {
                flush_text(ui, &mut job, &mut has_text, actions);
                let response = ui.add(
                    Label::new(link_text(&label, style, ui))
                        .selectable(false)
                        .sense(Sense::click()),
                );
                if response.clicked() {
                    if destination.starts_with("assets/") || destination.starts_with("../assets/") {
                        actions.push(Action::OpenAsset(destination.clone()));
                    } else {
                        actions.push(Action::OpenUrl(destination.clone()));
                    }
                }
                response.on_hover_text(destination);
            }
            Span::Image {
                alt,
                destination,
                title,
            } => {
                flush_text(ui, &mut job, &mut has_text, actions);
                render_image(
                    ui,
                    state,
                    store,
                    note_name,
                    &alt,
                    &destination,
                    title.as_deref(),
                    actions,
                );
            }
            Span::Math { source, display } => {
                flush_text(ui, &mut job, &mut has_text, actions);
                if let Err(error) = state.math.paint(ui, &source, display, dark) {
                    ui.add(
                        Label::new(
                            RichText::new(source)
                                .monospace()
                                .color(ui.visuals().warn_fg_color),
                        )
                        .selectable(true),
                    )
                    .on_hover_text(format!("LaTeX error: {error}"));
                }
            }
        }
    }
    flush_text(ui, &mut job, &mut has_text, actions);
}

fn append_text(ui: &Ui, job: &mut LayoutJob, text: &str, style: SpanStyle) {
    let mut rich = RichText::new(text.to_owned())
        .size(style.font_size)
        .color(if style.muted {
            ui.visuals().weak_text_color()
        } else {
            ui.visuals().text_color()
        });
    if style.bold {
        rich = rich.strong();
    }
    if style.italic {
        rich = rich.italics();
    }
    if style.strike {
        rich = rich.strikethrough();
    }
    if style.code {
        rich = rich.monospace();
    }
    rich.append_to(job, ui.style(), FontSelection::Default, Align::BOTTOM);
}

fn link_text(label: &str, style: SpanStyle, ui: &Ui) -> RichText {
    let mut text = RichText::new(label.to_owned())
        .size(style.font_size)
        .color(ui.visuals().hyperlink_color)
        .underline();
    if style.bold {
        text = text.strong();
    }
    if style.italic {
        text = text.italics();
    }
    if style.code {
        text = text.monospace();
    }
    text
}

fn flush_text(ui: &mut Ui, job: &mut LayoutJob, has_text: &mut bool, actions: &mut Vec<Action>) {
    if !*has_text || job.text.is_empty() {
        return;
    }
    job.wrap.max_width = ui.available_width().max(20.0);
    job.keep_trailing_whitespace = true;
    let response = ui.add(Label::new(std::mem::take(job)).selectable(true).wrap());
    if response.clicked() && !response.dragged() {
        actions.push(Action::Edit);
    }
    *has_text = false;
}

fn render_code_block(
    ui: &mut Ui,
    state: &mut RenderState,
    language: Option<&str>,
    source: &str,
    dark: bool,
    actions: &mut Vec<Action>,
) {
    let key = format!("{dark}\0{}\0{source}", language.unwrap_or(""));
    let job = {
        let highlighter = &state.highlighter;
        let cache = &mut state.code_cache;
        cache
            .entry(key)
            .or_insert_with(|| highlighter.code(source, language, dark))
            .clone()
    };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(language.unwrap_or("text"))
                .small()
                .color(ui.visuals().weak_text_color()),
        );
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(source.to_owned());
        }
        if ui.button("Edit").clicked() {
            actions.push(Action::Edit);
        }
    });
    let mut job = job;
    job.wrap.max_width = ui.available_width().max(20.0);
    let response = ui.add(Label::new(job).selectable(true).wrap());
    if response.clicked() && !response.dragged() {
        actions.push(Action::Edit);
    }
    ui.add_space(7.0);
}

#[allow(clippy::too_many_arguments)]
fn render_list(
    ui: &mut Ui,
    state: &mut RenderState,
    store: &NoteStore,
    note_name: &str,
    ordered: bool,
    start: u32,
    items: &[ListItem],
    dark: bool,
    actions: &mut Vec<Action>,
) {
    for (index, item) in items.iter().enumerate() {
        ui.horizontal(|ui| {
            if let Some(checked) = item.checked {
                ui.label(if checked { "☑" } else { "☐" });
            } else if ordered {
                ui.label(format!("{}.", start + index as u32));
            } else {
                ui.label("•");
            }
        });
        ui.indent(ui.id().with(("list-item", index)), |ui| {
            render_blocks(ui, state, store, note_name, &item.blocks, dark, actions);
        });
    }
    ui.add_space(4.0);
}

fn render_table(
    ui: &mut Ui,
    state: &mut RenderState,
    store: &NoteStore,
    note_name: &str,
    rows: &[Vec<Vec<Inline>>],
    dark: bool,
    actions: &mut Vec<Action>,
) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return;
    }
    egui::Grid::new(ui.id().with("markdown-table"))
        .num_columns(columns)
        .striped(true)
        .show(ui, |ui| {
            for (row_index, row) in rows.iter().enumerate() {
                for cell in row {
                    render_inlines(
                        ui,
                        state,
                        store,
                        note_name,
                        cell,
                        SpanStyle::default(),
                        dark,
                        actions,
                    );
                }
                for _ in row.len()..columns {
                    ui.label("");
                }
                if row_index + 1 == rows.len() {
                    // Grid rows are already separated by its striped style.
                }
                ui.end_row();
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn render_image(
    ui: &mut Ui,
    state: &mut RenderState,
    store: &NoteStore,
    note_name: &str,
    alt: &str,
    destination: &str,
    title: Option<&str>,
    actions: &mut Vec<Action>,
) {
    let Some(texture) = state.images.texture(ui, store, destination) else {
        let response = ui.add(
            Label::new(
                RichText::new(if alt.is_empty() { destination } else { alt })
                    .color(ui.visuals().hyperlink_color)
                    .underline(),
            )
            .sense(Sense::click()),
        );
        if response.clicked() {
            actions.push(Action::OpenAsset(destination.to_owned()));
        }
        response.on_hover_text(format!("Image unavailable: {destination}"));
        return;
    };

    let key = (note_name.to_owned(), destination.to_owned());
    let texture_size = texture.size();
    let original_width = texture_size[0].max(1) as f32;
    let original_height = texture_size[1].max(1) as f32;
    let available_width = ui.available_width().clamp(80.0, 1_600.0);
    let width = state
        .image_widths
        .get(&key)
        .copied()
        .or_else(|| {
            store
                .image_width(note_name, destination)
                .map(|width| width as f32)
        })
        .unwrap_or(original_width)
        .clamp(32.0, available_width);
    let height = (width * original_height / original_width).clamp(32.0, 1_600.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    ui.painter().image(
        texture.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    if let Some(title) = title {
        response.clone().on_hover_text(title);
    }

    let handle_rect =
        Rect::from_center_size(rect.right_bottom() - Vec2::splat(9.0), Vec2::splat(18.0));
    let handle = ui.interact(
        handle_rect,
        ui.id().with(("resize-image", key.clone())),
        Sense::drag(),
    );
    ui.painter().circle_filled(
        handle_rect.center(),
        5.0,
        if handle.hovered() || handle.dragged() {
            ui.visuals().hyperlink_color
        } else {
            ui.visuals().weak_text_color()
        },
    );
    handle.clone().on_hover_text("Drag to resize image");

    if handle.dragged()
        && state
            .resizing
            .as_ref()
            .is_none_or(|resize| resize.key != key)
    {
        state.resizing = Some(ResizeState {
            key: key.clone(),
            width,
        });
    }
    let mut finished_width = None;
    if let Some(resize) = state.resizing.as_mut()
        && resize.key == key
    {
        if ui.input(|input| input.pointer.primary_down()) {
            let delta = ui.input(|input| input.pointer.delta().x);
            resize.width = (resize.width + delta).clamp(32.0, available_width);
            state.image_widths.insert(key.clone(), resize.width);
        } else {
            finished_width = Some(resize.width);
        }
    }
    if let Some(width) = finished_width {
        state.resizing = None;
        actions.push(Action::ResizeImage {
            note: note_name.to_owned(),
            asset: destination.to_owned(),
            width: width.round().clamp(1.0, 16_384.0) as u32,
        });
    } else if response.clicked() && !response.dragged() && state.resizing.is_none() {
        actions.push(Action::Edit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_markdown_math_code_links_and_images_headlessly() {
        let directory = tempfile::tempdir().unwrap();
        let store = NoteStore::create(directory.path(), "password").unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([255, 0, 0, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        let image_url = store.save_asset("pixel.png", png.get_ref()).unwrap();
        let source = format!(
            "# Hello\n\nText [[other note]] and $x^2$.\n\n```rust\nfn main() {{}}\n```\n\n$$\n\\frac{{1}}{{2}}\n$$\n\n![pixel]({image_url})"
        );
        let document = Document::parse(&source).unwrap();
        let mut state = RenderState::new(true).unwrap();
        let mut actions = Vec::new();
        egui::__run_test_ui(|ui| {
            render_document(
                ui,
                &mut state,
                &store,
                "test",
                &document,
                true,
                &mut actions,
            );
        });
    }
}
