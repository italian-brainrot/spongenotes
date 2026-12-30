use std::collections::HashMap;

use egui::{Pos2, Sense, Ui, Vec2};
use latex_rust::{
    Color, Dim, EguiOptions, MathBox, MathFont, layout_with_em_size_pt, parser::parse, shapes,
};

use crate::{Error, Result};

#[derive(Hash, PartialEq, Eq)]
struct MathKey {
    source: String,
    display: bool,
    dark: bool,
}

struct CachedMath {
    tree: MathBox,
    size: Vec2,
}

/// Native LaTeX rendering with a small cache for parsed and laid-out formulas.
pub struct MathRenderer {
    font: MathFont,
    cache: HashMap<MathKey, std::result::Result<CachedMath, String>>,
}

impl MathRenderer {
    pub fn new() -> Result<Self> {
        let font = MathFont::stix_two_math().map_err(|error| Error::Latex(error.to_string()))?;
        Ok(Self {
            font,
            cache: HashMap::new(),
        })
    }

    pub fn paint(&mut self, ui: &mut Ui, source: &str, display: bool, dark: bool) -> Result<()> {
        if source.trim().is_empty() {
            return Ok(());
        }
        let key = MathKey {
            source: source.to_owned(),
            display,
            dark,
        };
        let font_size = if display { 20 } else { 17 };
        let color = if dark {
            Color::rgb(224, 231, 255)
        } else {
            Color::rgb(32, 32, 32)
        };
        let options = EguiOptions {
            font_size_pt: Dim::from_i64(font_size),
            color,
            display,
        };
        let ppp = ui.ctx().pixels_per_point().max(0.1);

        // Split the borrows so the cached tree can be borrowed while the font
        // and painter remain available.
        let Self { font, cache } = self;
        let cached = cache
            .entry(key)
            .or_insert_with(|| Self::build(font, source, display, &options))
            .as_ref()
            .map_err(|error| Error::Latex(error.clone()))?;
        let size = cached.size;
        let (rect, _response) = ui.allocate_exact_size(size, Sense::hover());
        // Paint through the same painter so clipping and the current layer are
        // respected.
        let (primitives, _) = shapes(&cached.tree, font, &options, rect.min, ppp)
            .map_err(|error| Error::Latex(error.to_string()))?;
        ui.painter().extend(primitives);
        Ok(())
    }

    fn build(
        font: &MathFont,
        source: &str,
        display: bool,
        options: &EguiOptions,
    ) -> std::result::Result<CachedMath, String> {
        let ast = parse(source).map_err(|error| error.to_string())?;
        let style = if display {
            latex_rust::MathStyle::Display
        } else {
            latex_rust::MathStyle::Text
        };
        let tree = layout_with_em_size_pt(&ast, font, style, &options.font_size_pt)
            .map_err(|error| error.to_string())?;
        let (_, rect) =
            shapes(&tree, font, options, Pos2::ZERO, 1.0).map_err(|error| error.to_string())?;
        Ok(CachedMath {
            tree,
            size: rect.size().max(Vec2::splat(1.0)),
        })
    }
}
