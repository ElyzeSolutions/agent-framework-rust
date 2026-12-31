//! Finds the token of a bot in a text.

use percent_encoding::percent_decode_str;

const DECODE_ROUNDS: usize = 5;
const SECRET_LENGTH: usize = 30;

/// True when an address has a token such as `bot123:secret`, also when the token is percent-encoded inside of another address.
pub(crate) fn has_bot_token(address: &str) -> bool {
    let mut address = address.to_owned();
    for _ in 0..DECODE_ROUNDS {
        if has_plain_token(&address) {
            return true;
        }
        let decoded = percent_decode_str(&address)
            .decode_utf8_lossy()
            .into_owned();
        if decoded == address {
            return false;
        }
        address = decoded;
    }
    has_plain_token(&address)
}

fn has_plain_token(text: &str) -> bool {
    text.match_indices(':').any(|(colon, _)| {
        let (before, after) = text.split_at(colon);
        is_secret(after) && ends_with_id(before)
    })
}

fn is_secret(after_id: &str) -> bool {
    let secret = after_id.bytes().skip(1).take(SECRET_LENGTH);
    let is_part = |byte: &u8| byte.is_ascii_alphanumeric() || b"_-".contains(byte);
    secret.filter(is_part).count() == SECRET_LENGTH
}

/// True when the text ends with the number of a bot, alone or after `bot`. The digits at the end of a longer word are no number.
fn ends_with_id(text: &str) -> bool {
    let start = text.trim_end_matches(|letter: char| letter.is_ascii_digit());
    if start.len() == text.len() {
        return false;
    }
    let is_start = |text: &str| !text.ends_with(|letter: char| letter.is_ascii_alphanumeric());
    let word = start
        .len()
        .checked_sub(3)
        .and_then(|cut| start.split_at_checked(cut));
    let after_bot = word
        .filter(|(_, bot)| bot.eq_ignore_ascii_case("bot"))
        .is_some_and(|(before, _)| is_start(before));
    after_bot || is_start(start)
}
