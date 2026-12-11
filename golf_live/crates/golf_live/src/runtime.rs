/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

use serde::Serialize;

mod cache;

pub(crate) use cache::local_assets;

const CDN: &str = "https://cdn.jsdelivr.net/npm";

pub(crate) const NPM_FILES: [&str; 8] = [
    "cinema.js",
    "worker.js",
    "golf_js.js",
    "golf_js_bg.wasm",
    "golf_js_wasm.js",
    "LICENSE-three.txt",
    "LICENSE-golf-MIT.txt",
    "LICENSE-golf-APACHE.txt",
];

#[derive(Debug, thiserror::Error)]
pub(crate) enum RuntimeError {
    #[error("Unsupported Golf release identity: channel {channel:?}, source-version {version:?}")]
    Identity { channel: String, version: String },
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Invalid runtime manifest {0}")]
    Manifest(PathBuf),
    #[error(
        "Cannot download {url}: {detail}. Runtime cache: {cache}. Connect once to populate it; a verified cache works offline. GOLF_LIVE_ASSETS can supply a local runtime."
    )]
    Download {
        url: String,
        cache: PathBuf,
        detail: String,
    },
    #[error(
        "Runtime SHA-256 mismatch for {url} in {cache}: expected {expected}, got {actual}. Refusing these bytes."
    )]
    Hash {
        url: String,
        cache: PathBuf,
        expected: String,
        actual: String,
    },
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub(crate) enum Runtime {
    Bundled,
    Npm {
        version: String,
        cinema_url: String,
        kernel_url: String,
    },
}

pub(crate) fn npm_version(source: &str) -> Option<String> {
    fn number(text: &str) -> bool {
        !text.is_empty()
            && text.bytes().all(|byte| byte.is_ascii_digit())
            && (text == "0" || !text.starts_with('0'))
    }
    let (base, phase) = [".dev", "rc", "a", "b"]
        .into_iter()
        .find_map(|phase| {
            source
                .split_once(phase)
                .map(|(base, n)| (base, Some((phase, n))))
        })
        .unwrap_or((source, None));
    let parts = base.split('.').collect::<Vec<_>>();
    if parts.len() != 3 || !parts.iter().all(|part| number(part)) {
        return None;
    }
    match phase {
        Some((phase, n)) if number(n) => {
            Some(format!("{base}-{}.{n}", phase.trim_start_matches('.')))
        }
        Some(_) => None,
        None => Some(base.to_owned()),
    }
}

/// A `golf_js.js` that re-exports the bindings at `bindings`. Explicit init arguments pass through;
/// the default init compiles the base64 module at `base64`, as artifacts block WASM fetches.
pub(crate) fn kernel_shim(bindings: &str, base64: &str) -> String {
    format!(
        "export * from '{bindings}';\nimport init from '{bindings}';\nexport default async function(options) {{\n  if (options !== undefined) return init(options);\n  const {{default: text}} = await import('{base64}');\n  return init({{module_or_path: Uint8Array.from(atob(text), c => c.charCodeAt(0))}});\n}}\n"
    )
}

impl Runtime {
    pub(crate) fn select(channel: Option<&str>, source: &str) -> Result<Self, RuntimeError> {
        if !matches!(channel, Some("full" | "beta")) {
            return Ok(Self::Bundled);
        }
        let version = npm_version(source)
            .filter(|version| match channel {
                Some("full") => !version.contains('-'),
                Some("beta") => version.contains("-dev."),
                _ => false,
            })
            .ok_or_else(|| RuntimeError::Identity {
                channel: channel.unwrap_or_default().to_owned(),
                version: source.to_owned(),
            })?;
        Ok(Self::Npm {
            cinema_url: format!("{CDN}/@design-once/cinema-js@{version}/cinema.js"),
            kernel_url: format!("{CDN}/@design-once/golf-js@{version}/golf_js.js"),
            version,
        })
    }

    pub(crate) fn installed() -> Result<Self, RuntimeError> {
        let channel = crate::build_id::channel();
        if !matches!(channel, Some("full" | "beta")) {
            return Ok(Self::Bundled);
        }
        let exe = std::env::current_exe()?;
        let root = exe
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| io::Error::other("Missing distribution directory"))?;
        Self::select(
            channel,
            fs::read_to_string(root.join("source-version"))?.trim_end_matches(['\r', '\n']),
        )
    }

    pub(crate) fn assets(&self) -> io::Result<PathBuf> {
        match self {
            Self::Bundled => Ok(crate::live::runtime_assets()?.folder),
            Self::Npm { .. } => crate::live::page_assets(),
        }
    }

    pub(crate) fn shim(&self, name: &str) -> Option<String> {
        let Self::Npm {
            cinema_url,
            kernel_url,
            ..
        } = self
        else {
            return None;
        };
        match name {
            "cinema.js" => Some(format!("export * from '{cinema_url}';\n")),
            // wasm-bindgen's no-argument init fetches WASM, which artifacts block. Keep explicit
            // init arguments intact; only the default uses the matching package's base64 module.
            "golf_js.js" => Some(kernel_shim(
                kernel_url,
                &kernel_url.replace("/golf_js.js", "/golf_js_wasm.js"),
            )),
            _ => None,
        }
    }

    pub(crate) fn includes(&self, name: &str) -> bool {
        matches!(self, Self::Bundled) || !NPM_FILES.contains(&name) || self.shim(name).is_some()
    }

    pub(crate) fn read(&self, assets: &Path, name: &str) -> io::Result<Vec<u8>> {
        self.shim(name)
            .map_or_else(|| fs::read(assets.join(name)), |text| Ok(text.into_bytes()))
    }
}

#[cfg(test)]
pub(crate) fn test_assets(folder: &Path) {
    fs::create_dir_all(folder.join("components")).expect("fixture components");
    for name in crate::live::runtime_file_names()
        .chain(crate::live::PAGE_FILES)
        .chain([
            "stage.js",
            "components/viewer.js",
            "components/selection.js",
            "components/revisions.js",
        ])
    {
        fs::write(folder.join(name), name).expect("fixture runtime file");
    }
    fs::write(folder.join("golf_js_wasm.js"), "export default \"YQ==\";\n")
        .expect("fixture base64 module");
    for name in ["stage.html", "live.html"] {
        fs::write(
            folder.join(name),
            "<html lang=\"en\"><script type=\"module\" src=\"./stage.js\"></script></body></html>",
        )
        .expect("fixture HTML");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(not(buck_build), ignore = "needs Node, from the Buck build")]
    fn generated_modules_run_with_matching_local_packages() {
        let dir = tempfile::tempdir().expect("modules");
        let root = dir.path();
        fs::write(root.join("package.json"), r#"{"type":"module"}"#).expect("package");
        let cinema = root.join("@design-once/cinema-js@1.2.3");
        let kernel = root.join("@design-once/golf-js@1.2.3");
        fs::create_dir_all(&cinema).expect("cinema package");
        fs::create_dir_all(&kernel).expect("kernel package");
        fs::write(
            cinema.join("cinema.js"),
            "globalThis.cinemaLoaded = true; export const viewer = 42;\n",
        )
        .expect("cinema fixture");
        fs::write(
            kernel.join("golf_js.js"),
            "export const initSync = x => x; export default async x => x;\n",
        )
        .expect("kernel fixture");
        fs::write(kernel.join("golf_js_wasm.js"), "export default 'YQ==';\n")
            .expect("base64 fixture");
        let runtime = Runtime::select(Some("full"), "1.2.3").expect("runtime");
        let local = url::Url::from_directory_path(root)
            .expect("local CDN")
            .to_string();
        for name in ["cinema.js", "golf_js.js"] {
            fs::write(
                root.join(name),
                runtime
                    .shim(name)
                    .expect("shim")
                    .replace("https://cdn.jsdelivr.net/npm/", &local),
            )
            .expect("write shim");
        }
        fs::write(
            root.join("check.mjs"),
            r#"
import { viewer } from './cinema.js';
import init, { initSync } from './golf_js.js';
if (!globalThis.cinemaLoaded || viewer !== 42) throw Error('Cinema side effects or exports');
if (initSync('explicit') !== 'explicit') throw Error('initSync');
if (await init('explicit') !== 'explicit') throw Error('explicit init');
const bytes = (await init()).module_or_path;
if (bytes.length !== 1 || bytes[0] !== 97) throw Error('base64 init');
"#,
        )
        .expect("check script");
        let Some(node) = option_env!("GOLF_TEST_NODE") else {
            panic!("Buck sets GOLF_TEST_NODE");
        };
        let output = std::process::Command::new(node)
            .arg(root.join("check.mjs"))
            .output()
            .expect("run Node");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn exact_versions_and_channel_pairing() {
        for (source, expected) in [
            ("1.2.3", Some("1.2.3")),
            ("0.0.0.dev1796603178", Some("0.0.0-dev.1796603178")),
            ("1.2.3a1", Some("1.2.3-a.1")),
            ("1.2.3b0", Some("1.2.3-b.0")),
            ("1.2.3rc2", Some("1.2.3-rc.2")),
            ("01.2.3", None),
            ("1.2.3.dev01", None),
            ("1.2", None),
            ("1.2.3-dev.1", None),
            ("1.2.3\n", None),
            ("1.2.3';", None),
        ] {
            assert_eq!(npm_version(source).as_deref(), expected);
        }
        for channel in [None, Some("dev"), Some("branch-test")] {
            assert_eq!(
                Runtime::select(channel, "unreleased").expect("local runtime"),
                Runtime::Bundled
            );
        }
        assert!(Runtime::select(Some("full"), "1.2.3").is_ok());
        assert!(Runtime::select(Some("beta"), "1.2.3.dev123").is_ok());
        assert!(Runtime::select(Some("full"), "1.2.3.dev123").is_err());
        assert!(Runtime::select(Some("beta"), "1.2.3").is_err());
    }

    #[test]
    #[cfg_attr(
        not(buck_build),
        ignore = "needs the release script's examples, from the Buck build"
    )]
    fn version_conversion_agrees_with_release_python() {
        let path = std::env::var_os("GOLF_NPM_VERSION_EXAMPLES").expect("Buck version examples");
        let examples: Vec<(String, Option<String>)> =
            serde_json::from_slice(&fs::read(path).expect("reference examples"))
                .expect("JSON examples");
        for (source, expected) in examples {
            assert_eq!(npm_version(&source), expected, "source version {source:?}");
        }
    }

    #[test]
    fn direct_kernel_shim_initializes_base64_and_preserves_explicit_arguments() {
        let dir = tempfile::tempdir().expect("module fixture");
        fs::write(dir.path().join("package.json"), r#"{"type":"module"}"#).expect("ES modules");
        fs::write(
            dir.path().join("golf_js.js"),
            "export const named = 42; export default options => options;",
        )
        .expect("binding stub");
        fs::write(
            dir.path().join("golf_js_wasm.js"),
            "export default 'AGFzbQ==';",
        )
        .expect("base64 stub");
        let runtime = Runtime::Npm {
            version: "1.2.3".into(),
            cinema_url: String::new(),
            kernel_url: url::Url::from_file_path(dir.path().join("golf_js.js"))
                .expect("file URL")
                .to_string(),
        };
        fs::write(
            dir.path().join("shim.js"),
            runtime.shim("golf_js.js").expect("kernel shim"),
        )
        .expect("write shim");
        let output = std::process::Command::new("node").current_dir(dir.path())
            .args(["--input-type=module", "--eval", "import assert from 'node:assert/strict'; import init, {named} from './shim.js'; assert.equal(named, 42); assert.deepEqual([...((await init()).module_or_path)], [0,97,115,109]); const options = {module_or_path: 'explicit'}; assert.equal(await init(options), options);"])
            .output().expect("run module initialization test");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn shims_keep_the_real_module_on_the_exact_package_url() {
        let runtime = Runtime::select(Some("beta"), "1.2.3.dev123").expect("beta identity");
        assert_eq!(
            runtime.shim("cinema.js").expect("Cinema shim"),
            "export * from 'https://cdn.jsdelivr.net/npm/@design-once/cinema-js@1.2.3-dev.123/cinema.js';\n"
        );
        let kernel = runtime.shim("golf_js.js").expect("kernel shim");
        assert!(kernel.contains("@design-once/golf-js@1.2.3-dev.123/golf_js_wasm.js"));
        assert!(kernel.contains("if (options !== undefined) return init(options)"));
        assert!(!kernel.contains("fetch("));
        assert_eq!(
            crate::live::runtime_file_names()
                .filter(|name| runtime.includes(name))
                .collect::<Vec<_>>(),
            ["cinema.js", "golf-feed.js", "golf_js.js"]
        );
    }
}
