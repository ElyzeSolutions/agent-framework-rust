//! Random Markdown from fixed seeds.

/// Parts of lines that have a meaning in Markdown, alone or together.
const PIECES: &[&str] = &[
    "\n",
    "\n",
    "\n",
    "\n",
    "\n\n",
    "\n\n",
    "\n\n",
    "\r\n",
    "\r\n\r\n",
    " ",
    " ",
    "  ",
    "   ",
    "    ",
    "\t",
    "- ",
    "- ",
    "- ",
    "* ",
    "+ ",
    "-",
    "*",
    "1. ",
    "1) ",
    "2. ",
    "2026. ",
    "12",
    "> ",
    "> ",
    ">",
    "# ",
    "## ",
    "#",
    "####### ",
    "```\n",
    "```card\n",
    "```ts\n",
    "```",
    "~~~",
    "````",
    "`",
    "``",
    "---",
    "---\n",
    "***",
    "* * *",
    "- - -",
    "___",
    "===\n",
    "=",
    "|",
    "| a | b |\n",
    "|---|---|\n",
    "| a |\n",
    "|---|\n",
    ":-- | --:\n",
    "a | b\n",
    "**",
    "*",
    "_",
    "__",
    "~~",
    "**Title**\n",
    "[x](https://a.example)",
    "[",
    "](",
    ")",
    "\\",
    "word",
    "word ",
    "Two words. ",
    "One! ",
    "3.",
    "1 000 ",
    "é…",
    "日本",
    "x",
    "text\n",
    "text\n",
    "next line\n",
    "end.\n",
];

/// More pieces, for the properties that are true also for them.
const WILD: &[&str] = &[
    "\r",
    "<",
    "<div>\n",
    "</div>",
    "<https://a.example>",
    "[r]: /a\n",
    "[^1]",
    "[x]:",
    "$$\n",
    "\u{a0}",
    "\0",
];

/// A small generator (`xorshift64*`). The same seed gives the same numbers.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// A number from 0 to `end - 1`.
    pub fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let value = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32;
        usize::try_from(value).expect("32 bits") % end
    }

    fn markdown(&mut self, wild: bool) -> String {
        let count = 1 + self.below(30);
        let mut text = String::new();
        for _ in 0..count {
            let all = PIECES.len() + if wild { WILD.len() } else { 0 };
            let at = self.below(all);
            text += PIECES.get(at).unwrap_or_else(|| &WILD[at - PIECES.len()]);
        }
        text
    }

    /// Markdown whose blocks can be drawn alone.
    pub fn plain(&mut self) -> String {
        self.markdown(false)
    }

    /// Markdown with HTML, definitions and unusual characters.
    pub fn wild(&mut self) -> String {
        self.markdown(true)
    }

    /// Cuts a text into random parts. Some are empty.
    pub fn cut<'a>(&mut self, mut text: &'a str) -> Vec<&'a str> {
        let mut parts = Vec::new();
        let longest = 1 + self.below(20);
        while !text.is_empty() {
            let count = self.below(longest + 1);
            let at = text
                .char_indices()
                .nth(count)
                .map_or(text.len(), |(at, _)| at);
            let (part, rest) = text.split_at(at);
            parts.push(part);
            text = rest;
        }
        parts
    }
}
