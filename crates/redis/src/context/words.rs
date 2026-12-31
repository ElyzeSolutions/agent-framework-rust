//! The words of a question.

/// The server compares each word with all memories, and a long document as a question must not stop the others.
const MOST_WORDS: usize = 1000;

/// The different words of a text, in small letters.
///
/// The index cuts a text at the same signs. So `e.g.` is found as `e` and `g`, and no sign of the text can mean something in a query.
pub(super) fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut known = std::collections::HashSet::new();
    for word in text.split(is_border).filter(|word| !word.is_empty()) {
        let word = word.to_lowercase();
        if known.insert(word.clone()) {
            words.push(word);
        }
        if words.len() == MOST_WORDS {
            break;
        }
    }
    words
}

fn is_border(letter: char) -> bool {
    letter.is_whitespace()
        || letter.is_control()
        || (letter.is_ascii_punctuation() && letter != '_')
        || matches!(letter, '«' | '»' | '\u{2010}'..='\u{205e}' | '\u{3000}'..='\u{303f}')
}
