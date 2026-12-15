/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The memory limit, each phase's time limit and the renderer, each read from a command-line
//! option, an environment variable, the project file or the default, in that order.

use std::collections::BTreeMap;
use std::time::Duration;

use golf_live_protocol::Phase;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

/// Where a setting's value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Option,
    Environment,
    Project,
    Default,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setting<T> {
    pub value: T,
    pub source: Source,
}

/// Why a setting's text does not read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SettingError {
    #[error("{0:?} is not a size such as 8GiB or off")]
    Size(String),
    #[error("{0:?} has a unit that is not B, KB, KiB, MB, MiB, GB or GiB")]
    Unit(String),
    #[error("{0:?} is not a number of seconds")]
    Seconds(String),
    #[error("the renderer {0:?} is not cpu or none")]
    Renderer(String),
    #[error("there is no such setting; the settings are {0}")]
    Unknown(String),
}

/// A setting that does not read, and its name.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{key}: {error}")]
pub struct ResolveError {
    pub key: String,
    pub error: SettingError,
}

/// What the worker draws images with: the CPU renderer, or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RendererChoice {
    Cpu,
    None,
}

impl RendererChoice {
    fn parse(text: &str) -> Result<Self, SettingError> {
        match text {
            "cpu" => Ok(Self::Cpu),
            "none" => Ok(Self::None),
            other => Err(SettingError::Renderer(other.to_owned())),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The worker's memory limit in bytes, or none.
    pub memory_limit: Setting<Option<u64>>,
    pub limits: BTreeMap<Phase, Setting<Duration>>,
    pub renderer: Setting<RendererChoice>,
}

/// What the command line gave, as text, by setting name (`memory-limit`, `timeout-script`,
/// `renderer`).
pub type Given = BTreeMap<String, String>;

/// A size such as `8GiB`, `512MB`, `2048` (bytes) or `off`.
pub fn parse_size(text: &str) -> Result<Option<u64>, SettingError> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("off") || text.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number
        .parse()
        .map_err(|_| SettingError::Size(text.to_owned()))?;
    let scale: f64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1.,
        "k" | "kb" => 1e3,
        "kib" => 1024.,
        "m" | "mb" => 1e6,
        "mib" => 1024. * 1024.,
        "g" | "gb" => 1e9,
        "gib" => 1024. * 1024. * 1024.,
        "t" | "tb" => 1e12,
        "tib" => 1024f64.powi(4),
        _ => return Err(SettingError::Unit(text.to_owned())),
    };
    Ok(Some((number * scale) as u64))
}

fn parse_seconds(text: &str) -> Result<Duration, SettingError> {
    text.trim()
        .trim_end_matches('s')
        .parse::<f64>()
        .ok()
        .filter(|s| *s > 0.)
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
        .ok_or_else(|| SettingError::Seconds(text.to_owned()))
}

/// The seconds environment variable `name` gives, where it gives a number of seconds.
pub fn seconds_from(name: &str) -> Option<Duration> {
    parse_seconds(&std::env::var(name).ok()?).ok()
}

/// The bytes of the line `key: N kB` in a file of Linux's `/proc`, where it can be read.
pub fn proc_bytes(file: &str, key: &str) -> Option<u64> {
    let text = std::fs::read_to_string(file).ok()?;
    let kib = text
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?;
    Some(kib * 1024)
}

/// Total physical memory at or below which the default limit uses three-quarters of RAM.
const SMALL_MEMORY_BYTES: u64 = 8 << 30;
/// Total physical memory at or above which the default limit uses half of RAM.
const LARGE_MEMORY_BYTES: u64 = 16 << 30;

fn default_memory_limit_for(total: u64) -> u64 {
    if total <= SMALL_MEMORY_BYTES {
        total * 3 / 4
    } else if total >= LARGE_MEMORY_BYTES {
        total / 2
    } else {
        // Linearly ramp the fraction from 3/4 at SMALL_MEMORY_BYTES to 1/2 at LARGE_MEMORY_BYTES.
        let span = u128::from(LARGE_MEMORY_BYTES - SMALL_MEMORY_BYTES);
        let above = u128::from(total - SMALL_MEMORY_BYTES);
        let numerator = 3 * span - above;
        (u128::from(total) * numerator / (4 * span)) as u64
    }
}

fn default_memory_limit() -> Option<u64> {
    proc_bytes("/proc/meminfo", "MemTotal").map(default_memory_limit_for)
}

/// Reads a renamed user setting and gives a warning when only its old name is set.
pub fn environment_value(
    name: &str,
    environment: &dyn Fn(&str) -> Option<String>,
) -> (Option<String>, Option<String>) {
    if let Some(value) = environment(name) {
        return (Some(value), None);
    }
    let supported = matches!(
        name,
        "GOLF_LIVE_RENDERER" | "GOLF_LIVE_WORKER" | "GOLF_LIVE_MEMORY_LIMIT" | "GOLF_LIVE_SCRIPTS"
    ) || name.starts_with("GOLF_LIVE_TIMEOUT_");
    let Some(old) = supported.then(|| name.replacen("GOLF_LIVE_", "GOLF_MCP_", 1)) else {
        return (None, None);
    };
    match environment(&old) {
        Some(value) => (
            Some(value),
            Some(format!("{old} is deprecated; rename it to {name}")),
        ),
        None => (None, None),
    }
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

impl Settings {
    /// Reads each setting from `given`, the environment, the project file's `settings`, or its
    /// default.
    pub fn resolve(
        given: &Given,
        environment: &dyn Fn(&str) -> Option<String>,
        project: &BTreeMap<String, Value>,
    ) -> Result<Self, ResolveError> {
        fn pick<T>(
            key: &str,
            variable: &str,
            given: &Given,
            environment: &dyn Fn(&str) -> Option<String>,
            project: &BTreeMap<String, Value>,
            parse: impl Fn(&str) -> Result<T, SettingError>,
            default: T,
        ) -> Result<Setting<T>, ResolveError> {
            let found = given
                .get(key)
                .map(|t| (t.clone(), Source::Option))
                .or_else(|| environment(variable).map(|t| (t, Source::Environment)))
                .or_else(|| project.get(key).map(|v| (text_of(v), Source::Project)));
            match found {
                Some((text, source)) => Ok(Setting {
                    value: parse(&text).map_err(|error| ResolveError {
                        key: key.to_owned(),
                        error,
                    })?,
                    source,
                }),
                None => Ok(Setting {
                    value: default,
                    source: Source::Default,
                }),
            }
        }
        let known = ["memory-limit".to_owned(), "renderer".to_owned()]
            .into_iter()
            .chain(Phase::ALL.iter().map(|p| p.setting()))
            .collect::<Vec<_>>();
        if let Some(key) = project.keys().find(|k| !known.contains(k)) {
            return Err(ResolveError {
                key: key.clone(),
                error: SettingError::Unknown(known.join(", ")),
            });
        }
        let memory_limit = pick(
            "memory-limit",
            "GOLF_LIVE_MEMORY_LIMIT",
            given,
            environment,
            project,
            parse_size,
            default_memory_limit(),
        )?;
        let limits = Phase::ALL
            .iter()
            .map(|&phase| {
                pick(
                    &phase.setting(),
                    &phase.environment_variable(),
                    given,
                    environment,
                    project,
                    parse_seconds,
                    phase.default_limit(),
                )
                .map(|s| (phase, s))
            })
            .collect::<Result<_, _>>()?;
        let renderer = pick(
            "renderer",
            "GOLF_LIVE_RENDERER",
            given,
            environment,
            project,
            RendererChoice::parse,
            RendererChoice::Cpu,
        )?;
        Ok(Self {
            memory_limit,
            limits,
            renderer,
        })
    }

    pub fn limit(&self, phase: Phase) -> Duration {
        self.limits
            .get(&phase)
            .map_or(phase.default_limit(), |s| s.value)
    }

    /// The values that change how the worker runs, without where each came from.
    pub fn values(&self) -> Value {
        json!({
            "memory-limit": self.memory_limit.value,
            "renderer": self.renderer.value.name(),
            "limits": self
                .limits
                .iter()
                .map(|(phase, s)| (phase.setting(), s.value.as_secs_f64()))
                .collect::<BTreeMap<_, _>>(),
        })
    }

    /// The settings in force and where each came from.
    pub fn report(&self) -> Value {
        let memory = json!({
            "value": self.memory_limit.value.map(|b| format!("{:.2} GiB", b as f64 / 1024f64.powi(3))),
            "bytes": self.memory_limit.value,
            "from": self.memory_limit.source,
        });
        let renderer = json!({"value": self.renderer.value.name(), "from": self.renderer.source});
        let limits = self.limits.iter().map(|(phase, s)| {
            (
                phase.setting(),
                json!({"value": s.value.as_secs_f64(), "from": s.source}),
            )
        });
        Value::Object(
            [("memory-limit".to_owned(), memory)]
                .into_iter()
                .chain(limits)
                .chain([("renderer".to_owned(), renderer)])
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renamed_environment_settings_prefer_new_names_and_warn_on_old_names() {
        let old = |name: &str| (name == "GOLF_MCP_TIMEOUT_SCRIPT").then(|| "20".into());
        assert_eq!(
            environment_value("GOLF_LIVE_TIMEOUT_SCRIPT", &old),
            (
                Some("20".into()),
                Some(
                    "GOLF_MCP_TIMEOUT_SCRIPT is deprecated; rename it to GOLF_LIVE_TIMEOUT_SCRIPT"
                        .into()
                )
            )
        );
        let both = |name: &str| match name {
            "GOLF_LIVE_WORKER" => Some("new".into()),
            "GOLF_MCP_WORKER" => Some("old".into()),
            _ => None,
        };
        assert_eq!(
            environment_value("GOLF_LIVE_WORKER", &both),
            (Some("new".into()), None)
        );
        assert_eq!(
            environment_value("GOLF_LIVE_TEST_WORKER_IDLE", &old),
            (None, None)
        );
        let settings = Settings::resolve(
            &Given::new(),
            &|name| environment_value(name, &old).0,
            &BTreeMap::new(),
        )
        .expect("old timeout is accepted");
        assert_eq!(settings.limit(Phase::Script), Duration::from_secs(20));
    }

    #[test]
    fn compare_assemblies_uses_the_compare_deadline() {
        let empty = BTreeMap::new();
        let defaults = Settings::resolve(&Given::new(), &|_| None, &empty).expect("defaults");
        assert_eq!(
            defaults
                .limits
                .keys()
                .map(|phase| phase.name())
                .collect::<Vec<_>>(),
            [
                "prepare", "script", "validate", "measure", "mesh", "step", "render", "export",
                "compare"
            ]
        );
        assert_eq!(defaults.limit(Phase::Compare).as_secs(), 120);
        let project = BTreeMap::from([("timeout-compare".into(), json!(30))]);
        let environment = |name: &str| (name == "GOLF_LIVE_TIMEOUT_COMPARE").then(|| "20".into());
        let cli = crate::Cli::try_parse_from(["golf", "--timeout-compare", "10", "context"]);
        use clap::Parser;
        let given = crate::given(&cli.expect("compare timeout parses").options);
        for (given, env, project, seconds, source) in [
            (
                &given,
                &environment as &dyn Fn(&str) -> Option<String>,
                &project,
                10,
                Source::Option,
            ),
            (
                &Given::new(),
                &environment,
                &project,
                20,
                Source::Environment,
            ),
            (&Given::new(), &(|_| None), &project, 30, Source::Project),
        ] {
            let settings = Settings::resolve(given, env, project).expect("compare settings");
            assert_eq!(
                settings.limits[&Phase::Compare],
                Setting {
                    value: Duration::from_secs(seconds),
                    source
                }
            );
        }
    }

    #[test]
    fn sizes_read_with_their_units() {
        assert_eq!(parse_size("8GiB"), Ok(Some(8 << 30)));
        assert_eq!(parse_size("512 MB"), Ok(Some(512_000_000)));
        assert_eq!(parse_size("2048"), Ok(Some(2048)));
        assert_eq!(parse_size("off"), Ok(None));
        assert_eq!(
            parse_size("lots"),
            Err(SettingError::Size("lots".to_owned()))
        );
        assert_eq!(
            parse_size("3 cups"),
            Err(SettingError::Unit("3 cups".to_owned()))
        );
    }

    #[test]
    fn an_option_wins_over_the_environment_and_the_project_file() {
        let given = Given::from([("timeout-script".to_owned(), "300".to_owned())]);
        let environment = |name: &str| match name {
            "GOLF_LIVE_TIMEOUT_SCRIPT" => Some("200".to_owned()),
            "GOLF_LIVE_TIMEOUT_MESH" => Some("90".to_owned()),
            "GOLF_LIVE_MEMORY_LIMIT" => Some("off".to_owned()),
            _ => None,
        };
        let project = BTreeMap::from([
            ("timeout-mesh".to_owned(), json!(30)),
            ("timeout-step".to_owned(), json!(45)),
            ("renderer".to_owned(), json!("none")),
        ]);
        let settings =
            Settings::resolve(&given, &environment, &project).expect("every setting reads");
        let limit = |p: Phase| {
            let s = &settings.limits[&p];
            (s.value.as_secs(), s.source)
        };
        assert_eq!(limit(Phase::Script), (300, Source::Option));
        assert_eq!(limit(Phase::Mesh), (90, Source::Environment));
        assert_eq!(limit(Phase::Step), (45, Source::Project));
        assert_eq!(limit(Phase::Render), (60, Source::Default));
        assert_eq!(settings.memory_limit.value, None);
        assert_eq!(settings.memory_limit.source, Source::Environment);
        assert_eq!(settings.renderer.value, RendererChoice::None);
    }

    #[test]
    fn a_misspelt_setting_and_a_limit_too_long_to_keep_are_refused() {
        let project = BTreeMap::from([("timeout-scirpt".to_owned(), json!(30))]);
        let error = Settings::resolve(&Given::new(), &|_| None, &project)
            .expect_err("a setting there is none of");
        assert_eq!(error.key, "timeout-scirpt");
        assert!(matches!(error.error, SettingError::Unknown(_)), "{error}");
        assert_eq!(
            parse_seconds("1e20"),
            Err(SettingError::Seconds("1e20".to_owned()))
        );
    }

    #[test]
    fn default_memory_limit_ramps_from_three_quarters_to_half() {
        let gib = |n: u64| n << 30;
        assert_eq!(default_memory_limit_for(gib(4)), gib(3));
        assert_eq!(default_memory_limit_for(gib(8)), gib(6));
        assert_eq!(default_memory_limit_for(gib(10)), gib(10) * 11 / 16);
        assert_eq!(default_memory_limit_for(gib(12)), gib(12) * 5 / 8);
        assert_eq!(default_memory_limit_for(gib(14)), gib(14) * 9 / 16);
        assert_eq!(default_memory_limit_for(gib(16)), gib(8));
        assert_eq!(default_memory_limit_for(gib(32)), gib(16));
    }

    #[test]
    fn a_bad_value_names_its_setting() {
        let given = Given::from([("timeout-mesh".to_owned(), "-1".to_owned())]);
        let error = Settings::resolve(&given, &|_| None, &BTreeMap::new())
            .expect_err("a negative time limit");
        assert_eq!(
            error,
            ResolveError {
                key: "timeout-mesh".to_owned(),
                error: SettingError::Seconds("-1".to_owned()),
            }
        );
    }
}
