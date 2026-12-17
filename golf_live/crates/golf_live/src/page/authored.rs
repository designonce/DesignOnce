/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use serde_json::Value;
use serde_json::json;
use sha2::Digest;

use crate::live;
use crate::model_artifacts;
use crate::project::Project;
use crate::settings;
use crate::worker;

#[cfg(test)]
#[path = "authored_tests.rs"]
mod tests;

fn private_output() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Move private Golf model and report data outside pages/",
    )
}

pub(crate) fn check_public_file(path: &Path) -> io::Result<()> {
    if let Some(digest) = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".pickle"))
        && digest.len() == 64
        && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(private_output());
    }
    Ok(())
}

/// Recognize a Golf store without reserving a web app's manifest or asset directory names.
pub(crate) fn check_public_folder(folder: &Path) -> io::Result<()> {
    let generated = folder.join("payloads").is_dir() || folder.join("generations").is_dir();
    let locked = folder.join(".lock").is_file();
    if generated && locked {
        return Err(private_output());
    }
    let manifest = folder.join("manifest.json");
    if manifest.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        let file = fs::File::open(manifest)?;
        if let Ok(value) = serde_json::from_reader::<_, Value>(io::BufReader::new(file))
            && (value["format"] == "golf-report"
                || (value["pickle_protocol"].is_number()
                    && value["payloads"]["python"].is_string()
                    && (value["snapshot"].is_object()
                        || value["payloads"]["geometry"].is_string())))
        {
            return Err(private_output());
        }
    }
    Ok(())
}

pub(crate) fn page_files(
    root: &Path,
    folder: &Path,
    files: &mut BTreeMap<String, PathBuf>,
) -> io::Result<()> {
    check_public_folder(folder)?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            page_files(root, &path, files)?;
        } else if kind.is_file() {
            check_public_file(&path)?;
            let name = path
                .strip_prefix(root)
                .map_err(io::Error::other)?
                .to_str()
                .ok_or_else(|| io::Error::other("Page filename must be UTF-8"))?
                .replace(std::path::MAIN_SEPARATOR, "/");
            files.insert(name, path);
        } else {
            return Err(io::Error::other(format!(
                "Unsupported page file {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn write_json(path: &Path, value: &Value) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing publish directory"))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.persist(path)?;
    Ok(())
}

fn ensure_directory(root: &Path, path: &Path) -> io::Result<()> {
    let mut directory = root.to_owned();
    for component in path
        .strip_prefix(root)
        .map_err(io::Error::other)?
        .components()
    {
        let std::path::Component::Normal(name) = component else {
            return Err(io::Error::other("Invalid publish directory"));
        };
        directory.push(name);
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if !directory.symlink_metadata()?.is_dir() {
                    return Err(io::Error::other(format!(
                        "Expected a project directory at {}",
                        directory.display()
                    )));
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

const KERNEL_FILES: [&str; 3] = ["golf_js.js", "golf_js_bg.wasm", "golf_js_wasm.js"];

/// The largest base64 text in one published kernel piece. Artifact hosts refuse text files over
/// 16 MB and do not serve `.wasm` files.
const HOSTED_TEXT_PIECE: usize = 8 << 20;

/// The kernel files a hosted page publishes, by served path. They contain no `.wasm` file: the
/// default `golf_js.js` init compiles the base64 module, which the bundled runtime splits into pieces of
/// at most `piece` bytes.
fn hosted_kernel(
    runtime: &crate::runtime::Runtime,
    assets: &Path,
    piece: usize,
) -> io::Result<Vec<(String, Vec<u8>)>> {
    if !matches!(runtime, crate::runtime::Runtime::Bundled) {
        return Ok(vec![(
            "golf_js.js".to_owned(),
            runtime.read(assets, "golf_js.js")?,
        )]);
    }
    let module =
        String::from_utf8(runtime.read(assets, "golf_js_wasm.js")?).map_err(io::Error::other)?;
    let base64 = module
        .trim_end()
        .strip_prefix("export default \"")
        .and_then(|text| text.strip_suffix("\";"))
        .filter(|text| {
            text.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        })
        .ok_or_else(|| io::Error::other("golf_js_wasm.js is not a base64 WASM module"))?;
    let mut files = base64
        .as_bytes()
        .chunks(piece)
        .enumerate()
        .map(|(n, text)| {
            let mut bytes = b"export default \"".to_vec();
            bytes.extend_from_slice(text);
            bytes.extend_from_slice(b"\";\n");
            (format!("golf_js_wasm-{n}.js"), bytes)
        })
        .collect::<Vec<_>>();
    let imports = (0..files.len())
        .map(|n| format!("import p{n} from './golf_js_wasm-{n}.js';\n"))
        .collect::<String>();
    let sum = (0..files.len())
        .map(|n| format!("p{n}"))
        .collect::<Vec<_>>()
        .join(" + ");
    files.push((
        "golf_js_wasm.js".to_owned(),
        format!("{imports}export default {sum};\n").into_bytes(),
    ));
    files.push((
        "golf_js_bindings.js".to_owned(),
        runtime.read(assets, "golf_js.js")?,
    ));
    files.push((
        "golf_js.js".to_owned(),
        crate::runtime::kernel_shim("./golf_js_bindings.js", "./golf_js_wasm.js").into_bytes(),
    ));
    Ok(files)
}

/// Refuses a file the artifact host would refuse: a type it does not serve, or a size over its limit.
fn check_hosted_files(files: &BTreeMap<String, PathBuf>) -> io::Result<()> {
    const TEXT: [&str; 8] = ["html", "js", "mjs", "css", "json", "txt", "md", "csv"];
    const OTHER: [&str; 17] = [
        "svg", "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "woff", "woff2", "ttf", "otf",
        "pdf", "mp4", "webm", "wav", "mp3",
    ];
    files.iter().try_for_each(|(name, path)| {
        let extension = name
            .rsplit_once('.')
            .map_or("", |(_, ext)| ext)
            .to_ascii_lowercase();
        let limit = if TEXT.contains(&extension.as_str()) {
            16_000_000
        } else if OTHER.contains(&extension.as_str()) {
            15_000_000
        } else {
            return Err(io::Error::other(format!(
                "{name} is not a file type the artifact host serves"
            )));
        };
        let bytes = fs::metadata(path)?.len();
        if bytes > limit {
            return Err(io::Error::other(format!(
                "{name} has {bytes} bytes; the artifact host accepts at most {limit}"
            )));
        }
        Ok(())
    })
}

const STILL_LIMIT: u64 = 15_000_000;

fn check_still_png(image: &Path) -> io::Result<()> {
    let bytes = fs::metadata(image)?.len();
    if bytes > STILL_LIMIT {
        return Err(io::Error::other(format!(
            "PNG has {bytes} bytes; host limit is {STILL_LIMIT}"
        )));
    }
    let mut header = [0; 8];
    std::io::Read::read_exact(&mut fs::File::open(image)?, &mut header)?;
    if &header != b"\x89PNG\r\n\x1a\n" {
        return Err(io::Error::other("renderer did not write a PNG"));
    }
    Ok(())
}

fn still_image(
    renderer: (Option<&mut worker::Worker>, Option<&settings::Settings>),
    publication: (&Path, &mut BTreeMap<String, PathBuf>, &mut Vec<Value>),
    id: &str,
    geometry: (&Path, bool, &str),
) -> Option<String> {
    let (worker, settings) = renderer;
    let (out, files, omitted) = publication;
    let (source, overlay, fingerprint) = geometry;
    let key = live::site_push::sha256_hex(format!("{id}:{fingerprint}").as_bytes());
    let name = format!("stills/{key}.png");
    let image = out.join(&name);
    let result = (|| -> io::Result<()> {
        let (Some(worker), Some(settings)) = (worker, settings) else {
            return Err(io::Error::other("CPU renderer is unavailable"));
        };
        if image.exists() {
            fs::remove_file(&image)?;
        }
        worker
            .ask(
                golf_live_protocol::Method::RenderStill {
                    source: source.to_owned(),
                    overlay,
                    fingerprint: fingerprint.to_owned(),
                    image: image.clone(),
                },
                settings,
                &mut |_| {},
                &std::sync::atomic::AtomicBool::new(false),
            )
            .map_err(|failure| match failure {
                worker::Failure::Died(error) | worker::Failure::Reply(error) => {
                    io::Error::other(error.message)
                }
            })?;
        check_still_png(&image)
    })();
    match result {
        Ok(()) => {
            files.insert(name.clone(), image);
            Some(name)
        }
        Err(error) => {
            let _ = fs::remove_file(image);
            omitted.push(json!({"id":id,"reason":error.to_string()}));
            None
        }
    }
}

fn report_has_current_inputs(report: &Value) -> bool {
    report["status"] == "complete" && report["stale_inputs"].as_array().is_some_and(Vec::is_empty)
}

fn prepare_stills(
    project: &Project,
    out: &Path,
    subsequent: bool,
    files: &mut BTreeMap<String, PathBuf>,
) -> io::Result<Value> {
    let catalog = model_artifacts::Catalog::read(&project.root)?;
    let mut manifest = json!({"schema":1,"catalog_id":null,"models":{},"reports":{}});
    let mut omitted = Vec::new();
    let mut count = 0_usize;
    let mut bytes = 0_u64;
    let Some(catalog) = catalog else {
        ensure_directory(out, &out.join("stills"))?;
        let path = out.join("stills/manifest.json");
        write_json(&path, &manifest)?;
        files.insert("stills/manifest.json".into(), path);
        return Ok(json!({"count":0,"bytes":0,"manifest":"stills/manifest.json","omitted":[]}));
    };
    let digest = catalog.digest()?;
    manifest["catalog_id"] = json!(digest);
    let catalog_value = serde_json::to_value(&catalog)?;
    ensure_directory(out, &out.join("stills"))?;
    let configured = model_artifacts::settings(&project.root)?.unwrap_or_default();
    let settings = settings::Settings::resolve(
        &BTreeMap::new(),
        &|name| std::env::var(name).ok(),
        &configured,
    )
    .ok();
    let mut worker = settings
        .as_ref()
        .filter(|settings| settings.renderer.value != settings::RendererChoice::None)
        .and_then(|settings| {
            worker::Worker::start(
                settings,
                worker::Environment::Own,
                &project.root,
                &project.root.join(".golf/worker"),
            )
            .ok()
        })
        .filter(|worker| worker.build.as_deref() == crate::build_id::own());
    let mut draw =
        |id: &str, source: &Path, overlay: bool, fingerprint: &str, omitted: &mut Vec<Value>| {
            let image = still_image(
                (worker.as_mut(), settings.as_ref()),
                (out, files, omitted),
                id,
                (source, overlay, fingerprint),
            )?;
            count += 1;
            bytes += fs::metadata(out.join(&image)).map_or(0, |meta| meta.len());
            Some(image)
        };
    if let Some(models) = catalog_value["models"].as_object() {
        for (name, model) in models {
            let Some(fingerprint) = model["fingerprint"].as_str() else {
                continue;
            };
            let id = format!("model:{name}");
            match model_artifacts::model_folder(&project.root, Some(Path::new(name))) {
                Ok(source) => {
                    if let Some(image) = draw(&id, &source, false, fingerprint, &mut omitted) {
                        manifest["models"][name] = json!({"fingerprint":fingerprint,"image":image});
                    }
                }
                Err(error) => omitted.push(json!({"id":id,"reason":error.to_string()})),
            }
        }
    }
    if let Some(reports) = catalog_value["reports"].as_object() {
        for (name, report) in reports {
            let id = format!("report:{name}");
            if report["summary"]["revision_slider"].is_null() {
                continue;
            }
            if !report_has_current_inputs(report) {
                omitted.push(json!({"id":id,"reason":"report is incomplete or has stale inputs"}));
                continue;
            }
            if !subsequent {
                omitted.push(json!({"id":id,"reason":"run prepare again after analysis to render report stills"}));
                continue;
            }
            let slider = &report["summary"]["revision_slider"];
            let mut stops = Vec::new();
            for (index, stop) in slider["stops"].as_array().into_iter().flatten().enumerate() {
                let Some(key) = stop["key"].as_str() else {
                    continue;
                };
                let Some(overlay) = stop["original"].as_str() else {
                    continue;
                };
                let fingerprint = report["overlays"][overlay]["fingerprint"].as_str();
                let source = catalog.still_overlay(name, overlay);
                let image = match (source, fingerprint) {
                    (Some(source), Some(fingerprint)) => draw(
                        &format!("{id}:stop:{index}"),
                        source,
                        true,
                        fingerprint,
                        &mut omitted,
                    ),
                    _ => {
                        omitted.push(json!({"id":format!("{id}:stop:{index}"),"reason":"missing original overlay"}));
                        None
                    }
                };
                if let (Some(image), Some(fingerprint)) = (image, fingerprint) {
                    stops.push(json!({"key":key,"artifact":stop["source"]["artifact"],"overlay":overlay,"geometry":report["overlays"][overlay]["geometry"],"fingerprint":fingerprint,"image":image}));
                }
            }
            let pairs = slider["pairs"].as_array().into_iter().flatten().enumerate().map(|(index, pair)| {
                let mut item = json!({"from":pair["from"],"to":pair["to"],"method":pair["method"],"skipped":pair["skipped"],"added":null,"removed":null});
                for role in ["added", "removed"] {
                    if let Some(overlay) = pair[role].as_str() {
                        omitted.push(json!({"id":format!("{id}:pair:{index}:{role}"),"overlay":overlay,"reason":"not supported"}));
                    }
                    item[role] = Value::Null;
                }
                item
            }).collect::<Vec<_>>();
            manifest["reports"][name] =
                json!({"inputs":catalog.still_inputs(name),"stops":stops,"pairs":pairs});
        }
    }
    if model_artifacts::Catalog::read(&project.root)?
        .as_ref()
        .map(model_artifacts::Catalog::digest)
        .transpose()?
        != Some(digest)
    {
        files.retain(|name, _| !name.starts_with("stills/"));
        manifest["models"] = json!({});
        manifest["reports"] = json!({});
        omitted.push(json!({"id":"catalog","reason":"catalog changed during still rendering"}));
        count = 0;
        bytes = 0;
    }
    let path = out.join("stills/manifest.json");
    if serde_json::to_vec(&manifest)?.len() > 16_000_000 {
        return Err(io::Error::other(
            "stills manifest exceeds the artifact host text limit",
        ));
    }
    write_json(&path, &manifest)?;
    files.insert("stills/manifest.json".into(), path);
    Ok(json!({"count":count,"bytes":bytes,"manifest":"stills/manifest.json","omitted":omitted}))
}

pub(super) fn prepare(
    project: &Project,
    out: &Path,
    entry_name: &str,
    runtime: &crate::runtime::Runtime,
    assets: &Path,
) -> io::Result<Value> {
    let root = project.root.canonicalize()?;
    let pages = live::confined(&root, "pages")?;
    let invalid_output =
        || io::Error::other("Use a publish directory inside the project and outside pages/");
    if out
        .components()
        .any(|p| p == std::path::Component::ParentDir)
    {
        return Err(invalid_output());
    }
    // Windows canonical paths have a verbatim prefix. The user's absolute path can omit it.
    let project_ancestor = out
        .ancestors()
        .find(|dir| dir.canonicalize().is_ok_and(|dir| dir == root))
        .ok_or_else(invalid_output)?;
    let relative = out
        .strip_prefix(project_ancestor)
        .map_err(io::Error::other)?;
    let out = root.join(relative);
    if relative.as_os_str().is_empty() || out.starts_with(&pages) {
        return Err(invalid_output());
    }
    let mut files = BTreeMap::new();
    page_files(&pages, &pages, &mut files)?;
    let entry_source = files
        .get(entry_name)
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("html"))
        })
        .cloned()
        .ok_or_else(|| {
            io::Error::other(format!("Expected an HTML file in pages/: {entry_name}"))
        })?;
    files.remove("index.html");
    if let Some(name) = files.keys().find(|name| {
        matches!(name.as_str(), "state.json" | "golf-host.json" | "golf")
            || name.starts_with("golf/")
    }) {
        return Err(io::Error::other(format!(
            "{name} is reserved for the Golf host snapshot"
        )));
    }
    ensure_directory(&root, &out)?;
    let prior: Value = if fs::read_dir(&out)?.next().is_some() {
        let prior: Value = serde_json::from_slice(&fs::read(out.join("publish.json"))?)?;
        if prior["schema"] != 2
            || prior["root"] != json!(root)
            || !prior["runtime_hashes"].is_object()
        {
            return Err(io::Error::other(
                "Output has an older or unrelated publish.json; use a new output folder",
            ));
        }
        if prior["runtime"] != json!(runtime) {
            return Err(io::Error::other(
                "Output belongs to a different runtime version; use a new output folder",
            ));
        }
        prior
    } else {
        Value::Null
    };
    let out = out.canonicalize()?;
    if !out.starts_with(&root) || out.starts_with(&pages) {
        return Err(io::Error::other(
            "Use a publish directory inside the project and outside pages/",
        ));
    }
    let mut runtime_hashes = BTreeMap::new();
    let mut asset = |name: &str, bytes: &[u8]| -> io::Result<PathBuf> {
        let hash = format!("{:x}", sha2::Sha256::digest(bytes));
        // Wheel installers can hard-link runtime files even inside the project venv.
        // Claude accepts standalone attachments, so stage the runtime in both cases.
        let dest = out.join("runtime").join(name);
        let parent = dest
            .parent()
            .ok_or_else(|| io::Error::other("Missing runtime folder"))?;
        ensure_directory(&out, parent)?;
        if dest.symlink_metadata().is_ok() {
            let old = fs::read(live::confined(&out, &format!("runtime/{name}"))?)?;
            let previous = format!("{:x}", sha2::Sha256::digest(&old));
            let listed = prior["files"][name] == json!(dest);
            if !(listed && prior["runtime_hashes"][name].as_str() == Some(&previous)) {
                return Err(io::Error::other(format!(
                    "Modified runtime file {}; preserve it and use a new output folder",
                    dest.display()
                )));
            }
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(bytes)?;
        temp.persist(&dest)?;
        runtime_hashes.insert(name.to_owned(), hash);
        Ok(dest)
    };
    for name in [
        "stage.js",
        "components/viewer.js",
        "components/selection.js",
        "components/revisions.js",
        "components/assembly-comparison.js",
    ]
    .into_iter()
    .chain(live::PAGE_FILES)
    .chain(live::runtime_file_names())
    .filter(|name| !KERNEL_FILES.contains(name) && runtime.includes(name))
    {
        if !files.contains_key(name) {
            files.insert(name.to_owned(), asset(name, &runtime.read(assets, name)?)?);
        }
    }
    for (name, bytes) in hosted_kernel(runtime, assets, HOSTED_TEXT_PIECE)? {
        if let std::collections::btree_map::Entry::Vacant(entry) = files.entry(name) {
            let path = asset(entry.key(), &bytes)?;
            entry.insert(path);
        }
    }
    if let Some(old) = prior["runtime_hashes"].as_object() {
        for (name, hash) in old {
            if !runtime_hashes.contains_key(name) && prior["files"].get(name).is_some() {
                let relative = format!("runtime/{name}");
                let candidate = out.join(&relative);
                match candidate.symlink_metadata() {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error),
                    Ok(meta) if !meta.is_file() => {
                        return Err(io::Error::other(format!(
                            "Modified runtime file {}",
                            candidate.display()
                        )));
                    }
                    Ok(_) => {}
                }
                let path = live::confined(&out, &relative)?;
                if path != candidate {
                    return Err(io::Error::other(format!(
                        "Modified runtime path {}",
                        candidate.display()
                    )));
                }
                if path.is_file() {
                    let previous = format!("{:x}", sha2::Sha256::digest(fs::read(&path)?));
                    if hash.as_str() != Some(&previous) {
                        return Err(io::Error::other(format!(
                            "Modified runtime file {}",
                            path.display()
                        )));
                    }
                    fs::remove_file(path)?;
                }
            }
        }
    }
    let entry = if entry_name.contains('/') {
        // Both artifact publishers mount their entry at index.html. Open the
        // authored document at its mapped URL so its relative links still work.
        let mut url = url::Url::parse("https://artifact.invalid/").map_err(io::Error::other)?;
        url.path_segments_mut()
            .map_err(|()| io::Error::other("Invalid artifact URL"))?
            .extend(entry_name.split('/'));
        let target = format!(".{}", url.path())
            .replace('&', "&amp;")
            .replace('\'', "&#39;");
        let mut file = tempfile::NamedTempFile::new_in(&out)?;
        write!(
            file,
            r#"<!doctype html><meta charset="utf-8"><meta http-equiv="refresh" content="0;url={target}"><a href="{target}">Open page</a>"#
        )?;
        let path = out.join("artifact-entry.html");
        file.persist(&path)?;
        path
    } else {
        entry_source
    };
    let mut snapshot = live::static_snapshot(project)?;
    snapshot["golf_host"] = json!("artifact");
    let state = out.join("state.json");
    write_json(&state, &snapshot)?;
    files.insert("state.json".to_owned(), state);
    let stills = prepare_stills(project, &out, !prior.is_null(), &mut files).unwrap_or_else(|error| {
        files.retain(|name, _| !name.starts_with("stills/"));
        json!({"count":0,"bytes":0,"manifest":null,"omitted":[{"id":"stills","reason":error.to_string()}]})
    });
    // Publish copies without private render data. Keep authored images pickable locally.
    for source in files.values_mut() {
        // A local image may have been renamed. Check the signature before reading the rest.
        let mut file = fs::File::open(&*source)?.take(crate::pick_png::MAX_FILE as u64 + 1);
        let mut bytes = Vec::new();
        file.by_ref().take(8).read_to_end(&mut bytes)?;
        if bytes == crate::pick_png::SIGNATURE {
            file.read_to_end(&mut bytes)?;
            if bytes.len() > crate::pick_png::MAX_FILE {
                return Err(io::Error::other("PNG exceeds the publication size limit"));
            }
            if crate::pick_png::strip(&mut bytes)? {
                let path = out.join(format!("public-{:x}.png", sha2::Sha256::digest(&bytes)));
                let mut file = tempfile::NamedTempFile::new_in(&out)?;
                file.write_all(&bytes)?;
                file.persist(&path)?;
                *source = path;
            }
        }
    }
    check_hosted_files(&files)?;
    let publish = json!({"schema":2,"root":root,"file_path":entry,"entry":"index.html","files":files,"runtime":runtime,"runtime_hashes":runtime_hashes,
        "capabilities":{"room":{},"user":{},"db":{"rules":[{"path":super::COLLECTION,"read":"view","write":"admin"},{"path":"golf_context","read":"owner","write":"owner"}]},"assets":{}}});
    write_json(&out.join("publish.json"), &publish)?;
    crate::guidance::ensure_pages(&root)?;
    let send = super::send_with_full(&root, true, true, false, &|name| std::env::var(name).ok())?;
    let mut warnings = stills["omitted"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            format!(
                "Still {}: {}",
                item["id"].as_str().unwrap_or("unknown"),
                item["reason"].as_str().unwrap_or("error")
            )
        })
        .collect::<Vec<_>>();
    warnings.extend(
        send.as_ref()
            .and_then(|page| page["warnings"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|warning| warning.as_str().map(str::to_owned)),
    );
    Ok(
        json!({"helpers":".golf/pages/","folder":out,"publish":publish,"profile":"claude-artifact","page":send,
        "audience_check":super::prepare_audience(project)?,"warnings":warnings,"stills":stills}),
    )
}
