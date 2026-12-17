/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;
use crate::runtime::Runtime;

#[test]
fn prepare_keeps_an_empty_stills_manifest_local_without_built_models() {
    let dir = tempfile::tempdir().expect("project");
    let project = Project::new(dir.path());
    let assets = dir.path().join("assets");
    crate::runtime::test_assets(&assets);
    fs::create_dir(dir.path().join("pages")).expect("pages");
    fs::write(dir.path().join("pages/index.html"), "home").expect("home");
    let (public, private) = crate::pick_png::fixture();
    let image = dir.path().join("pages/stand.png");
    fs::write(&image, &private).expect("source image");
    fs::write(dir.path().join("pages/renamed.jpg"), &private).expect("renamed image");
    let out = dir.path().join("publish");
    for _ in 0..2 {
        let reply = prepare(&project, &out, "index.html", &Runtime::Bundled, &assets)
            .expect("prepare without models");
        let published = reply["publish"]["files"]["stand.png"]
            .as_str()
            .expect("published path");
        assert_eq!(fs::read(published).expect("published bytes"), public);
        assert_eq!(fs::read(&image).expect("original PNG"), private);
        assert_eq!(reply["publish"]["files"]["renamed.jpg"], published);
        assert_eq!(
            reply["stills"],
            json!({"count":0,"bytes":0,"manifest":out.join("stills/manifest.json"),"images":[],"omitted":[]})
        );
        assert_eq!(reply["warnings"], json!([]));
        assert!(
            reply["publish"]["files"]
                .get("stills/manifest.json")
                .is_none()
        );
        assert!(
            reply["publish"]["files"]
                .as_object()
                .expect("published files")
                .keys()
                .all(|name| !name.starts_with("stills/"))
        );
        assert_eq!(
            serde_json::from_slice::<Value>(
                &fs::read(out.join("stills/manifest.json")).expect("manifest")
            )
            .expect("JSON"),
            json!({"schema":1,"catalog_id":null,"models":{},"reports":{}})
        );
    }
}

#[test]
fn a_failed_still_is_omitted_without_publishing_an_old_image() {
    let dir = tempfile::tempdir().expect("image folder");
    let out = dir.path();
    fs::create_dir(out.join("stills")).expect("stills");
    let mut omitted = Vec::new();
    let id = "model:stand";
    let fingerprint = "0".repeat(64);
    let name = format!(
        "stills/{}.png",
        live::site_push::sha256_hex(format!("{id}:{fingerprint}").as_bytes())
    );
    fs::write(out.join(&name), b"old image").expect("old image");
    assert_eq!(
        still_image(
            (None, None),
            (out, &mut omitted),
            id,
            (out, false, &fingerprint)
        ),
        None
    );
    assert!(!out.join(name).exists());
    assert_eq!(
        omitted,
        vec![json!({"id":id,"reason":"CPU renderer is unavailable"})]
    );
}

#[test]
fn stale_revision_report_is_not_current_for_stills() {
    assert!(!report_has_current_inputs(
        &json!({"status":"complete","stale_inputs":["before"]})
    ));
    assert!(!report_has_current_inputs(
        &json!({"status":"running","stale_inputs":[]})
    ));
    assert!(report_has_current_inputs(
        &json!({"status":"complete","stale_inputs":[]})
    ));
}

#[test]
fn missing_and_oversized_still_pngs_are_refused() {
    let dir = tempfile::tempdir().expect("still folder");
    let image = dir.path().join("still.png");
    assert_eq!(
        check_still_png(&image).expect_err("missing PNG").kind(),
        io::ErrorKind::NotFound
    );
    let file = fs::File::create(&image).expect("create PNG");
    file.set_len(STILL_LIMIT + 1).expect("oversized PNG");
    assert!(
        check_still_png(&image)
            .expect_err("oversized PNG")
            .to_string()
            .contains("host limit")
    );
}

#[test]
fn old_publish_format_is_refused() {
    let dir = tempfile::tempdir().expect("legacy fixture");
    let project = Project::new(dir.path());
    let assets = dir.path().join("assets");
    crate::runtime::test_assets(&assets);
    fs::create_dir(dir.path().join("pages")).expect("pages");
    fs::write(dir.path().join("pages/index.html"), "home").expect("home");
    let out = dir.path().join("publish");
    let reply =
        prepare(&project, &out, "index.html", &Runtime::Bundled, &assets).expect("legacy prepare");
    let mut prior = reply["publish"].clone();
    prior
        .as_object_mut()
        .expect("manifest")
        .remove("runtime_hashes");
    prior["schema"] = json!(1);
    write_json(&out.join("publish.json"), &prior).expect("old manifest");
    let error = prepare(&project, &out, "index.html", &Runtime::Bundled, &assets)
        .expect_err("refuse old format");
    assert!(error.to_string().contains("use a new output folder"));
    prior["schema"] = json!(2);
    write_json(&out.join("publish.json"), &prior).expect("manifest without ownership");
    assert!(
        prepare(&project, &out, "index.html", &Runtime::Bundled, &assets)
            .expect_err("refuse missing hashes")
            .to_string()
            .contains("use a new output folder")
    );
}

#[test]
fn current_publish_round_trips_and_refuses_other_runtime_versions() {
    let dir = tempfile::tempdir().expect("fixture");
    let project = Project::new(dir.path());
    let assets = dir.path().join("assets");
    crate::runtime::test_assets(&assets);
    fs::create_dir(dir.path().join("pages")).expect("pages");
    fs::write(dir.path().join("pages/index.html"), "home").expect("home");
    let out = dir.path().join("publish");
    let first = Runtime::select(Some("full"), "1.2.3").expect("first version");
    prepare(&project, &out, "index.html", &first, &assets).expect("first prepare");
    let second = Runtime::select(Some("full"), "1.2.4").expect("new version");
    let prior: Value =
        serde_json::from_slice(&fs::read(out.join("publish.json")).expect("manifest"))
            .expect("JSON");
    assert_eq!(prior["schema"], 2);
    let reply =
        prepare(&project, &out, "index.html", &first, &assets).expect("current format round trip");
    assert_eq!(prior["runtime_hashes"], reply["publish"]["runtime_hashes"]);
    assert!(
        prepare(&project, &out, "index.html", &second, &assets)
            .expect_err("refuse older runtime version")
            .to_string()
            .contains("use a new output folder")
    );
}

#[test]
fn npm_prepare_preserves_authored_sources_and_replaces_only_owned_runtime() {
    let dir = tempfile::tempdir().expect("project fixture");
    let project = Project::new(dir.path());
    let assets = dir.path().join("assets");
    crate::runtime::test_assets(&assets);
    let pages = dir.path().join("pages");
    fs::create_dir_all(pages.join("nested")).expect("nested page");
    let html = "<script type=\"module\">import '../cinema.js';</script>";
    fs::write(pages.join("nested/index.html"), html).expect("authored entry");
    fs::write(pages.join("index.html"), "home").expect("home");
    fs::write(pages.join("worker.js"), "user worker").expect("user file");
    let out = dir.path().join("publish");
    let npm = Runtime::select(Some("full"), "1.2.3").expect("release");
    prepare(&project, &out, "nested/index.html", &npm, &assets).expect("initial npm prepare");
    for _ in 0..2 {
        let reply =
            prepare(&project, &out, "nested/index.html", &npm, &assets).expect("npm prepare");
        let files = &reply["publish"]["files"];
        assert_eq!(
            fs::read_to_string(files["cinema.js"].as_str().expect("shim path")).expect("shim"),
            npm.shim("cinema.js").expect("npm shim")
        );
        assert_eq!(
            files["worker.js"],
            json!(pages.canonicalize().expect("pages").join("worker.js"))
        );
        assert!(files.get("golf_js_bg.wasm").is_none());
        assert!(!out.join("runtime/golf_js_bg.wasm").exists());
        assert_eq!(
            fs::read_to_string(pages.join("nested/index.html")).expect("source"),
            html
        );
        let entry = fs::read_to_string(reply["publish"]["file_path"].as_str().expect("entry"))
            .expect("entry HTML");
        assert!(entry.contains("./nested/index.html"));
    }
    fs::write(out.join("runtime/cinema.js"), "customized").expect("edit generated file");
    assert!(prepare(&project, &out, "index.html", &npm, &assets).is_err());
    assert_eq!(
        fs::read_to_string(out.join("runtime/cinema.js")).expect("retained"),
        "customized"
    );
}

#[test]
fn hosted_kernel_splits_the_base64_module_and_publishes_no_wasm() {
    let dir = tempfile::tempdir().expect("kernel fixture");
    let project = Project::new(dir.path());
    let assets = dir.path().join("assets");
    crate::runtime::test_assets(&assets);
    let base64 = "AAECAwQFBgcICQoLDA0ODw==";
    fs::write(
        assets.join("golf_js_wasm.js"),
        format!("export default \"{base64}\";\n"),
    )
    .expect("base64 module");
    let kernel = hosted_kernel(&Runtime::Bundled, &assets, 10).expect("split kernel");
    let text = |name: &str| {
        String::from_utf8(
            kernel
                .iter()
                .find(|(file, _)| file == name)
                .expect("kernel file")
                .1
                .clone(),
        )
        .expect("UTF-8")
    };
    let names = kernel
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "golf_js_wasm-0.js",
            "golf_js_wasm-1.js",
            "golf_js_wasm-2.js",
            "golf_js_wasm.js",
            "golf_js_bindings.js",
            "golf_js.js",
        ]
    );
    let joined = (0..3)
        .map(|n| {
            text(&format!("golf_js_wasm-{n}.js"))
                .strip_prefix("export default \"")
                .and_then(|t| t.strip_suffix("\";\n"))
                .expect("piece module")
                .to_owned()
        })
        .collect::<String>();
    assert_eq!(joined, base64);
    assert_eq!(
        text("golf_js_wasm.js"),
        "import p0 from './golf_js_wasm-0.js';\nimport p1 from './golf_js_wasm-1.js';\nimport p2 from './golf_js_wasm-2.js';\nexport default p0 + p1 + p2;\n"
    );
    assert_eq!(text("golf_js_bindings.js"), "golf_js.js");
    assert_eq!(
        text("golf_js.js"),
        crate::runtime::kernel_shim("./golf_js_bindings.js", "./golf_js_wasm.js")
    );

    fs::create_dir(dir.path().join("pages")).expect("pages");
    fs::write(dir.path().join("pages/index.html"), "home").expect("home");
    let npm = Runtime::select(Some("full"), "1.2.3").expect("release");
    for (runtime, out) in [(Runtime::Bundled, "bundled"), (npm, "npm")] {
        let reply = prepare(
            &project,
            &dir.path().join(out),
            "index.html",
            &runtime,
            &assets,
        )
        .expect("prepare");
        let files = &reply["publish"]["files"];
        assert!(files.get("golf_js_bg.wasm").is_none());
        assert_eq!(
            files.get("golf_js_wasm-0.js").is_some(),
            runtime == Runtime::Bundled
        );
    }
}

#[test]
fn prepare_refuses_a_kernel_module_that_is_not_base64() {
    let dir = tempfile::tempdir().expect("kernel fixture");
    let assets = dir.path().join("assets");
    crate::runtime::test_assets(&assets);
    fs::write(
        assets.join("golf_js_wasm.js"),
        "export default fetch('x');\n",
    )
    .expect("module");
    assert!(
        hosted_kernel(&Runtime::Bundled, &assets, 10)
            .expect_err("not base64")
            .to_string()
            .contains("not a base64 WASM module")
    );
}

fn prepare_with_page_file(name: &str, bytes: &[u8]) -> io::Result<Value> {
    let dir = tempfile::tempdir().expect("project");
    let project = Project::new(dir.path());
    let assets = dir.path().join("assets");
    crate::runtime::test_assets(&assets);
    fs::create_dir(dir.path().join("pages")).expect("pages");
    fs::write(dir.path().join("pages/index.html"), "home").expect("home");
    fs::write(dir.path().join("pages").join(name), bytes).expect("page file");
    prepare(
        &project,
        &dir.path().join("out"),
        "index.html",
        &Runtime::Bundled,
        &assets,
    )
}

#[test]
fn prepare_refuses_a_page_file_type_the_host_does_not_serve() {
    let error = prepare_with_page_file("model.wasm", b"\0asm").expect_err("wasm");
    assert!(error.to_string().contains("model.wasm is not a file type"));
}

#[test]
fn prepare_refuses_an_oversized_page_script() {
    let error = prepare_with_page_file("big.js", &vec![b'a'; 16_000_001]).expect_err("big");
    assert!(error.to_string().contains("big.js has 16000001 bytes"));
    prepare_with_page_file("ok.js", &vec![b'a'; 16_000_000]).expect("at the limit");
}
