//! Where a value is in a definition, for errors.

use std::fmt;

/// The deepest part of a definition.
const MAX_DEPTH: usize = 64;
/// The most characters of one name in an error.
const MAX_NAME: usize = 60;

/// A place in a definition. It borrows its names, so that a place costs nothing until there is an error.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    parent: Option<&'a Place<'a>>,
    step: Step<'a>,
    depth: usize,
}

#[derive(Clone, Copy)]
enum Step<'a> {
    Root,
    Name(&'a str),
    Index(usize),
}

impl<'a> Place<'a> {
    /// The whole definition.
    pub(crate) const ROOT: Self = Self {
        parent: None,
        step: Step::Root,
        depth: 0,
    };

    /// The field with this name.
    pub(crate) fn name(&'a self, name: &'a str) -> Self {
        self.step(Step::Name(name))
    }

    /// The entry with this number, from 0.
    pub(crate) fn index(&'a self, index: usize) -> Self {
        self.step(Step::Index(index))
    }

    fn step(&'a self, step: Step<'a>) -> Self {
        Self {
            parent: Some(self),
            step,
            depth: self.depth.saturating_add(1),
        }
    }

    /// True when a definition may not go deeper.
    pub(crate) fn is_too_deep(&self) -> bool {
        self.depth > MAX_DEPTH
    }
}

/// `model.options.stopSequences[1]`. The characters of a name that could break a line of a log are escaped.
impl fmt::Display for Place<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut steps = Vec::new();
        let mut next = Some(self);
        while let Some(place) = next {
            steps.push(place.step);
            next = place.parent;
        }
        let mut is_first = true;
        for step in steps.into_iter().rev() {
            match step {
                Step::Root => continue,
                Step::Index(index) => write!(f, "[{index}]")?,
                Step::Name(name) => {
                    if !is_first {
                        f.write_str(".")?;
                    }
                    for letter in name.chars().take(MAX_NAME) {
                        write!(f, "{}", letter.escape_debug())?;
                    }
                }
            }
            is_first = false;
        }
        if is_first {
            f.write_str("the definition")?;
        }
        Ok(())
    }
}
