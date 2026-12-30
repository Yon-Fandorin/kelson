//! Applies a plural rule to a number that a file writes, and writes the function that applies it
//! while the program runs.

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

// The categories of one language besides `other`, each with its condition, in the order in which
// they are tried. A number that takes none of them is `other`.
#[derive(Debug)]
pub struct Rule(Vec<(&'static str, Condition)>);

// Relations joined by `and`, in groups joined by `or`.
pub type Condition = Vec<Vec<Relation>>;

// A relation such as `i % 10 = 2..4`.
#[derive(Debug)]
pub struct Relation {
    pub operand: Operand,
    pub modulus: Option<u64>,
    pub negated: bool,
    // Both ends belong to a range.
    pub ranges: Vec<(u64, u64)>,
}

// The operands of UTS #35 that the cardinal rules use, except `c` and `e`, which only a compact
// number such as `1M` has.
#[derive(Clone, Copy, Debug)]
pub enum Operand {
    N,
    I,
    V,
    F,
    T,
}

// The operands of one number. `kelson_i18n` reads them the same way.
struct Operands {
    i: u64,
    v: u64,
    f: u64,
    t: u64,
}

impl Rule {
    // Returns a rule that tries `categories` in their order.
    pub fn new(categories: Vec<(&'static str, Condition)>) -> Self {
        Self(categories)
    }

    // Returns whether every number is `other`, as in Korean.
    pub fn is_other_only(&self) -> bool {
        self.0.is_empty()
    }

    // Returns the category of the number that is written as `number`, such as `-1.5`.
    pub fn category(&self, number: &str) -> &'static str {
        let operands = Operands::new(number);

        self.0
            .iter()
            .find(|(_, condition)| {
                condition
                    .iter()
                    .any(|group| group.iter().all(|relation| relation.holds(&operands)))
            })
            .map_or("other", |&(category, _)| category)
    }

    // Returns a function from the digits of a number to its category.
    pub fn function(&self, krate: &syn::Path) -> TokenStream {
        let branches = self.0.iter().map(|(category, condition)| {
            let groups = condition.iter().map(|group| {
                if group.is_empty() {
                    return quote!(true);
                }

                let relations = group.iter().map(Relation::code);

                quote!(#(#relations)&&*)
            });

            quote!(if #(#groups)||* { return #category; })
        });

        quote! {
            |number| {
                let n = #krate::__private::Operands::new(number);
                #(#branches)*
                "other"
            }
        }
    }
}

impl Relation {
    fn holds(&self, operands: &Operands) -> bool {
        let value = match self.operand {
            // Every range is of whole numbers, which no number with a fraction is in.
            Operand::N if operands.t != 0 => return self.negated,
            Operand::N | Operand::I => operands.i,
            Operand::V => operands.v,
            Operand::F => operands.f,
            Operand::T => operands.t,
        };

        let value = self.modulus.map_or(value, |modulus| value % modulus);

        self.ranges
            .iter()
            .any(|&(first, last)| (first..=last).contains(&value))
            != self.negated
    }

    // Returns `Self::holds` as an expression over the operands `n`.
    fn code(&self) -> TokenStream {
        let name = match self.operand {
            Operand::N | Operand::I => "i",
            Operand::V => "v",
            Operand::F => "f",
            Operand::T => "t",
        };

        let name = format_ident!("{name}");
        let modulus = self.modulus.map(|modulus| {
            let modulus = Literal::u64_unsuffixed(modulus);

            quote!(% #modulus)
        });
        let ranges = self.ranges.iter().map(|&(first, last)| {
            let (from, to) = (
                Literal::u64_unsuffixed(first),
                Literal::u64_unsuffixed(last),
            );
            if first == last {
                quote!(#from)
            } else {
                quote!(#from..=#to)
            }
        });
        let matched = quote!(::core::matches!(n.#name #modulus, #(#ranges)|*));

        match (self.operand, self.negated) {
            (Operand::N, false) => quote!(n.t == 0 && #matched),
            (Operand::N, true) => quote!((n.t != 0 || !#matched)),
            (_, false) => matched,
            (_, true) => quote!(!#matched),
        }
    }
}

impl Operands {
    fn new(number: &str) -> Self {
        let number = number.trim_start_matches('-');
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));

        Self {
            i: whole.parse().unwrap_or_else(|_| huge(whole)),
            v: u64::try_from(fraction.len()).unwrap_or(u64::MAX),
            f: fraction.parse().unwrap_or(0),
            t: fraction.trim_end_matches('0').parse().unwrap_or(0),
        }
    }
}

// Stands in for a whole number that `u64` cannot hold. The rules of CLDR take a number modulo a
// power of ten or compare it with small ones, so its last digits, below one more, choose alike.
fn huge(whole: &str) -> u64 {
    const KEPT_DIGITS: usize = 18;
    const ABOVE: u64 = 1_000_000_000_000_000_000;

    whole
        .get(whole.len().saturating_sub(KEPT_DIGITS)..)
        .and_then(|digits| digits.parse::<u64>().ok())
        .map_or(u64::MAX, |digits| ABOVE + digits)
}
