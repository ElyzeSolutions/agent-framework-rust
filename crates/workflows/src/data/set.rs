//! The types that one handler can send or yield, known to the compiler.

use super::{DataType, WorkflowData};

/// The types that a [`Context`](crate::Context) lets through: one type, a tuple of types, `()` for none, or [`Any`].
pub trait DataTypes: Send + Sync + 'static {
    /// The descriptors of all types.
    fn data_types() -> Vec<DataType>;
}

/// Lets each type through. The graph cannot be checked at an edge with it.
#[derive(Debug, Clone, Copy)]
pub enum Any {}

/// Says that a set has the type `T`. The compiler finds `Place` itself.
#[diagnostic::on_unimplemented(
    message = "the context of this handler does not allow `{T}`",
    label = "add `{T}` to the types of the `Context`"
)]
pub trait Carries<T, Place>: DataTypes {}

/// The place of a type in a set. Only the compiler needs it.
#[derive(Debug, Clone, Copy)]
pub enum At<const PLACE: usize> {}

/// The place of each type in [`Any`]. Only the compiler needs it.
#[derive(Debug, Clone, Copy)]
pub enum Open {}

impl DataTypes for () {
    fn data_types() -> Vec<DataType> {
        Vec::new()
    }
}

impl DataTypes for Any {
    fn data_types() -> Vec<DataType> {
        vec![DataType::Any]
    }
}

impl<T: WorkflowData> Carries<T, Open> for Any {}

impl<T: WorkflowData> DataTypes for T {
    fn data_types() -> Vec<DataType> {
        T::data_type().members()
    }
}

impl<T: WorkflowData> Carries<T, At<0>> for T {}

macro_rules! sets {
    ($(($($type:ident),+))+) => {
        $(impl<$($type: WorkflowData),+> DataTypes for ($($type,)+) {
            fn data_types() -> Vec<DataType> {
                let mut all = Vec::new();
                $(for one in $type::data_type().members() {
                    if !all.contains(&one) {
                        all.push(one);
                    }
                })+
                all
            }
        })+
    };
}

sets! {
    (A, B)
    (A, B, C)
    (A, B, C, D)
    (A, B, C, D, E)
    (A, B, C, D, E, F)
}

macro_rules! places {
    ($($member:ident at $place:literal in ($($type:ident),+);)+) => {
        $(impl<$($type: WorkflowData),+> Carries<$member, At<$place>> for ($($type,)+) {})+
    };
}

places! {
    A at 1 in (A, B);
    B at 2 in (A, B);
    A at 1 in (A, B, C);
    B at 2 in (A, B, C);
    C at 3 in (A, B, C);
    A at 1 in (A, B, C, D);
    B at 2 in (A, B, C, D);
    C at 3 in (A, B, C, D);
    D at 4 in (A, B, C, D);
    A at 1 in (A, B, C, D, E);
    B at 2 in (A, B, C, D, E);
    C at 3 in (A, B, C, D, E);
    D at 4 in (A, B, C, D, E);
    E at 5 in (A, B, C, D, E);
    A at 1 in (A, B, C, D, E, F);
    B at 2 in (A, B, C, D, E, F);
    C at 3 in (A, B, C, D, E, F);
    D at 4 in (A, B, C, D, E, F);
    E at 5 in (A, B, C, D, E, F);
    F at 6 in (A, B, C, D, E, F);
}
