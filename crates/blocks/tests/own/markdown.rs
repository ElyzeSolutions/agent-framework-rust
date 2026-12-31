//! Draws the block structure of a complete Markdown text, for the test that each block can be drawn alone.
//!
//! This is a small reader for quotes, lists, headings, rules, code, tables and paragraphs. It shares no code with the
//! cutter. It leaves the text inside a paragraph as it is, because blocks never cut a paragraph.

/// Something that is open while the lines are read.
enum Node {
    Quote,
    List(char),
    Item {
        width: usize,
        has_content: bool,
    },
    /// `head`: the last line can be the head of a table.
    Paragraph {
        lines: Vec<String>,
        head: bool,
    },
    Code(Vec<String>),
    Fence {
        sign: char,
        length: usize,
        lines: Vec<String>,
    },
    Table(Vec<String>),
}

#[derive(Default)]
struct Page {
    open: Vec<Node>,
    out: String,
}

/// The structure of a text, in tags.
pub fn draw(text: &str) -> String {
    let mut page = Page::default();
    for line in text.lines() {
        page.line(&spaces(line));
    }
    page.close(0);
    page.out
}

/// The line with spaces in place of tabs, so a column is a character.
fn spaces(line: &str) -> String {
    let mut text = String::new();
    let mut column = 0;
    for char in line.chars() {
        if char == '\t' {
            let width = 4 - column % 4;
            text += &" ".repeat(width);
            column += width;
        } else {
            text.push(char);
            column += 1;
        }
    }
    text
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_heading(text: &str) -> bool {
    let rest = text.trim_start_matches('#');
    (1..=6).contains(&(text.len() - rest.len())) && (rest.is_empty() || rest.starts_with(' '))
}

fn is_rule(text: &str) -> bool {
    let signs = text.replace(' ', "");
    signs.len() >= 3
        && ["-", "*", "_"]
            .iter()
            .any(|sign| signs.replace(sign, "").is_empty())
}

/// The type of a list, the length of the sign, and whether the item can follow the text of a paragraph.
fn item(text: &str) -> Option<(char, usize, bool)> {
    let word = text.split(' ').next()?;
    let sign = word.chars().last()?;
    let number = &word[..word.len() - sign.len_utf8()];
    let filled = !text[word.len()..].trim().is_empty();
    match sign {
        '-' | '*' | '+' if number.is_empty() => Some((sign, 1, filled)),
        '.' | ')'
            if (1..=9).contains(&number.len())
                && number.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            Some((sign, word.len(), filled && number.parse() == Ok(1)))
        }
        _ => None,
    }
}

fn cells(row: &str) -> Vec<&str> {
    let row = row.trim();
    let row = row.strip_prefix('|').unwrap_or(row);
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (at, char) in row.char_indices() {
        if char == '|' && !escaped {
            cells.push(row[start..at].trim());
            start = at + 1;
        }
        escaped = char == '\\' && !escaped;
    }
    if start < row.len() {
        cells.push(row[start..].trim());
    }
    cells
}

fn is_separator(row: &str) -> bool {
    let dashes = |cell: &&str| {
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.replace('-', "").is_empty()
    };
    row.contains(['|', ':']) && !cells(row).is_empty() && cells(row).iter().all(dashes)
}

impl Page {
    /// Closes all nodes from a depth.
    fn close(&mut self, depth: usize) {
        while self.open.len() > depth {
            let (tag, lines) = match self.open.pop().expect("a node") {
                Node::Quote => ("quote", None),
                Node::List(_) => ("list", None),
                Node::Item { .. } => ("item", None),
                Node::Paragraph { lines, .. } => ("p", Some(lines)),
                Node::Code(mut lines) => {
                    while lines.last().is_some_and(|line| line.trim().is_empty()) {
                        lines.pop();
                    }
                    ("code", Some(lines))
                }
                Node::Fence { mut lines, .. } => {
                    // Blank lines at the end of a text do not belong to a block.
                    while lines.last().is_some_and(|line| line.trim().is_empty()) {
                        lines.pop();
                    }
                    ("fence", Some(lines))
                }
                Node::Table(lines) => ("table", Some(lines)),
            };
            if let Some(lines) = lines {
                self.write(&["<", tag, ">", &lines.join("\n")]);
            }
            self.write(&["</", tag, ">"]);
        }
    }

    fn write(&mut self, parts: &[&str]) {
        self.out.extend(parts.iter().copied());
    }

    fn leaf(&mut self, tag: &str, text: &str) {
        self.write(&["<", tag, ">", text, "</", tag, ">"]);
    }

    fn start(&mut self, tag: &str, node: Node) {
        self.write(&["<", tag, ">"]);
        self.open.push(node);
    }

    /// The nodes that go on in this line, and the rest of the line.
    fn matching<'a>(&mut self, mut line: &'a str) -> (usize, &'a str) {
        for (depth, node) in self.open.iter_mut().enumerate() {
            let blank = line.trim().is_empty();
            match node {
                Node::Quote if indent(line) < 4 && line.trim_start().starts_with('>') => {
                    line = &line.trim_start()[1..];
                    line = line.strip_prefix(' ').unwrap_or(line);
                }
                Node::List(_) | Node::Fence { .. } => {}
                Node::Item {
                    has_content: true, ..
                } if blank => {}
                Node::Item { width, has_content } if !blank && indent(line) >= *width => {
                    line = &line[*width..];
                    *has_content = true;
                }
                Node::Paragraph { .. } | Node::Table(_) if !blank => {}
                Node::Code(_) if blank || indent(line) >= 4 => {}
                _ => return (depth, line),
            }
        }
        (self.open.len(), line)
    }

    fn line(&mut self, line: &str) {
        let (mut depth, mut line) = self.matching(line);
        if depth == self.open.len() && self.goes_on_with_code(line) {
            return;
        }
        let paragraph = matches!(self.open.last(), Some(Node::Paragraph { .. }));
        let direct = paragraph && depth == self.open.len();
        let table = matches!(self.open.last(), Some(Node::Table(_))) && depth == self.open.len();
        if direct || table {
            depth -= 1;
        }
        let mut fresh = false;
        while !line.trim().is_empty() {
            let text = line.trim();
            let interrupts = direct && !fresh;
            if indent(line) >= 4 {
                if !paragraph || fresh {
                    self.close_for(depth, false);
                    self.open.push(Node::Code(vec![line[4..].to_owned()]));
                    return;
                }
                break;
            }
            if let Some(rest) = text.strip_prefix('>') {
                let rest = line.trim_start().strip_prefix('>').unwrap_or(rest);
                self.close_for(depth, false);
                self.start("quote", Node::Quote);
                line = rest.strip_prefix(' ').unwrap_or(rest);
            } else if is_heading(text) {
                self.close_for(depth, false);
                self.leaf("h", text);
                return;
            } else if let Some(node) = fence(text) {
                self.close_for(depth, false);
                self.leaf("info", text);
                self.open.push(node);
                return;
            } else if interrupts
                && (text.replace('-', "").is_empty() || text.replace('=', "").is_empty())
            {
                self.leaf("line", "");
                self.close(depth);
                return;
            } else if is_rule(text) {
                self.close_for(depth, false);
                self.leaf("rule", "");
                return;
            } else if let Some((sign, length, _)) = item(text).filter(|item| !interrupts || item.2)
            {
                line = self.item(line, depth, sign, length);
            } else {
                break;
            }
            fresh = true;
            depth = self.open.len();
        }
        self.text(
            line,
            depth,
            paragraph && !fresh,
            direct && !fresh,
            table && !fresh,
        );
    }

    /// Adds a line to open code. Gives `false` when no code is open.
    fn goes_on_with_code(&mut self, line: &str) -> bool {
        match self.open.last_mut() {
            Some(Node::Fence {
                sign,
                length,
                lines,
            }) => {
                let text = line.trim();
                let closes = text.len() >= *length && text.chars().all(|char| char == *sign);
                if closes && indent(line) < 4 {
                    self.close(self.open.len() - 1);
                } else {
                    lines.push(line.to_owned());
                }
                true
            }
            Some(Node::Code(lines)) => {
                lines.push(line.get(4..).unwrap_or_default().to_owned());
                true
            }
            _ => false,
        }
    }

    /// Opens an item, and its list if it is the first one. Gives the rest of the line.
    fn item<'a>(&mut self, line: &'a str, depth: usize, sign: char, length: usize) -> &'a str {
        self.close_for(depth, true);
        if !matches!(self.open.last(), Some(Node::List(open)) if *open == sign) {
            self.close_for(depth, false);
            self.start("list", Node::List(sign));
        }
        let rest = &line[indent(line) + length..];
        let has_content = !rest.trim().is_empty();
        let space = if has_content && indent(rest) <= 4 {
            indent(rest)
        } else {
            1
        };
        let width = indent(line) + length + space;
        self.start("item", Node::Item { width, has_content });
        rest.get(space..).unwrap_or_default()
    }

    /// Closes the nodes that do not go on. A list without its item stays only for the next item.
    fn close_for(&mut self, depth: usize, for_item: bool) {
        self.close(depth);
        if !for_item && matches!(self.open.last(), Some(Node::List(_))) {
            self.close(depth - 1);
        }
    }

    /// A line that starts nothing: it goes on with a paragraph or a table, or it starts a paragraph.
    fn text(&mut self, line: &str, depth: usize, paragraph: bool, direct: bool, table: bool) {
        let text = line.trim_end().trim_start_matches(' ').to_owned();
        if text.is_empty() {
            // An empty line in a list does not close the list.
            self.close(depth);
            return;
        }
        let near = indent(line) < 4;
        if direct
            && near
            && is_separator(&text)
            && let Some(Node::Paragraph { lines, head: true }) = self.open.last_mut()
            && let Some(head) = lines.pop_if(|head| cells(head).len() == cells(&text).len())
        {
            if lines.is_empty() {
                self.open.pop();
            }
            self.close(depth);
            self.open.push(Node::Table(vec![head, text]));
            return;
        }
        match self.open.last_mut() {
            Some(Node::Paragraph { lines, head }) if paragraph => {
                lines.push(text);
                // Text without the signs of its quote cannot be the head of a table.
                *head = direct && near;
            }
            Some(Node::Table(lines)) if table => lines.push(text),
            _ => {
                self.close_for(depth, false);
                self.open.push(Node::Paragraph {
                    lines: vec![text],
                    head: true,
                });
            }
        }
    }
}

fn fence(text: &str) -> Option<Node> {
    let sign = text.chars().next().filter(|sign| "`~".contains(*sign))?;
    let info = text.trim_start_matches(sign);
    let length = text.len() - info.len();
    let valid = length >= 3 && !(sign == '`' && info.contains('`'));
    valid.then(|| Node::Fence {
        sign,
        length,
        lines: Vec::new(),
    })
}
