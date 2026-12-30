//! The settings types and variable name that more than one group of configuration tests uses.

#[cfg(feature = "schema")]
use kelson_config::schemars::JsonSchema;
use kelson_config::{SecretString, serde::Deserialize, validator::Validate};
use serde_json::Value;

pub const MAX_ORDERS_VARIABLE: &str = "KELSON__SHOP__MAX_ORDERS";

#[derive(Debug, Deserialize, Validate)]
pub struct Shop {
    #[validate(range(min = 1))]
    pub max_orders: u16,
    pub label: Option<String>,
    #[validate(nested)]
    pub stores: Option<Vec<Store>>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Validate)]
pub struct Store {
    #[validate(length(min = 2))]
    pub name: String,
}

#[derive(Debug, Deserialize, Validate)]
pub struct Text {
    pub value: String,
}

#[derive(Debug, Deserialize, Validate)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(crate = "kelson_config::schemars"))]
pub struct Credentials {
    pub password: SecretString,
}

// Takes a section as the values that the file holds.
#[derive(Debug, Deserialize, Validate)]
#[serde(transparent)]
pub struct Untyped {
    pub value: Value,
}
