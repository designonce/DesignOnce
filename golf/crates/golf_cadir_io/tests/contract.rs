/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Exercise the file boundary with real v11 dumps and targeted variants of them.
use golf_cadir_io::CadRead;
use golf_cadir_io::read;
use serde_json::Value;
use serde_json::json;

const CUBE: &[u8] = include_bytes!("cube.cadir.json");
const HOLE: &[u8] = include_bytes!("csink_thru.cadir.json");

fn cube() -> Value {
    serde_json::from_slice(CUBE).expect("cube JSON")
}
fn import(d: &Value) -> CadRead {
    read(&serde_json::to_vec(d).expect("JSON")).expect("usable document")
}
fn fails(d: &Value, reason: &str) {
    let error = read(&serde_json::to_vec(d).expect("JSON")).expect_err("invalid document");
    assert!(error.to_string().contains(reason), "{error}");
}

#[test]
fn cube_without_design_or_product_structure() {
    let mut d = cube();
    d.as_object_mut().expect("document").remove("design");
    d.as_object_mut().expect("document").remove("model");
    d["scope"]["design"] = false.into();
    let r = import(&d);
    assert!(!r.incomplete && r.warnings.is_empty());
    let (_, part) = r.step.assembly.parts().next().expect("cube");
    assert!(part.validate().is_empty());
    assert_eq!(
        (
            part.owners().count(),
            part.faces().count(),
            part.edges().count(),
            part.vertices().count()
        ),
        (1, 6, 12, 8)
    );
    // The STEP fixture is 1.0000000149 mm along x and z.
    assert!((part.mass_properties().expect("closed cube").volume - 1.).abs() < 4e-8);
}

#[test]
fn invalid_header_and_ambiguous_ids() {
    for (key, value, message) in [
        ("ir_version", json!("10"), "version"),
        ("fragment", json!(true), "fragment"),
        ("scope", json!({"model":false}), "scope"),
    ] {
        let mut d = cube();
        d[key] = value;
        fails(&d, message);
    }
    let mut d = cube();
    d["units"]["length"] = "inch".into();
    fails(&d, "units");
    let mut d = cube();
    d["geometry"]["points"][0]["id"] = d["geometry"]["points"][1]["id"].clone();
    fails(&d, "duplicate");
    let mut d = cube();
    d["geometry"]["edges"][0]["ends"]["start"] = "missing".into();
    fails(&d, "missing");
    let mut d = cube();
    d["geometry"]["bodies"][0]["kind"] = "sheet".into();
    fails(&d, "solid");
    let mut d = cube();
    d["geometry"]["surfaces"][0]["geometry"]["value"]["normal"] = json!({"x":0,"y":0,"z":0});
    fails(&d, "direction");
    assert!(read(b"{\"ir_version\":1e999}").is_err());
}

#[test]
fn cache_and_damaged_body() {
    let mut d = cube();
    let surface = &mut d["geometry"]["surfaces"][0]["geometry"];
    *surface =
        json!({"kind":"procedural","value":{"construction":"example","cache":surface["value"]}});
    assert!(!import(&d).incomplete);
    d["geometry"]["surfaces"][0]["geometry"]["value"]["cache"]["kind"] = "unknown".into();
    fails(&d, "unsupported surface");
}

fn separate_copy(g: &Value) -> Value {
    // Prefix every STEP identifier, including references, for a second independent solid.
    serde_json::from_str(&g.to_string().replace("step:", "copy:")).expect("second geometry")
}
fn append(d: &mut Value, other: Value) {
    for (k, rows) in other.as_object().expect("geometry") {
        d["geometry"][k]
            .as_array_mut()
            .expect("records")
            .extend(rows.as_array().expect("additional records").iter().cloned());
    }
}
fn cavity() -> Value {
    let mut d = cube();
    let mut other = separate_copy(&d["geometry"]);
    other["bodies"] = json!([]);
    other["regions"] = json!([]);
    other["shells"][0]["region"] = d["geometry"]["regions"][0]["id"].clone();
    d["geometry"]["regions"][0]["shells"]
        .as_array_mut()
        .expect("shell list")
        .push(other["shells"][0]["id"].clone());
    for face in other["faces"].as_array_mut().expect("faces") {
        face["sense"] = if face["sense"] == "forward" {
            "reversed"
        } else {
            "forward"
        }
        .into();
    }
    for (records, path) in [
        ("points", "/position"),
        ("curves", "/geometry/value/origin"),
        ("surfaces", "/geometry/value/origin"),
    ] {
        for record in other[records].as_array_mut().expect("records") {
            let p = record.pointer_mut(path).expect("location");
            for (axis, center) in [("x", 5.), ("y", 0.5), ("z", 2.5)] {
                p[axis] = ((p[axis].as_f64().expect("number") + center) * 0.5).into()
            }
        }
    }
    for edge in other["edges"].as_array_mut().expect("edges") {
        edge["carrier"]["param_range"][1] =
            (edge["carrier"]["param_range"][1].as_f64().expect("end") * 0.5).into()
    }
    append(&mut d, other);
    d
}
#[test]
fn one_solid_with_a_void() {
    let d = cavity();
    let read = import(&d);
    let (_, p) = read.step.assembly.parts().next().expect("solid");
    assert_eq!(p.owners().count(), 1);
    assert!((p.mass_properties().expect("closed").volume - 0.875).abs() < 4e-8);
    let mut d = cube();
    d["geometry"]["regions"][0]["unstated"] = json!({"kind":"voids"});
    fails(&d, "incomplete region");
}
#[test]
fn losing_a_cavity_face_leaves_only_the_independent_solid() {
    let mut d = cavity();
    d["model"] = json!({});
    d["geometry"]["faces"][6]["surface"] = "absent".into();
    let independent =
        serde_json::from_str(&cube()["geometry"].to_string().replace("step:", "other:"))
            .expect("third cube");
    append(&mut d, independent);
    let r = import(&d);
    assert!(r.incomplete);
    assert_eq!(r.step.report.faces, 6);
    assert_eq!(r.step.assembly.parts().count(), 1);
    assert!(
        r.warnings
            .iter()
            .any(|w| w.contains("step:data:body") && w.contains("absent"))
    );
}

#[test]
fn cycles_are_not_empty_assemblies() {
    let mut d = cube();
    d["model"]["occurrences"] =
        json!([{"id":"o","prototype":d["model"]["product_definitions"][0]["id"],"overrides":[]}]);
    d["model"]["product_definitions"][0]["occurrences"] = json!(["o"]);
    fails(&d, "cyclic");
}

#[test]
fn thread_sources_and_missing_design_data() {
    let mut d: Value = serde_json::from_slice(HOLE).expect("hole dump");
    let spec =
        json!({"major_diameter":{"kind":"literal","value":6},"pitch":{"kind":"literal","value":1}});
    let mut thread = json!({"id":"thread","definition":{"operation":{"kind":"thread","value":{"face":{"at":{"kind":"current"},"picks":{"kind":"named","value":[{"target":{"kind":"native","value":{}},"resolved":[{"kind":"face","value":"step:data:face#133"}]}]}},"spec":spec}}}});
    let hole = json!({"id":"hole","definition":{"operation":{"kind":"hole","value":{"thread":spec,"positions":{"kind":"placed","value":[{"resolved":{"x":5.4634146468621,"y":5,"z":10}}]},"direction":{"resolved":{"x":0,"y":0,"z":-1}}}}}});
    for features in [json!([thread]), json!([hole]), json!([hole, thread])] {
        d["design"]["features"] = features;
        let r = import(&d);
        let (_, p) = r.step.assembly.parts().next().expect("part");
        assert_eq!(p.threads().count(), 1, "{:?}", r.warnings);
    }
    thread["definition"]["operation"]["value"]["spec"] =
        json!({"major_diameter":{"kind":"literal","value":6}});
    d["design"]["features"] = json!([thread]);
    let r = import(&d);
    assert_eq!(
        r.step
            .assembly
            .parts()
            .next()
            .expect("part")
            .1
            .face_notes()
            .count(),
        1
    );
    thread["suppressed"] = json!({"kind":"literal","value":true});
    d["design"]["features"] = json!([thread,{"id":"lost","definition":{"operation":{"kind":"unresolved","value":{"family":"thread"}}}}]);
    let r = import(&d);
    assert!(!r.incomplete);
    assert_eq!(r.warnings.len(), 1);
    assert!(r.warnings[0].contains("lost"));
    assert_eq!(
        r.step
            .assembly
            .parts()
            .next()
            .expect("part")
            .1
            .face_notes()
            .count(),
        0
    );
}

#[test]
fn missing_boundary_and_bad_nurbs_are_not_silently_accepted() {
    let mut d = cube();
    d["geometry"]["faces"].as_array_mut().expect("faces").pop();
    assert!(read(&serde_json::to_vec(&d).expect("cube")).is_err());
    let mut d = cube();
    d["geometry"]["surfaces"][0]["geometry"]["value"] = json!({"kind":"nurbs","u_degree":1,"v_degree":1,"u_knots":[0,0,1,1],"v_knots":[0,0,1,1],"normal_reversed":false,"poles":{"kind":"rational","rows":[[]]}});
    fails(&d, "NURBS grid");
}

#[test]
fn excessive_arrays_and_deep_product_paths_fail() {
    let mut d = cube();
    d["geometry"]["regions"][0]["shells"] = json!(vec!["s"; 250_001]);
    fails(&d, "250000");
    let mut d = cube();
    let model = &mut d["model"];
    let mut child = model["product_definitions"][0]["id"].clone();
    for i in 0..65 {
        let id = format!("o{i}");
        let parent = format!("p{i}");
        model["occurrences"]
            .as_array_mut()
            .expect("occurrences")
            .push(json!({"id":id,"prototype":child,"overrides":[]}));
        model["product_definitions"]
            .as_array_mut()
            .expect("definitions")
            .push(json!({"id":parent,"occurrences":[id],"bodies":[],"instance_bodies":[]}));
        child = parent.into();
    }
    fails(&d, "64 levels");
}

#[test]
fn omitted_placements_are_distinct_from_visibility() {
    let mut d = cube();
    let model = &mut d["model"];
    let leaf = model["product_definitions"][0]["id"].clone();
    model["product_definitions"].as_array_mut().expect("definitions").push(json!({"id":"root","occurrences":["ok","hidden","off","bad"],"bodies":[],"instance_bodies":[]}));
    model["occurrences"] = json!([
        {"id":"ok","prototype":leaf,"overrides":[]},
        {"id":"hidden","prototype":leaf,"overrides":[],"visible":false},
        {"id":"off","prototype":leaf,"overrides":[],"suppressed":true},
        {"id":"bad","prototype":leaf,"overrides":[]}
    ]);
    let c = (std::f64::consts::FRAC_1_SQRT_2 * 1e10).round() / 1e10;
    d["model"]["occurrences"][3]["transform"] = json!([[c, -c, 0, 1], [c, c, 0, 0], [0, 0, 1, 0]]);
    assert!(!import(&d).incomplete);
    for scale in [-1., 1.00001, 2.] {
        d["model"]["occurrences"][3]["transform"] =
            json!([[scale, 0, 0, 1], [0, 1, 0, 0], [0, 0, 1, 0]]);
        let r = import(&d);
        assert!(r.incomplete);
        assert_eq!(r.warnings.len(), 1);
        assert!(r.warnings[0].contains("bad:"));
        assert_eq!(r.step.report.faces_skipped, 0);
    }
}

#[test]
fn unclassified_and_missing_exteriors_do_not_hide_independent_parts() {
    for kind in ["exterior", "unclassified"] {
        let mut d = cube();
        let copy = separate_copy(&d["geometry"]);
        append(&mut d, copy);
        d["model"] = json!({});
        let region = &mut d["geometry"]["regions"][0];
        let shells = region["shells"].take();
        region["shells"] = json!([]);
        region["unstated"] = if kind == "exterior" {
            json!({"kind":kind,"voids":shells})
        } else {
            json!({"kind":kind,"shells":shells})
        };
        let r = import(&d);
        assert!(r.incomplete);
        assert_eq!((r.step.report.faces, r.step.report.faces_skipped), (6, 6));
        assert!(r.warnings[0].contains("step:data:body#14"));
    }
}

#[test]
fn a_component_hole_cannot_thread_a_different_part_at_the_same_local_axis() {
    let mut d: Value = serde_json::from_slice(HOLE).expect("hole dump");
    let other = separate_copy(&d["geometry"]);
    let second = other["bodies"][0]["id"].clone();
    append(&mut d, other);
    let first = d["model"]["product_definitions"][0]["id"].clone();
    let model = &mut d["model"];
    model["product_definitions"]
        .as_array_mut()
        .expect("definitions")
        .extend([
            json!({"id":"second","bodies":[second],"occurrences":[],"instance_bodies":[]}),
            json!({"id":"root","bodies":[],"occurrences":["a","b"],"instance_bodies":[]}),
        ]);
    model["occurrences"] = json!([
        {"id":"a","prototype":first,"overrides":[]},
        {"id":"b","prototype":"second","overrides":[],"transform":[[1,0,0,40],[0,1,0,0],[0,0,1,0]]}
    ]);
    let mut feature = json!({"id":"drill","component":first,"definition":{"operation":{"kind":"hole","value":{
        "thread":{"major_diameter":{"kind":"literal","value":6},"pitch":{"kind":"literal","value":1}},
        "positions":{"kind":"placed","value":[{"resolved":{"x":5.4634146468621,"y":5,"z":10}}]},
        "direction":{"resolved":{"x":0,"y":0,"z":-1}}
    }}}});
    let counts = |d: &Value| {
        let r = import(d);
        let counts = r
            .step
            .assembly
            .parts()
            .map(|(_, p)| p.threads().count())
            .collect::<Vec<_>>();
        (counts, r.warnings)
    };
    d["design"]["features"] = json!([feature]);
    assert_eq!(counts(&d).0, [1, 0]);
    feature
        .as_object_mut()
        .expect("feature")
        .remove("component");
    d["design"]["features"] = json!([feature]);
    let (plain, warnings) = counts(&d);
    assert_eq!(plain, [0, 0]);
    assert!(warnings[0].contains("drill"));
    feature["definition"]["operation"]["value"]["targets"] = json!({"kind":"selected","at":{"kind":"current"},"picks":{"kind":"named","value":[{"resolved":[{"kind":"body","value":second}]}]}});
    d["design"]["features"] = json!([feature]);
    assert_eq!(counts(&d).0, [0, 1]);
}

#[test]
fn version_ten_reports_the_version_even_with_a_different_schema() {
    fails(
        &json!({"ir_version":"10","decode_depth":"full","units":{"length":"millimeter"}}),
        "expected version 11, got 10",
    );
}

#[test]
fn empty_stored_products_and_missing_external_parts_are_different() {
    let mut d = cube();
    d["model"]["product_definitions"].as_array_mut().expect("products").push(json!({
      "id":"empty","storage":{"kind":"embedded"},"occurrences":[],"bodies":[],"instance_bodies":[]
    }));
    assert!(!import(&d).incomplete);
    d["model"]["product_definitions"][1]["storage"] =
        json!({"kind":"external","path":"unread.step"});
    let r = import(&d);
    assert!(r.incomplete && r.warnings[0].contains("empty:"));
}

#[test]
fn polynomial_surface_and_rational_edge_keep_the_cube() {
    let mut d = cube();
    // The first plane is y=0 with u along x and v along negative z.
    let p = |x: f64, z: f64| json!({"x":x,"y":0,"z":z});
    d["geometry"]["surfaces"][0]["geometry"]["value"] = json!({
        "kind":"nurbs","u_degree":1,"v_degree":1,"u_knots":[0,0,1,1],"v_knots":[0,0,1,1],
        "normal_reversed":false,"u_periodic":false,"v_periodic":false,
        "poles":{"kind":"polynomial","rows":[[p(4.,4.),p(4.,1.)],[p(6.,4.),p(6.,1.)]]}
    });
    let a = d["geometry"]["points"][0]["position"].clone();
    let b = d["geometry"]["points"][1]["position"].clone();
    let end = d["geometry"]["edges"][0]["carrier"]["param_range"][1].clone();
    d["geometry"]["curves"][0]["geometry"]["value"] = json!({
        "kind":"nurbs","degree":1,"knots":[0,0,end,end],"periodic":false,
        "poles":{"kind":"rational","points":[{"point":a,"weight":1},{"point":b,"weight":1}]}
    });
    let r = import(&d);
    let (_, part) = r.step.assembly.parts().next().expect("cube");
    assert!(part.validate().is_empty());
    assert!((part.mass_properties().expect("closed cube").volume - 1.).abs() < 4e-8);
}
