//! The functions of the language. A name that is not in these lists does not exist.

mod call;
mod logic;
mod messages;
mod numbers;
mod tables;
mod text;

pub(super) use call::Call;
pub(crate) use messages::text_of_message;
pub(super) use numbers::power;

use super::eval::Evaluated;

/// One function: its name, how many arguments it takes, and its work.
#[derive(Debug)]
pub(super) struct Function {
    pub name: &'static str,
    least: usize,
    most: usize,
    /// What a caller often wants and does not get.
    hint: &'static str,
    pub run: for<'v> fn(Call<'v>) -> Evaluated<'v>,
}

const ANY: usize = usize::MAX;

impl Function {
    const fn new(
        name: &'static str,
        least: usize,
        most: usize,
        run: for<'v> fn(Call<'v>) -> Evaluated<'v>,
    ) -> Self {
        Self {
            name,
            least,
            most,
            hint: "",
            run,
        }
    }

    const fn hint(mut self, hint: &'static str) -> Self {
        self.hint = hint;
        self
    }

    pub(super) fn check_count(&self, count: usize) -> Result<(), String> {
        if (self.least..=self.most).contains(&count) {
            return Ok(());
        }
        let Self {
            name,
            least,
            most,
            hint,
            ..
        } = self;
        let wanted = if least == most {
            format!("{least}")
        } else if *most == ANY {
            format!("at least {least}")
        } else {
            format!("{least} to {most}")
        };
        Err(format!(
            "The function '{name}' takes {wanted} arguments, but there are {count}.{hint}"
        ))
    }
}

/// Finds a function. Capital letters count, as in `PowerFx`.
pub(super) fn find(name: &str) -> Option<&'static Function> {
    let lists = [
        logic::FUNCTIONS,
        messages::FUNCTIONS,
        numbers::FUNCTIONS,
        tables::FUNCTIONS,
        text::FUNCTIONS,
    ];
    let mut all = lists.into_iter().flatten();
    all.find(|function| function.name == name)
}
