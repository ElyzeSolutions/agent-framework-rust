//! The order of texts for a person: `Äpfel` is next to `apfel`, and signs come before digits and letters.
//!
//! It is the order of `PowerFx` for the letters of European languages. Letters of other scripts have the order of their numbers in Unicode.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::LazyLock;

/// The signs in their order.
const SIGNS: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// Letters with an accent, each before the letter without it. The accents of the first text come before the ones of the second text.
const ACCENTS: [&str; 14] = [
    "áaéeíióoúuýyćcĺlńnŕrśsźz",
    "àaèeìiòoùu",
    "ăaĕeğgĭiŏoŭu",
    "âaĉcêeĝgĥhîiĵjôoŝsûuŵwŷy",
    "čcďděeľlňnřršsťtžz",
    "åaůu",
    "äaëeïiöoüuÿy",
    "őoűu",
    "ãaĩiñnõoũu",
    "ċcėeġgżz",
    "øo",
    "çcģgķkļlņnŗrşsţtșsțt",
    "ąaęeįiųu",
    "āaēeīiōoūu",
];

/// Compares the letters first, then the accents, then small and capital letters.
pub(super) fn compare(left: &str, right: &str) -> Ordering {
    let letters = parts(left).map(|(letter, _)| place(letter));
    letters
        .cmp(parts(right).map(|(letter, _)| place(letter)))
        .then_with(|| {
            let accents = parts(left).map(|(_, accent)| accent);
            accents.cmp(parts(right).map(|(_, accent)| accent))
        })
        .then_with(|| capitals(left).cmp(capitals(right)))
}

fn capitals(text: &str) -> impl Iterator<Item = bool> {
    text.chars().map(char::is_uppercase)
}

/// The small letters without accents, and the place of each accent. Zero is no accent.
fn parts(text: &str) -> impl Iterator<Item = (char, usize)> {
    text.chars().flat_map(|c| {
        let small = c.to_lowercase().next().unwrap_or(c);
        let (first, second) = match small {
            'ß' => ('s', Some('s')),
            'æ' => ('a', Some('e')),
            'œ' => ('o', Some('e')),
            _ if small.is_ascii() => return [Some((small, 0)), None].into_iter().flatten(),
            _ => {
                let known = LETTERS.get(&small).copied();
                return [known.or(Some((small, 0))), None].into_iter().flatten();
            }
        };
        let is_joined = |letter| (letter, ACCENTS.len() + 1);
        [Some(is_joined(first)), second.map(is_joined)]
            .into_iter()
            .flatten()
    })
}

static LETTERS: LazyLock<HashMap<char, (char, usize)>> = LazyLock::new(|| {
    let mut letters = HashMap::new();
    for (index, pairs) in ACCENTS.iter().enumerate() {
        let mut pairs = pairs.chars();
        while let (Some(letter), Some(plain)) = (pairs.next(), pairs.next()) {
            letters.insert(letter, (plain, index + 1));
        }
    }
    letters
});

/// Signs, digits, letters.
fn place(letter: char) -> (u8, u32) {
    let sign = letter
        .is_ascii()
        .then(|| SIGNS.chars().position(|sign| sign == letter));
    match sign.flatten() {
        Some(place) => (1, u32::try_from(place).unwrap_or_default()),
        None if letter.is_alphanumeric() => (2, letter.into()),
        None => (0, letter.into()),
    }
}
