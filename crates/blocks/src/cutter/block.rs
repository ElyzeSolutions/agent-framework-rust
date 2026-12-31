//! Reads one line and says where it belongs: to the open block, or to a new one.
//!
//! This follows the block rules of `CommonMark` and the tables of GitHub. It knows the open quotes, items and the
//! open leaf (text, table or fence), because only with them it is certain that a line starts a new block for
//! everybody who draws the text.

use serde::{Deserialize, Serialize};

use super::fence::Fence;
use super::line::{self, Cursor};
use super::list::Marker;
use super::table;
use crate::{Kind, Rules};

/// Deeper signs are text. Without a limit, each line could cost as much as the deepest line before it.
const DEPTH: usize = 100;

/// Something that has other blocks inside it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Container {
    Quote,
    /// Lines with this many columns before their text belong to the item. An empty item has only its sign.
    Item {
        width: usize,
        empty: bool,
    },
}

/// The innermost thing that can go on in the next line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Leaf {
    #[default]
    Closed,
    /// A paragraph. `cells` counts the cells of its last line, which can be the head of a table. Without a pipe sign
    /// at its start, such a table stays a part of the paragraph.
    Text {
        cells: usize,
        pipe: bool,
    },
    Table,
    Fence(Fence),
}

/// What is open after a line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Scene {
    containers: Vec<Container>,
    pub(super) leaf: Leaf,
    top: Option<Kind>,
}

/// Whether a line starts a new block.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Start {
    /// It belongs to the open block.
    Same,
    /// It is the separator of a table that started in the line before.
    Table,
    New {
        kind: Kind,
        name: Option<String>,
        defines: Vec<String>,
    },
}

/// The innermost content of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Content {
    /// Text of a paragraph. `at` is its place in the line. `fresh` means that the paragraph starts here.
    Text {
        at: usize,
        fresh: bool,
        pipe: bool,
    },
    /// A line that is complete in itself: a heading, a row, a line of code.
    Line,
    FenceOpens,
    FenceInside,
    FenceCloses,
    /// Only the signs of a quote.
    Nothing,
}

/// What a line means.
#[derive(Debug)]
pub(super) struct Reading {
    pub(super) start: Start,
    pub(super) content: Content,
    /// A list item starts in this line, at any depth.
    pub(super) item: bool,
    /// What is open after this line.
    pub(super) scene: Scene,
}

/// The innermost content, with all that the search knows about it.
enum Found {
    Continues,
    Underline,
    Separator,
    Row,
    Heading,
    Rule,
    Fence(Fence, Option<String>),
    Code,
    Text,
    Nothing,
}

impl Scene {
    /// Whether the open block is a fence, so that each line belongs to it until the fence closes.
    pub(super) fn is_fence(&self) -> bool {
        self.containers.is_empty() && matches!(self.leaf, Leaf::Fence(_))
    }

    /// Whether a fence with a registered name is open, at any depth.
    pub(super) fn holds(&self) -> bool {
        matches!(&self.leaf, Leaf::Fence(fence) if fence.whole)
    }

    /// Whether the last line can be the head of a table.
    pub(super) fn has_head(&self) -> bool {
        matches!(self.leaf, Leaf::Text { cells, .. } if cells > 0)
    }

    /// A line with nothing in it.
    pub(super) fn blank(&mut self) {
        if self.is_fence() {
            return;
        }
        let ends = |container: &Container| {
            matches!(
                container,
                Container::Quote | Container::Item { empty: true, .. }
            )
        };
        if let Some(at) = self.containers.iter().position(ends) {
            self.containers.truncate(at);
            self.leaf = Leaf::Closed;
        } else if !matches!(self.leaf, Leaf::Fence(_)) {
            self.leaf = Leaf::Closed;
        }
        self.top = self
            .top
            .filter(|kind| matches!(kind, Kind::List | Kind::Code));
    }

    /// Reads a line that is not blank. It changes nothing, so it can also read the first part of a line.
    pub(super) fn read(&self, line: &str, rules: &Rules) -> Reading {
        let line = line.trim_end_matches(['\n', '\r']);
        let mut cursor = Cursor::new(line);
        let mut containers = self.matching(&mut cursor);
        let matched = containers.len();
        let all = matched == self.containers.len();

        if line::is_blank(cursor.text()) {
            return self.only_signs(containers);
        }
        if all && let Leaf::Fence(fence) = &self.leaf {
            let closes = cursor.indent() < 4 && fence.closes(cursor.text());
            let content = if closes {
                Content::FenceCloses
            } else {
                Content::FenceInside
            };
            let leaf = if closes {
                Leaf::Closed
            } else {
                self.leaf.clone()
            };
            let top = self.top.filter(|_| !(closes && containers.is_empty()));
            let scene = Self {
                containers,
                leaf,
                top,
            };
            return Reading {
                start: Start::Same,
                content,
                item: false,
                scene,
            };
        }

        let mut item = false;
        let found = loop {
            let opened = containers.len() > matched;
            let text = cursor.text();
            let continues = !opened && matches!(self.leaf, Leaf::Text { .. });
            let direct = continues && all;
            if cursor.indent() >= 4 {
                break if continues {
                    Found::Continues
                } else {
                    Found::Code
                };
            }
            if text.starts_with('>') && containers.len() < DEPTH {
                cursor.skip_marker(1);
                cursor.skip(cursor.indent().min(1));
                containers.push(Container::Quote);
                if line::is_blank(cursor.text()) {
                    break Found::Nothing;
                }
                continue;
            }
            if line::is_heading(text) {
                break Found::Heading;
            }
            if let Some((fence, name)) = Fence::open(text, rules) {
                break Found::Fence(fence, name);
            }
            if direct && line::is_underline(text) {
                break Found::Underline;
            }
            if line::is_rule(text) {
                break Found::Rule;
            }
            if let Some(marker) = Marker::read(text)
                && (!direct || marker.interrupts)
                && containers.len() < DEPTH
            {
                containers.push(open_item(&mut cursor, &marker));
                item = true;
                if marker.empty {
                    break Found::Nothing;
                }
                continue;
            }
            if direct && self.is_separator(text) {
                break Found::Separator;
            }
            if !opened && all && self.leaf == Leaf::Table {
                break Found::Row;
            }
            break if continues {
                Found::Continues
            } else {
                Found::Text
            };
        };
        self.reading(found, containers, matched, item, &cursor)
    }

    /// The open containers that this line belongs to.
    fn matching(&self, cursor: &mut Cursor<'_>) -> Vec<Container> {
        let mut matching = Vec::with_capacity(self.containers.len());
        for container in &self.containers {
            // An empty line in a quote belongs to all items that have something in them.
            let blank = cursor.text().is_empty();
            match container {
                Container::Item { empty: false, .. } if blank => matching.push(container.clone()),
                Container::Item { width, .. } if !blank && cursor.indent() >= *width => {
                    cursor.skip(*width);
                    matching.push(Container::Item {
                        width: *width,
                        empty: false,
                    });
                }
                Container::Quote if cursor.indent() < 4 && cursor.text().starts_with('>') => {
                    cursor.skip_marker(1);
                    cursor.skip(cursor.indent().min(1));
                    matching.push(Container::Quote);
                }
                _ => break,
            }
        }
        matching
    }

    /// A line with only the signs of the open quotes is an empty line inside them.
    fn only_signs(&self, containers: Vec<Container>) -> Reading {
        let stays =
            containers.len() == self.containers.len() && matches!(self.leaf, Leaf::Fence(_));
        let leaf = if stays {
            self.leaf.clone()
        } else {
            Leaf::Closed
        };
        let scene = Self {
            containers,
            leaf,
            top: self.top,
        };
        Reading {
            start: Start::Same,
            content: Content::Nothing,
            item: false,
            scene,
        }
    }

    fn is_separator(&self, text: &str) -> bool {
        matches!(self.leaf, Leaf::Text { cells, .. } if cells > 0 && table::separator(text) == Some(cells))
    }

    fn reading(
        &self,
        found: Found,
        containers: Vec<Container>,
        matched: usize,
        item: bool,
        cursor: &Cursor<'_>,
    ) -> Reading {
        let text = cursor.text();
        let pipe = text.starts_with('|');
        let all = matched == self.containers.len();
        let start = self.start(&found, &containers, matched, text);
        // Text without the signs of its quote cannot be the head of a table.
        let lazy = matches!(found, Found::Continues) && !all;
        let head = !lazy && cursor.indent() < 4;
        let words = Leaf::Text {
            cells: if head { table::cells(text) } else { 0 },
            pipe: head && pipe,
        };
        let at = cursor.text_at();
        let (leaf, content) = match found {
            Found::Continues => (
                words,
                Content::Text {
                    at,
                    fresh: false,
                    pipe: head && pipe,
                },
            ),
            Found::Text
                if matches!(
                    start,
                    Start::New {
                        kind: Kind::Definition,
                        ..
                    }
                ) =>
            {
                (Leaf::Closed, Content::Line)
            }
            Found::Text => (
                words,
                Content::Text {
                    at,
                    fresh: true,
                    pipe: head && pipe,
                },
            ),
            Found::Separator | Found::Row => (Leaf::Table, Content::Line),
            Found::Fence(fence, _) => (Leaf::Fence(fence), Content::FenceOpens),
            Found::Underline | Found::Heading | Found::Rule | Found::Code => {
                (Leaf::Closed, Content::Line)
            }
            Found::Nothing => (
                Leaf::Closed,
                if item {
                    Content::Line
                } else {
                    Content::Nothing
                },
            ),
        };
        let containers = if lazy {
            self.containers.clone()
        } else {
            containers
        };
        let top = match &start {
            Start::Same => self.top,
            Start::Table => Some(Kind::Table),
            Start::New { kind, .. } => Some(*kind)
                .filter(|kind| !matches!(kind, Kind::Heading | Kind::Rule | Kind::Definition)),
        };
        Reading {
            start,
            content,
            item,
            scene: Self {
                containers,
                leaf,
                top,
            },
        }
    }

    /// Whether the line starts a new block, and which one.
    fn start(&self, found: &Found, containers: &[Container], matched: usize, text: &str) -> Start {
        let new = |kind| Start::New {
            kind,
            name: None,
            defines: Vec::new(),
        };
        if matched > 0 {
            return Start::Same;
        }
        match containers.first() {
            Some(Container::Item { .. }) if self.top == Some(Kind::List) => return Start::Same,
            Some(Container::Item { .. }) => return new(Kind::List),
            Some(Container::Quote) => return new(Kind::Quote),
            None => {}
        }
        match found {
            Found::Separator if matches!(self.leaf, Leaf::Text { pipe: true, .. }) => Start::Table,
            Found::Heading => new(Kind::Heading),
            Found::Rule => new(Kind::Rule),
            Found::Code if self.top == Some(Kind::Code) => Start::Same,
            Found::Code => new(Kind::Code),
            Found::Fence(fence, name) => {
                let kind = if fence.whole { Kind::Whole } else { Kind::Code };
                Start::New {
                    kind,
                    name: name.clone(),
                    defines: Vec::new(),
                }
            }
            Found::Text => match line::definition(text) {
                Some(label) => Start::New {
                    kind: Kind::Definition,
                    name: None,
                    defines: vec![label.trim().to_owned()],
                },
                // Text after a heading with a line below it.
                None if self.top == Some(Kind::Paragraph) => Start::Same,
                None => new(Kind::Paragraph),
            },
            Found::Continues
            | Found::Underline
            | Found::Separator
            | Found::Row
            | Found::Nothing => Start::Same,
        }
    }
}

/// Goes over the sign of an item and the space after it.
fn open_item(cursor: &mut Cursor<'_>, marker: &Marker) -> Container {
    let before = cursor.indent();
    cursor.skip_marker(marker.length);
    // More than four columns are one space and then code.
    let space = if marker.empty || cursor.indent() > 4 {
        1
    } else {
        cursor.indent()
    };
    cursor.skip(space);
    Container::Item {
        width: before + marker.length + space,
        empty: marker.empty,
    }
}
