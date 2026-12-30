//! Markdown parsing into a small, UI-independent document tree.
//!
//! The parser uses `markdown-rs`; the tree intentionally contains only the
//! constructs SpongeNotes renders. Raw HTML is retained as text and is never
//! executed by the desktop application.

use std::collections::HashMap;

use markdown::{
    ParseOptions,
    mdast::{self, Node},
};

use crate::{Error, Result, store::validate_note_name};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        inlines: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    Code {
        language: Option<String>,
        source: String,
    },
    Math {
        source: String,
        display: bool,
    },
    List {
        ordered: bool,
        start: u32,
        items: Vec<ListItem>,
    },
    Quote(Vec<Block>),
    Table {
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
    Html(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    NoteLink {
        target: String,
        label: String,
    },
    Link {
        destination: String,
        label: Vec<Inline>,
    },
    Image {
        alt: String,
        destination: String,
        title: Option<String>,
    },
    Code(String),
    Math(String),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Strikethrough(Vec<Inline>),
    Break,
    Html(String),
    Footnote(String),
}

type Definitions = HashMap<String, (String, Option<String>)>;

impl Document {
    pub fn parse(source: &str) -> Result<Self> {
        let mut options = ParseOptions::default();
        options.constructs.gfm_autolink_literal = true;
        options.constructs.gfm_strikethrough = true;
        options.constructs.gfm_table = true;
        options.constructs.gfm_task_list_item = true;
        options.constructs.math_flow = true;
        options.constructs.math_text = true;
        let tree = markdown::to_mdast(source, &options)
            .map_err(|error| Error::Markdown(error.to_string()))?;
        let Node::Root(root) = tree else {
            return Ok(Self::default());
        };
        let definitions = collect_definitions(&root.children);
        let blocks = convert_blocks(&root.children, &definitions, source);
        Ok(Self { blocks })
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.iter().all(|block| match block {
            Block::Paragraph(inlines) => inlines.iter().all(Inline::is_empty),
            Block::Heading { inlines, .. } => inlines.iter().all(Inline::is_empty),
            Block::Code { source, .. } | Block::Math { source, .. } => source.trim().is_empty(),
            Block::List { items, .. } => items.iter().all(|item| {
                item.blocks
                    .iter()
                    .all(|block| matches!(block, Block::Paragraph(inlines) if inlines.is_empty()))
            }),
            Block::Quote(blocks) => blocks
                .iter()
                .all(|block| matches!(block, Block::Paragraph(inlines) if inlines.is_empty())),
            Block::Table { rows } => rows.iter().flatten().flatten().all(Inline::is_empty),
            Block::Rule | Block::Html(_) => false,
        })
    }

    /// Collect internal note targets, including both wiki links and #name links.
    pub fn note_links(&self) -> Vec<String> {
        let mut links = Vec::new();
        for block in &self.blocks {
            collect_block_links(block, &mut links);
        }
        links.sort();
        links.dedup();
        links
    }
}

impl Inline {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Text(text) | Self::Code(text) | Self::Math(text) | Self::Html(text) => {
                text.trim().is_empty()
            }
            Self::NoteLink { label, .. } => label.trim().is_empty(),
            Self::Link { label, .. }
            | Self::Strong(label)
            | Self::Emphasis(label)
            | Self::Strikethrough(label) => label.iter().all(Self::is_empty),
            Self::Image { alt, .. } => alt.trim().is_empty(),
            Self::Break | Self::Footnote(_) => false,
        }
    }

    pub fn plain_text(&self) -> String {
        match self {
            Self::Text(text) | Self::Code(text) | Self::Math(text) | Self::Html(text) => {
                text.clone()
            }
            Self::NoteLink { label, .. } => label.clone(),
            Self::Link { label, .. }
            | Self::Strong(label)
            | Self::Emphasis(label)
            | Self::Strikethrough(label) => label.iter().map(Self::plain_text).collect(),
            Self::Image { alt, .. } => alt.clone(),
            Self::Break => "\n".to_owned(),
            Self::Footnote(label) => format!("[^{label}]"),
        }
    }
}

fn collect_definitions(nodes: &[Node]) -> Definitions {
    let mut definitions = HashMap::new();
    for node in nodes {
        if let Node::Definition(definition) = node {
            definitions.insert(
                definition.identifier.to_lowercase(),
                (definition.url.clone(), definition.title.clone()),
            );
        }
    }
    definitions
}

fn convert_blocks(nodes: &[Node], definitions: &Definitions, source: &str) -> Vec<Block> {
    nodes
        .iter()
        .filter_map(|node| convert_block(node, definitions, source))
        .collect()
}

fn convert_block(node: &Node, definitions: &Definitions, source: &str) -> Option<Block> {
    match node {
        Node::Paragraph(paragraph) => {
            if let Some(math) = standalone_display_math(paragraph, source) {
                Some(Block::Math {
                    source: math.value.clone(),
                    display: true,
                })
            } else {
                Some(Block::Paragraph(convert_inlines(
                    &paragraph.children,
                    definitions,
                )))
            }
        }
        Node::Heading(heading) => Some(Block::Heading {
            level: heading.depth,
            inlines: convert_inlines(&heading.children, definitions),
        }),
        Node::Code(code) => Some(Block::Code {
            language: code.lang.clone(),
            source: code.value.clone(),
        }),
        Node::Math(math) => Some(Block::Math {
            source: math.value.clone(),
            display: true,
        }),
        Node::List(list) => {
            let items = list
                .children
                .iter()
                .filter_map(|node| {
                    let Node::ListItem(item) = node else {
                        return None;
                    };
                    Some(ListItem {
                        checked: item.checked,
                        blocks: convert_blocks(&item.children, definitions, source),
                    })
                })
                .collect();
            Some(Block::List {
                ordered: list.ordered,
                start: list.start.unwrap_or(1),
                items,
            })
        }
        Node::Blockquote(quote) => Some(Block::Quote(convert_blocks(
            &quote.children,
            definitions,
            source,
        ))),
        Node::Table(table) => {
            let rows = table
                .children
                .iter()
                .filter_map(|node| {
                    let Node::TableRow(row) = node else {
                        return None;
                    };
                    Some(
                        row.children
                            .iter()
                            .filter_map(|node| {
                                let Node::TableCell(cell) = node else {
                                    return None;
                                };
                                Some(convert_inlines(&cell.children, definitions))
                            })
                            .collect(),
                    )
                })
                .collect();
            Some(Block::Table { rows })
        }
        Node::ThematicBreak(_) => Some(Block::Rule),
        Node::Html(html) => Some(Block::Html(html.value.clone())),
        Node::FootnoteDefinition(definition) => Some(Block::Quote(convert_blocks(
            &definition.children,
            definitions,
            source,
        ))),
        Node::Text(text) => Some(Block::Paragraph(parse_text_links(&text.value))),
        Node::Definition(_) => None,
        // Unsupported MDX/frontmatter constructs are shown as source text,
        // never evaluated. Normal CommonMark notes do not take this path.
        other => Some(Block::Paragraph(vec![Inline::Html(format!("{other:?}"))])),
    }
}

fn standalone_display_math<'a>(
    paragraph: &'a mdast::Paragraph,
    source: &str,
) -> Option<&'a mdast::InlineMath> {
    let [Node::InlineMath(math)] = paragraph.children.as_slice() else {
        return None;
    };
    let position = math.position.as_ref()?;
    let delimiters = source.get(position.start.offset..position.end.offset)?;
    (delimiters.starts_with("$$") && delimiters.ends_with("$$") && delimiters.len() >= 4)
        .then_some(math)
}

fn convert_inlines(nodes: &[Node], definitions: &Definitions) -> Vec<Inline> {
    let mut result = Vec::new();
    for node in nodes {
        match node {
            Node::Text(text) => result.extend(parse_text_links(&text.value)),
            Node::InlineCode(code) => result.push(Inline::Code(code.value.clone())),
            Node::InlineMath(math) => result.push(Inline::Math(math.value.clone())),
            Node::Break(_) => result.push(Inline::Break),
            Node::Strong(strong) => result.push(Inline::Strong(convert_inlines(
                &strong.children,
                definitions,
            ))),
            Node::Emphasis(emphasis) => result.push(Inline::Emphasis(convert_inlines(
                &emphasis.children,
                definitions,
            ))),
            Node::Delete(delete) => result.push(Inline::Strikethrough(convert_inlines(
                &delete.children,
                definitions,
            ))),
            Node::Link(link) => result.push(inline_link(
                &link.url,
                convert_inlines(&link.children, definitions),
            )),
            Node::LinkReference(reference) => {
                if let Some((destination, _)) =
                    definitions.get(&reference.identifier.to_lowercase())
                {
                    result.push(inline_link(
                        destination,
                        convert_inlines(&reference.children, definitions),
                    ));
                } else {
                    result.push(Inline::Text(format!(
                        "[{}][{}]",
                        plain_inlines(&convert_inlines(&reference.children, definitions)),
                        reference.identifier
                    )));
                }
            }
            Node::Image(image) => result.push(Inline::Image {
                alt: image.alt.clone(),
                destination: image.url.clone(),
                title: image.title.clone(),
            }),
            Node::ImageReference(reference) => {
                if let Some((destination, title)) =
                    definitions.get(&reference.identifier.to_lowercase())
                {
                    result.push(Inline::Image {
                        alt: reference.alt.clone(),
                        destination: destination.clone(),
                        title: title.clone(),
                    });
                } else {
                    result.push(Inline::Text(format!(
                        "![{}][{}]",
                        reference.alt, reference.identifier
                    )));
                }
            }
            Node::Html(html) => result.push(Inline::Html(html.value.clone())),
            Node::FootnoteReference(reference) => {
                result.push(Inline::Footnote(reference.identifier.clone()))
            }
            // Keep unsupported inline source visible rather than silently
            // losing user content.
            other => result.push(Inline::Html(format!("{other:?}"))),
        }
    }
    result
}

fn inline_link(destination: &str, label: Vec<Inline>) -> Inline {
    if let Some(target) = destination.strip_prefix("note:")
        && validate_note_name(target).is_ok()
    {
        return Inline::NoteLink {
            target: target.to_owned(),
            label: plain_inlines(&label),
        };
    }
    if let Some(target) = destination.strip_prefix('#')
        && validate_note_name(target).is_ok()
    {
        return Inline::NoteLink {
            target: target.to_owned(),
            label: plain_inlines(&label),
        };
    }
    Inline::Link {
        destination: destination.to_owned(),
        label,
    }
}

fn plain_inlines(inlines: &[Inline]) -> String {
    inlines.iter().map(Inline::plain_text).collect()
}

/// Parse the two internal link spellings accepted by SpongeNotes:
/// `[[note name]]` (optionally `[[note name|label]]`) and `#note_name`.
fn parse_text_links(text: &str) -> Vec<Inline> {
    let mut result = Vec::new();
    let mut plain_start = 0;
    let mut cursor = 0;
    while cursor < text.len() {
        let rest = &text[cursor..];
        let (width, inline) = if rest.starts_with("[[") && !is_escaped(text, cursor) {
            if let Some(end) = rest[2..].find("]]") {
                let end = cursor + 2 + end;
                let inside = &text[cursor + 2..end];
                let (target, label) = inside
                    .split_once('|')
                    .map(|(target, label)| (target.trim(), label.trim()))
                    .unwrap_or((inside.trim(), inside.trim()));
                if validate_note_name(target).is_ok() && !label.is_empty() {
                    let width = end + 2 - cursor;
                    (
                        width,
                        Inline::NoteLink {
                            target: target.to_owned(),
                            label: label.to_owned(),
                        },
                    )
                } else {
                    (0, Inline::Text(String::new()))
                }
            } else {
                (0, Inline::Text(String::new()))
            }
        } else if rest.starts_with('#')
            && !is_escaped(text, cursor)
            && valid_hash_boundary(text, cursor)
        {
            let target_end = rest
                .char_indices()
                .skip(1)
                .find_map(|(index, character)| {
                    if character.is_whitespace()
                        || matches!(
                            character,
                            '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}'
                        )
                    {
                        Some(index)
                    } else {
                        None
                    }
                })
                .unwrap_or(rest.len());
            let target = &rest[1..target_end];
            if validate_note_name(target).is_ok() {
                (
                    target_end,
                    Inline::NoteLink {
                        target: target.to_owned(),
                        label: rest[..target_end].to_owned(),
                    },
                )
            } else {
                (0, Inline::Text(String::new()))
            }
        } else {
            (0, Inline::Text(String::new()))
        };

        if width > 0 {
            if plain_start < cursor {
                result.push(Inline::Text(text[plain_start..cursor].to_owned()));
            }
            result.push(inline);
            cursor += width;
            plain_start = cursor;
        } else {
            let character = rest.chars().next().expect("cursor is in bounds");
            cursor += character.len_utf8();
        }
    }
    if plain_start < text.len() {
        result.push(Inline::Text(text[plain_start..].to_owned()));
    }
    if result.is_empty() && !text.is_empty() {
        result.push(Inline::Text(text.to_owned()));
    }
    result
}

fn is_escaped(text: &str, index: usize) -> bool {
    text[..index].ends_with('\\')
}

fn valid_hash_boundary(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let previous = text[..index].chars().next_back();
    previous.is_some_and(|character| {
        character.is_whitespace() || matches!(character, '(' | '[' | '{' | '>')
    })
}

fn collect_block_links(block: &Block, output: &mut Vec<String>) {
    match block {
        Block::Heading { inlines, .. } | Block::Paragraph(inlines) => {
            collect_inline_links(inlines, output)
        }
        Block::List { items, .. } => {
            for item in items {
                for block in &item.blocks {
                    collect_block_links(block, output);
                }
            }
        }
        Block::Quote(blocks) => {
            for block in blocks {
                collect_block_links(block, output);
            }
        }
        Block::Table { rows } => {
            for row in rows {
                for cell in row {
                    collect_inline_links(cell, output);
                }
            }
        }
        Block::Code { .. } | Block::Math { .. } | Block::Rule | Block::Html(_) => {}
    }
}

fn collect_inline_links(inlines: &[Inline], output: &mut Vec<String>) {
    for inline in inlines {
        match inline {
            Inline::NoteLink { target, .. } => output.push(target.clone()),
            Inline::Link { label, .. }
            | Inline::Strong(label)
            | Inline::Emphasis(label)
            | Inline::Strikethrough(label) => collect_inline_links(label, output),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_mark_gfm_and_math() {
        let document = Document::parse(
            "# Hello\n\n**bold** and *italic*\n\n- [x] done\n\n```rust\nfn main() {}\n```\n\n$$\\frac{1}{2}$$",
        )
        .unwrap();
        assert!(matches!(
            document.blocks[0],
            Block::Heading { level: 1, .. }
        ));
        assert!(document.blocks.iter().any(|block| matches!(block, Block::Code { language: Some(language), .. } if language == "rust")));
        assert!(
            document
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Math { display: true, .. }))
        );
        assert!(document.blocks.iter().any(
            |block| matches!(block, Block::List { items, .. } if items[0].checked == Some(true))
        ));
    }

    #[test]
    fn recognizes_internal_links() {
        let document =
            Document::parse("See [[my note]] and #other_note or [[target|label]].").unwrap();
        assert_eq!(
            document.note_links(),
            vec!["my note", "other_note", "target"]
        );
        let Block::Paragraph(inlines) = &document.blocks[0] else {
            panic!("expected paragraph")
        };
        assert!(inlines.iter().any(
            |inline| matches!(inline, Inline::NoteLink { target, .. } if target == "my note")
        ));
    }

    #[test]
    fn headings_are_not_hash_links() {
        let document = Document::parse("# Heading\n\nText #linked").unwrap();
        assert_eq!(document.note_links(), vec!["linked"]);
        assert!(matches!(document.blocks[0], Block::Heading { .. }));
    }
}
