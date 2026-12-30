//! Logs the validated order limit and exits.
//!
//! Run `cargo run -p kelson --example settings`. The default limit is 10.
//! Set `KELSON__SHOP__MAX_ORDERS=25` to override it or use `0` to see
//! validation fail before the task starts.

use std::process;

use kelson::{
    App, RunError,
    config::{serde::Deserialize, validator::Validate},
};

#[derive(Deserialize, Validate)]
#[serde(crate = "kelson::config::serde")]
#[validate(crate = "kelson::config::validator")]
struct ShopConfig {
    #[validate(range(min = 1))]
    max_orders: u16,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let result = App::new("shop")
        .configure(|config| config.default_value("shop.max_orders", 10))
        .config_section::<ShopConfig>("shop")
        .run_with(|cx| async move {
            let shop = cx.config::<ShopConfig>()?;
            tracing::info!(max_orders = shop.max_orders, "order limit");

            Ok(())
        })
        .await;

    match result {
        Err(RunError::Forced) => process::exit(130),
        other => other,
    }
}
