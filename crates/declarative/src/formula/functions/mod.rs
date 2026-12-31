//! The functions of the language. A name that is not in these lists does not exist.

mod call;
mod columns;
mod dates;
mod encode;
mod errors;
mod groups;
mod logic;
mod messages;
mod moments;
mod numbers;
mod order;
mod random;
mod real;
mod rows;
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
    form: Form,
    run: Run,
}

type Run = for<'v> fn(Call<'v>) -> Evaluated<'v>;

/// What is special about the arguments of a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Usual,
    /// Each argument can be a table with one column. Then the function runs for each row, and gives a table.
    Each,
    /// The first argument is a table, and its row can have a name: `Local.orders As Order`.
    Rows,
    /// The same, and the other arguments are pairs.
    Pairs,
    /// Each argument after the first one can be a result with a name: `Sum(ThisGroup, price) As total`.
    Groups,
}

const ANY: usize = usize::MAX;

impl Function {
    const fn new(name: &'static str, least: usize, most: usize, run: Run) -> Self {
        Self {
            name,
            least,
            most,
            form: Form::Usual,
            run,
        }
    }

    /// The same function with another form.
    const fn form(self, form: Form) -> Self {
        Self { form, ..self }
    }

    pub(super) fn start<'v>(&self, call: Call<'v>) -> Evaluated<'v> {
        if self.form == Form::Each {
            return rows::each(call, self.run);
        }
        (self.run)(call)
    }

    /// True when the argument at this place can have a name with `As`.
    pub(super) fn can_have_name(&self, index: usize) -> bool {
        match self.form {
            Form::Usual | Form::Each => false,
            Form::Rows | Form::Pairs => index == 0,
            Form::Groups => index > 0,
        }
    }

    pub(super) fn check_count(&self, count: usize) -> Result<(), String> {
        let Self {
            name, least, most, ..
        } = self;
        if (self.least..=self.most).contains(&count) {
            if self.form == Form::Pairs && count.is_multiple_of(2) {
                return Err(format!(
                    "The function '{name}' takes pairs of arguments after the first one, but the last pair has only one."
                ));
            }
            return Ok(());
        }
        let wanted = if least == most {
            format!("{least}")
        } else if *most == ANY {
            format!("at least {least}")
        } else {
            format!("{least} to {most}")
        };
        Err(format!(
            "The function '{name}' takes {wanted} arguments, but there are {count}."
        ))
    }
}

/// Finds a function. Capital letters count, as in `PowerFx`.
pub(super) fn find(name: &str) -> Option<&'static Function> {
    let lists = [
        columns::FUNCTIONS,
        dates::FUNCTIONS,
        encode::FUNCTIONS,
        errors::FUNCTIONS,
        groups::FUNCTIONS,
        logic::FUNCTIONS,
        messages::FUNCTIONS,
        moments::FUNCTIONS,
        numbers::FUNCTIONS,
        order::FUNCTIONS,
        random::FUNCTIONS,
        real::FUNCTIONS,
        tables::FUNCTIONS,
        text::FUNCTIONS,
    ];
    let mut all = lists.into_iter().flatten();
    all.find(|function| function.name == name)
}
