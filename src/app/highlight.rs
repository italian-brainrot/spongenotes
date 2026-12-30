use std::sync::Arc;

use egui::{
    Color32, FontId, Galley, Ui,
    text::{LayoutJob, TextFormat},
};
use syntect::{
    easy::HighlightLines,
    highlighting::{Theme, ThemeSet},
    parsing::{SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

/// Syntax highlighter shared by the Markdown editor and code blocks.
pub struct Highlighter {
    syntax_set: SyntaxSet,
    themes: ThemeSet,
}

impl Highlighter {
    pub fn new() -> Self {
        Self {
            syntax_set: SyntaxSet::load_defaults_newlines(),
            themes: ThemeSet::load_defaults(),
        }
    }

    pub fn markdown(&self, source: &str, dark: bool) -> LayoutJob {
        let syntax = self
            .syntax_set
            .find_syntax_by_extension("md")
            .or_else(|| self.syntax_set.find_syntax_by_name("Markdown"))
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text());
        self.highlight(source, syntax, dark)
    }

    pub fn code(&self, source: &str, language: Option<&str>, dark: bool) -> LayoutJob {
        let syntax = language
            .and_then(|language| self.syntax_set.find_syntax_by_token(language))
            .or_else(|| {
                language.and_then(|language| self.syntax_set.find_syntax_by_extension(language))
            })
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text());
        self.highlight(source, syntax, dark)
    }

    fn highlight(&self, source: &str, syntax: &SyntaxReference, dark: bool) -> LayoutJob {
        let theme_name = if dark {
            "base16-ocean.dark"
        } else {
            "InspiredGitHub"
        };
        let theme = self
            .themes
            .themes
            .get(theme_name)
            .or_else(|| self.themes.themes.get("base16-ocean.dark"))
            .unwrap_or_else(|| {
                self.themes
                    .themes
                    .values()
                    .next()
                    .expect("syntect ships themes")
            });
        self.highlight_with_theme(source, syntax, theme)
    }

    fn highlight_with_theme(
        &self,
        source: &str,
        syntax: &SyntaxReference,
        theme: &Theme,
    ) -> LayoutJob {
        let mut highlighter = HighlightLines::new(syntax, theme);
        let mut job = LayoutJob::default();
        let font_id = FontId::monospace(14.0);
        for line in LinesWithEndings::from(source) {
            let ranges = highlighter
                .highlight_line(line, &self.syntax_set)
                .unwrap_or_else(|_| vec![(syntect::highlighting::Style::default(), line)]);
            for (style, text) in ranges {
                let color =
                    Color32::from_rgb(style.foreground.r, style.foreground.g, style.foreground.b);
                job.append(
                    text,
                    0.0,
                    TextFormat {
                        font_id: font_id.clone(),
                        color,
                        ..Default::default()
                    },
                );
            }
        }
        if source.is_empty() {
            job.append(" ", 0.0, TextFormat::simple(font_id, Color32::LIGHT_GRAY));
        }
        job
    }
}

/// Caches the most recent editor layout job. TextEdit calls its layouter on
/// every frame, so avoiding a full Markdown parse/highlight on hover is important.
pub struct EditorLayoutCache {
    source: String,
    job: LayoutJob,
    dark: bool,
}

impl EditorLayoutCache {
    pub fn new(dark: bool) -> Self {
        Self {
            source: String::new(),
            job: LayoutJob::default(),
            dark,
        }
    }

    pub fn layout(
        &mut self,
        highlighter: &Highlighter,
        ui: &Ui,
        source: &str,
        wrap_width: f32,
        dark: bool,
    ) -> Arc<Galley> {
        if self.source != source || self.dark != dark || self.job.sections.is_empty() {
            self.source.clear();
            self.source.push_str(source);
            self.job = highlighter.markdown(source, dark);
            self.dark = dark;
        }
        let mut job = self.job.clone();
        job.wrap.max_width = wrap_width;
        job.keep_trailing_whitespace = true;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    }
}
