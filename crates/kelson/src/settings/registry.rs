use std::{
    any::{Any, TypeId},
    collections::HashMap,
    time::Duration,
};

use kelson_config::{Config, Diagnostic, Settings, deserialize_duration, validator::Validate};
use kelson_lifecycle::Shutdown;
use serde::{Deserialize, de::DeserializeOwned};

use super::{
    StartupError, diagnostics::hide_header_name, logging::Logging, prepared::Prepared,
    rust_log::RustLog,
};

const BUILT_INS: [&str; 3] = ["app", "telemetry", "lifecycle"];

type Value = Box<dyn Any + Send + Sync>;

#[derive(Default)]
pub struct Registry(Vec<Registration>);

struct Registration {
    name: String,
    id: TypeId,
    read: fn(&Settings, &str, &mut Vec<Diagnostic>) -> Result<Value, Diagnostic>,
}

pub struct State {
    pub name: String,
    pub warnings: Vec<Diagnostic>,
    pub shutdown: Shutdown,
    #[cfg(feature = "otlp")]
    pub otlp_enabled: bool,
    values: HashMap<TypeId, Value>,
}

#[derive(Deserialize, Validate)]
#[validate(crate = "kelson_config::validator")]
struct Identity {
    name: String,
}

#[derive(Deserialize, Validate)]
#[validate(crate = "kelson_config::validator")]
struct Budgets {
    #[serde(deserialize_with = "deserialize_duration")]
    shutdown_delay: Duration,
    #[serde(deserialize_with = "deserialize_duration")]
    shutdown_timeout: Duration,
}

pub fn defaults(name: String) -> Config {
    Config::new()
        .default_value("app.name", name)
        .default_value("telemetry.level", "info")
        .default_value("telemetry.format", "pretty")
        .default_value("lifecycle.shutdown_delay", "0s")
        .default_value("lifecycle.shutdown_timeout", "30s")
}

impl Registry {
    pub fn register<T: DeserializeOwned + Validate + Send + Sync + 'static>(
        &mut self,
        name: String,
    ) {
        self.0.push(Registration {
            name,
            id: TypeId::of::<T>(),
            read: |settings, name, warnings| {
                let section = settings.section::<T>(name)?;
                warnings.extend(section.warnings);

                Ok(Box::new(section.value))
            },
        });
    }

    pub fn prepare(self, config: Config) -> Result<Prepared, StartupError> {
        let mut names = BUILT_INS.to_vec();
        for (index, entry) in self.0.iter().enumerate() {
            if entry.name.trim().is_empty()
                || names.contains(&entry.name.as_str())
                || self.0[..index].iter().any(|other| entry.id == other.id)
            {
                return Err(StartupError::Registration(entry.name.clone()));
            }

            names.push(&entry.name);
        }

        let rust_log = RustLog::read(&config);
        let settings = config.load().map_err(hide_header_name)?;
        let mut warnings = settings.unknown_sections(&names);
        let identity = settings.section::<Identity>("app")?;
        let name = identity.value.name;
        if name.trim().is_empty() {
            return Err(settings
                .diagnostic("app", &["name"], "blank service name")
                .into());
        }

        let mut logging = settings
            .section::<Logging>("telemetry")
            .map_err(hide_header_name)?;
        rust_log.apply(&settings, &mut logging.value);
        #[cfg(feature = "otlp")]
        let otlp_enabled = logging.value.otlp_enabled();
        let telemetry = logging.value.config(&settings, &name)?;
        let budgets = settings.section::<Budgets>("lifecycle")?;
        let shutdown = Shutdown::new(budgets.value.shutdown_delay, budgets.value.shutdown_timeout);

        warnings.extend(identity.warnings);
        warnings.extend(logging.warnings);
        warnings.extend(budgets.warnings);

        let mut values = HashMap::new();
        for entry in self.0 {
            let value = (entry.read)(&settings, &entry.name, &mut warnings)?;
            values.insert(entry.id, value);
        }

        Ok(Prepared::new(
            State {
                name,
                warnings,
                shutdown,
                #[cfg(feature = "otlp")]
                otlp_enabled,
                values,
            },
            settings,
            telemetry,
            rust_log,
        ))
    }
}

impl State {
    pub fn get<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.values.get(&TypeId::of::<T>())?.downcast_ref()
    }
}
