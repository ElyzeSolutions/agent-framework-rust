//! Patterns for file names, for example `*.md`.

/// A pattern as in `fnmatch` of Python. Small and large letters are the same, and `*` also stands for `/`.
#[derive(Debug, Clone)]
pub(crate) struct Glob(Vec<Part>);

#[derive(Debug, Clone, PartialEq)]
enum Part {
    /// `*`: any letters.
    Many,
    /// `?`: one letter.
    One,
    /// `[a-z]` or `[!a-z]`: one letter of a set, or one that is not in it.
    Set(Vec<(char, char)>, bool),
    Letter(char),
}

impl Part {
    fn takes(&self, letter: char) -> bool {
        match self {
            Self::Many | Self::One => true,
            Self::Set(ranges, is_inside) => {
                let is_in = |(first, last): &(char, char)| (*first..=*last).contains(&letter);
                ranges.iter().any(is_in) == *is_inside
            }
            Self::Letter(known) => *known == letter,
        }
    }
}

impl Glob {
    /// Reads a pattern. A blank one takes all names.
    pub(crate) fn new(pattern: Option<&str>) -> Option<Self> {
        let pattern = pattern.filter(|pattern| !pattern.trim().is_empty())?;
        let letters: Vec<char> = pattern.to_lowercase().chars().collect();
        let mut parts = Vec::new();
        let mut rest = letters.as_slice();
        while let Some((first, more)) = rest.split_first() {
            rest = more;
            let part = match first {
                '*' if parts.last() == Some(&Part::Many) => continue,
                '*' => Part::Many,
                '?' => Part::One,
                '[' => match set(more) {
                    Some((part, more)) => {
                        rest = more;
                        part
                    }
                    None => Part::Letter('['),
                },
                letter => Part::Letter(*letter),
            };
            parts.push(part);
        }
        Some(Self(parts))
    }

    /// True when the pattern stands for the whole name.
    pub(crate) fn takes(&self, name: &str) -> bool {
        let name: Vec<char> = name.to_lowercase().chars().collect();
        let fixed = self.0.iter().filter(|part| **part != Part::Many).count();
        if fixed > name.len() {
            return false;
        }
        let (mut place, mut letter) = (0, 0);
        // After a wrong letter only the last `*` needs to take one more. So the time does not explode with many of them.
        let mut last_many = None;
        while let Some(next) = name.get(letter) {
            match self.0.get(place) {
                Some(Part::Many) => {
                    last_many = Some((place, letter));
                    place += 1;
                }
                Some(part) if part.takes(*next) => {
                    place += 1;
                    letter += 1;
                }
                _ => match &mut last_many {
                    Some((many, taken)) => {
                        *taken += 1;
                        (place, letter) = (*many + 1, *taken);
                    }
                    None => return false,
                },
            }
        }
        let rest = self.0.get(place..).unwrap_or_default();
        rest.iter().all(|part| *part == Part::Many)
    }
}

/// Reads a set after its `[`, and gives the letters after it. Without an end it is no set.
fn set(letters: &[char]) -> Option<(Part, &[char])> {
    let is_inside = letters.first() != Some(&'!');
    let letters = letters.get(usize::from(!is_inside)..)?;
    // A `]` in the first place is a letter of the set.
    let end = 1 + letters.get(1..)?.iter().position(|letter| *letter == ']')?;
    let (mut inside, after) = letters.split_at_checked(end)?;
    let mut ranges = Vec::new();
    while let [first, more @ ..] = inside {
        let (last, more) = match more {
            ['-', last, more @ ..] => (last, more),
            _ => (first, more),
        };
        ranges.push((*first, *last));
        inside = more;
    }
    Some((Part::Set(ranges, is_inside), after.get(1..)?))
}

/// True when there is no pattern, or the pattern stands for the name.
pub(crate) fn takes(glob: Option<&Glob>, name: &str) -> bool {
    glob.is_none_or(|glob| glob.takes(name))
}
