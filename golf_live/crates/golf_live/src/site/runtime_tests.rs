/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;
use crate::runtime::Runtime;

#[test]
fn npm_upgrade_cleans_owned_files_in_both_layouts_and_refuses_modified_files() {
    for root in ["public", "dist"] {
        for authored in [false, true] {
            let dir = tempfile::tempdir().expect("site fixture");
            let assets = dir.path().join("runtime");
            crate::runtime::test_assets(&assets);
            let pages = dir.path().join("pages");
            if authored {
                fs::create_dir_all(pages.join("nested")).expect("page sources");
                fs::write(pages.join("index.html"), "home").expect("home");
                fs::write(pages.join("nested/index.html"), "nested").expect("nested home");
            }
            let checkout = dir.path().join("checkout");
            fs::create_dir(&checkout).expect("checkout");
            let install = |runtime: &Runtime| -> Result<(), SiteError> {
                let mut install = Install::new(&checkout)?;
                install.viewer_with_runtime(Path::new(root), &assets, &pages, runtime)?;
                install.apply()
            };
            install(&Runtime::Bundled).expect("bundled install");
            let npm = Runtime::select(Some("nightly"), "1.2.3.dev123").expect("identity");
            let base = checkout
                .join(root)
                .join(if authored { "" } else { "viewer" });
            fs::write(base.join("worker.js"), "custom worker").expect("customization");
            assert!(install(&npm).is_err());
            assert_eq!(
                fs::read_to_string(base.join("cinema.js")).expect("no partial write"),
                "cinema.js"
            );
            fs::write(base.join("worker.js"), "worker.js").expect("restore owned bytes");
            fs::write(base.join("notes.txt"), "user notes").expect("unowned file");
            for _ in 0..2 {
                install(&npm).expect("npm install and repeat");
                assert_eq!(
                    fs::read_to_string(base.join("cinema.js")).expect("shim"),
                    npm.shim("cinema.js").expect("npm shim")
                );
                for name in [
                    "worker.js",
                    "golf_js_bg.wasm",
                    "golf_js_wasm.js",
                    "LICENSE-three.txt",
                ] {
                    assert!(!base.join(name).exists());
                    let record: Value = serde_json::from_slice(
                        &fs::read(checkout.join(INSTALL_RECORD)).expect("record"),
                    )
                    .expect("JSON");
                    let rel = base
                        .join(name)
                        .strip_prefix(&checkout)
                        .expect("relative")
                        .to_owned();
                    assert!(record.get(rel.to_str().expect("path")).is_none());
                }
                assert_eq!(
                    fs::read_to_string(base.join("notes.txt")).expect("user file"),
                    "user notes"
                );
            }
        }
    }
}
