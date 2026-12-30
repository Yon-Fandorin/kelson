//! Compares what compiled messages show with what `fluent-bundle` shows for the same files. The
//! compiled side is read by `kelson_i18n`, as a program reads it. The cases in which the two are
//! meant to differ are in [`differences`].

mod both;
mod cases;
mod categories;
mod differences;
mod generated;
mod random;
mod reference;
mod samples;
mod writer;
