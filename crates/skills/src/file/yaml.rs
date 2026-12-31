//! Reads YAML as a tree that still shows what the author wrote.
//!
//! A reader that gives finished values cannot be used here. It turns `1.20` into `1.2`, and of two equal keys it keeps one in silence.

use std::collections::HashMap;

use saphyr_parser::{Event, Parser, ScalarStyle, Span, Tag};

/// A tree of real metadata has three levels.
const MAX_DEPTH: usize = 64;

/// The place of a node in its [`Tree`].
type Place = usize;

/// One value of the YAML.
#[derive(Debug)]
pub(super) enum Node {
    /// A text, or a number, a date or a yes/no in the letters of the author.
    Text(String),
    /// Nothing, `~` or `null`.
    Null,
    /// The entries in the order of the author, with double keys.
    Mapping(Vec<(Place, Place)>),
    /// A list, a value with a type of its own, a merge key, or a text that is no Unicode.
    Other,
}

/// All values. An alias is the place of its target, so an alias to itself or ten thousand aliases cost nothing.
#[derive(Debug, Default)]
pub(super) struct Tree {
    nodes: Vec<Node>,
    root: Option<Place>,
}

impl Tree {
    /// Reads one YAML document.
    pub(super) fn parse(yaml: &str) -> Result<Self, String> {
        let error = match Builder::build(yaml, false) {
            Ok(tree) => return Ok(tree),
            Err(error) => error,
        };
        // One text with half a character makes the whole YAML wrong for the parser. Only this value is wrong for us.
        match mark_halves(yaml) {
            Some(marked) => Builder::build(&marked, true),
            None => Err(error),
        }
    }

    /// The entries when the whole YAML is a mapping.
    pub(super) fn entries(&self) -> Option<impl Iterator<Item = (&Node, &Node)>> {
        self.entries_of(self.node(self.root?))
    }

    /// The entries of a mapping.
    pub(super) fn entries_of(&self, node: &Node) -> Option<impl Iterator<Item = (&Node, &Node)>> {
        let Node::Mapping(entries) = node else {
            return None;
        };
        let entries = entries.iter();
        Some(entries.map(|(key, value)| (self.node(*key), self.node(*value))))
    }

    fn node(&self, place: Place) -> &Node {
        self.nodes.get(place).unwrap_or(&Node::Other)
    }
}

/// A list or a mapping that is not at its end.
struct Open {
    place: Place,
    children: Vec<Place>,
}

struct Builder<'a> {
    yaml: Vec<char>,
    is_marked: bool,
    tree: Tree,
    open: Vec<Open>,
    anchors: HashMap<usize, Place>,
    parser: Parser<'a, saphyr_parser::StrInput<'a>>,
}

impl<'a> Builder<'a> {
    fn build(yaml: &'a str, is_marked: bool) -> Result<Tree, String> {
        let mut builder = Self {
            yaml: yaml.chars().collect(),
            is_marked,
            tree: Tree::default(),
            open: Vec::new(),
            anchors: HashMap::new(),
            parser: Parser::new_from_str(yaml),
        };
        while let Some(event) = builder.parser.next_event() {
            let (event, span) = event.map_err(|error| error.to_string())?;
            builder.add(event, span)?;
        }
        Ok(builder.tree)
    }

    fn add(&mut self, event: Event<'_>, span: Span) -> Result<(), String> {
        match event {
            Event::Scalar(text, style, anchor, tag) => {
                self.refuse_tab_before(span)?;
                let node = self.scalar(&text, style, tag.as_deref());
                self.start(node, anchor);
            }
            Event::Alias(anchor) => {
                let Some(place) = self.anchors.get(&anchor).copied() else {
                    return Err("an alias has no target".to_owned());
                };
                self.put(place);
            }
            Event::SequenceStart(anchor, _) => {
                self.refuse_tab_before(span)?;
                self.open(Node::Other, anchor)?;
            }
            Event::MappingStart(anchor, tag) => {
                self.refuse_tab_before(span)?;
                let is_plain = tag.is_none_or(|tag| kind_of(&tag) == Some("map"));
                let node = if is_plain {
                    Node::Mapping(Vec::new())
                } else {
                    Node::Other
                };
                self.open(node, anchor)?;
            }
            Event::SequenceEnd | Event::MappingEnd => self.close(),
            Event::DocumentStart(_) if self.tree.root.is_some() => {
                return Err("there is more than one document".to_owned());
            }
            _ => {}
        }
        Ok(())
    }

    /// A value starts after spaces. The parser accepts a tab there, the YAML reader of Python does not.
    fn refuse_tab_before(&self, span: Span) -> Result<(), String> {
        let before = self.yaml.get(..span.start.index()).unwrap_or_default();
        let blanks = before.iter().rev().take_while(|c| matches!(c, ' ' | '\t'));
        if blanks.into_iter().any(|c| *c == '\t') {
            let line = span.start.line();
            return Err(format!("line {line}: a tab is before a value"));
        }
        Ok(())
    }

    fn scalar(&self, text: &str, style: ScalarStyle, tag: Option<&Tag>) -> Node {
        let is_quoted = style == ScalarStyle::DoubleQuoted;
        if self.is_marked && is_quoted && text.contains(HALF) {
            return Node::Other;
        }
        let text = || {
            if self.is_marked && !is_quoted {
                unmark(text)
            } else {
                text.to_owned()
            }
        };
        match tag.map(kind_of) {
            None if style == ScalarStyle::Plain => match text() {
                text if matches!(text.as_str(), "" | "~" | "null" | "Null" | "NULL") => Node::Null,
                text if text == "<<" => Node::Other,
                text => Node::Text(text),
            },
            None | Some(Some("" | "str" | "bool" | "int" | "float" | "timestamp")) => {
                Node::Text(text())
            }
            Some(Some("null")) => Node::Null,
            Some(_) => Node::Other,
        }
    }

    /// Adds a new node to the tree and to its parent.
    fn start(&mut self, node: Node, anchor: usize) -> Place {
        let place = self.tree.nodes.len();
        self.tree.nodes.push(node);
        // Zero says that there is no anchor.
        if anchor != 0 {
            self.anchors.insert(anchor, place);
        }
        self.put(place);
        place
    }

    fn put(&mut self, place: Place) {
        match self.open.last_mut() {
            Some(parent) => parent.children.push(place),
            None => self.tree.root = Some(place),
        }
    }

    fn open(&mut self, node: Node, anchor: usize) -> Result<(), String> {
        if self.open.len() >= MAX_DEPTH {
            return Err(format!("there are more than {MAX_DEPTH} levels"));
        }
        let place = self.start(node, anchor);
        self.open.push(Open {
            place,
            children: Vec::new(),
        });
        Ok(())
    }

    fn close(&mut self) {
        let Some(open) = self.open.pop() else {
            return;
        };
        if let Some(Node::Mapping(entries)) = self.tree.nodes.get_mut(open.place) {
            let (pairs, _) = open.children.as_chunks::<2>();
            entries.extend(pairs.iter().map(|[key, value]| (*key, *value)));
        }
    }
}

/// The name of a standard type, `""` for `!`, and none for each other type.
fn kind_of(tag: &Tag) -> Option<&str> {
    const STANDARD: &str = "tag:yaml.org,2002:";
    match tag.handle.as_str() {
        STANDARD => Some(&tag.suffix),
        "" => tag.suffix.strip_prefix(STANDARD),
        "!" if tag.suffix.is_empty() => Some(""),
        _ => None,
    }
}

/// Stands for half a character. Unicode promises that it never has a meaning.
const HALF: char = '\u{FDD0}';
const HALF_CODE: &str = "FDD0";

/// Writes `\uFDD0` before the digits of each `\uD800` to `\uDFFF`. These are halves of a character, and no text can hold one.
///
/// None: there is no such half, or the mark itself is in the YAML.
fn mark_halves(yaml: &str) -> Option<String> {
    if yaml.contains(HALF) || yaml.to_ascii_uppercase().contains(HALF_CODE) {
        return None;
    }
    let mut marked = String::with_capacity(yaml.len());
    let mut rest = yaml;
    let mut has_half = false;
    while let Some((before, after)) = rest.split_once('\\') {
        marked.push_str(before);
        marked.push('\\');
        rest = after;
        // A second backslash belongs to the first one.
        if let Some(after) = rest.strip_prefix('\\') {
            marked.push('\\');
            rest = after;
        } else if let Some(digits) = rest.strip_prefix('u').filter(|digits| is_half(digits)) {
            marked.push('u');
            marked.push_str(HALF_CODE);
            rest = digits;
            has_half = true;
        } else if let Some(digits) = rest.strip_prefix("U0000").filter(|digits| is_half(digits)) {
            marked.push_str("U0000");
            marked.push_str(HALF_CODE);
            rest = digits;
            has_half = true;
        }
    }
    marked.push_str(rest);
    has_half.then_some(marked)
}

fn is_half(digits: &str) -> bool {
    let code = digits.get(..4).map(|code| u32::from_str_radix(code, 16));
    matches!(code, Some(Ok(0xD800..=0xDFFF)))
}

/// Outside of double quotes `\uD800` is no code but six letters.
fn unmark(text: &str) -> String {
    text.replace(HALF_CODE, "")
}
