//! How `t!` and `t_parts!` convert values into the fields of a `Text`.

use std::{borrow::Cow, convert};

// The numbers that `t!` or `t_parts!` got and that do not fit the `i64` of their field, as their
// digits.
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct Overflow(Vec<(&'static str, String)>);

#[doc(hidden)]
impl Overflow {
    // Returns the digits of the field `name` if its number did not fit.
    #[must_use]
    pub fn digits(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            // `trim_start_matches` would link the string search of the standard library.
            .find(|(field, _)| field.strip_prefix("r#").unwrap_or(field) == name)
            .map(|(_, digits)| digits.as_str())
    }
}

// Converts a value of `t!` into a field of type `T`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot fill in this value",
    label = "cannot fill in this value",
    note = "a value that chooses a branch by number, or goes to `NUMBER`, takes an integer; the \
            others take strings and integers"
)]
pub trait IntoField<T> {
    // Returns the value of the field `name`, keeping it in `overflow` if `T` cannot hold it.
    fn into_field(self, name: &'static str, overflow: &mut Overflow) -> T;
}

// No field has this type. A second conversion for each string type keeps the compiler from
// inferring the field type from the value, so that it reports the value rather than `t!`.
#[doc(hidden)]
#[derive(Debug)]
pub struct NoField;

// Converts `value` into the field that the call is written in.
#[doc(hidden)]
pub fn field<V: IntoField<T>, T>(value: V, name: &'static str, overflow: &mut Overflow) -> T {
    value.into_field(name, overflow)
}

macro_rules! integers {
    ($($integer:ty)*) => {$(
        impl IntoField<i64> for $integer {
            // The narrower types cannot fail, which the shared body does not know.
            #[allow(clippy::unnecessary_fallible_conversions, reason = "one body for all widths")]
            fn into_field(self, name: &'static str, overflow: &mut Overflow) -> i64 {
                i64::try_from(self).unwrap_or_else(|_| {
                    overflow.0.push((name, self.to_string()));

                    i64::MAX
                })
            }
        }

        impl IntoField<String> for $integer {
            fn into_field(self, _: &'static str, _: &mut Overflow) -> String {
                self.to_string()
            }
        }

        impl IntoField<i64> for &$integer {
            fn into_field(self, name: &'static str, overflow: &mut Overflow) -> i64 {
                (*self).into_field(name, overflow)
            }
        }

        impl IntoField<String> for &$integer {
            fn into_field(self, _: &'static str, _: &mut Overflow) -> String {
                self.to_string()
            }
        }
    )*};
}

integers!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize);

macro_rules! strings {
    ($($string:ty => $convert:expr),* $(,)?) => {$(
        impl IntoField<String> for $string {
            fn into_field(self, _: &'static str, _: &mut Overflow) -> String {
                $convert(self)
            }
        }

        #[diagnostic::do_not_recommend]
        impl IntoField<NoField> for $string {
            fn into_field(self, _: &'static str, _: &mut Overflow) -> NoField {
                NoField
            }
        }
    )*};
}

strings!(
    &str => str::to_owned,
    &&str => |text: &&str| (*text).to_owned(),
    String => convert::identity,
    &String => String::clone,
    Cow<'_, str> => Cow::into_owned,
    &Cow<'_, str> => |text: &Cow<'_, str>| text.to_string(),
);
