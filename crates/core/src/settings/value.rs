use super::Secret;

/// A type that a setting can have. Implement it for an own type, for example for a list of names.
pub trait SettingValue: Sized {
    /// An empty text is the same as no setting. It is so for texts, because many programs turn a variable off in this way.
    const EMPTY_IS_MISSING: bool = false;

    /// Reads the text of a file or of a variable. `None` when it does not fit.
    fn read(text: &str) -> Option<Self>;
}

impl SettingValue for String {
    const EMPTY_IS_MISSING: bool = true;

    fn read(text: &str) -> Option<Self> {
        Some(text.to_owned())
    }
}

impl SettingValue for Secret {
    const EMPTY_IS_MISSING: bool = true;

    fn read(text: &str) -> Option<Self> {
        Some(Self::from(text))
    }
}

impl SettingValue for bool {
    fn read(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" => Some(false),
            _ => None,
        }
    }
}

macro_rules! numbers {
    ($($number:ty)*) => {
        $(impl SettingValue for $number {
            fn read(text: &str) -> Option<Self> {
                text.trim().parse().ok()
            }
        })*
    };
}

numbers! { i8 i16 i32 i64 isize u8 u16 u32 u64 usize f32 f64 }
