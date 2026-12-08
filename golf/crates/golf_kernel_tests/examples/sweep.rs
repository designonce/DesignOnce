/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The opt-in sweep over the whole corpus: runs the kernel workflow on every STEP file of
//! `golf_test_data`, or the files given, and writes one line per file to the results file, which is
//! committed so that a change shows as a diff. The committed file has only counts and failures;
//! `--full` also writes the timings and the measurements that change from run to run. Timings are
//! never asserted. A file that cannot be read, or whose check panics or runs over the budget, gets
//! a line saying so, and the sweep then exits with 1.
//!
//! ```text
//! buck2 run -m release oss//golf/crates/golf_kernel_tests:example-sweep -- --out oss/golf/crates/golf_kernel_tests/corpus.tsv
//! ```

use std::any::Any;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use golf_kernel_tests::check;
use golf_kernel_tests::header;
use golf_kernel_tests::row;

/// How long one file may take.
const BUDGET: Duration = Duration::from_secs(600);

/// Each column's name, and whether it is written without `--full`.
const COLUMNS: [(&str, bool); 20] = [
    ("file", true),
    ("parts", true),
    ("faces", true),
    ("warnings", true),
    ("issues", true),
    ("unpaired", true),
    ("domain_failures", true),
    ("meshed", true),
    ("closed", true),
    ("round_trip", true),
    ("tolerances_changed", false),
    ("area_change", false),
    ("areas_over", true),
    ("unconverged", true),
    ("read_s", false),
    ("tolerance_s", false),
    ("mesh_s", false),
    ("write_s", false),
    ("areas_s", false),
    ("first_problem", true),
];

fn main() {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    let mut out = None;
    if let Some(i) = args.iter().position(|a| a == "--out") {
        out = args.get(i + 1).map(PathBuf::from);
        args.drain(i..(i + 2).min(args.len()));
    }
    let full = args.iter().any(|a| a == "--full");
    args.retain(|a| a != "--full");
    let files = match args.is_empty() {
        true => golf_test_data::ALL
            .iter()
            .filter(|d| d.is_step())
            .map(|d| (d.label.to_string(), d.path()))
            .collect::<Vec<_>>(),
        false => args
            .into_iter()
            .map(|p| (p.clone(), PathBuf::from(p)))
            .collect(),
    };
    let mut table = header(&COLUMNS, full) + "\n";
    // Whether a file could not be read, panicked or ran over the budget, and the first that ran
    // over.
    let mut failed = false;
    let mut overrun = None;
    for (label, path) in files {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                println!("{label}: {e}");
                let _ = writeln!(table, "{label}\tnot read: {e}");
                failed = true;
                continue;
            }
        };
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let run = std::panic::catch_unwind(|| check(&bytes));
            let _ = send.send(run.map_err(|payload| panic_message(payload.as_ref())));
        });
        let r = match receive.recv_timeout(BUDGET) {
            Ok(Ok(run)) => run,
            Ok(Err(message)) => {
                println!("{label}: panicked: {message}");
                let _ = writeln!(
                    table,
                    "{label}\tpanicked: {}",
                    message.replace(['\t', '\n'], " ")
                );
                failed = true;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => {
                println!("{label}: the check ended without a result");
                let _ = writeln!(table, "{label}\tended without a result");
                failed = true;
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {
                println!("{label}: over the budget of {BUDGET:?}");
                let _ = writeln!(table, "{label}\tover budget");
                failed = true;
                // Its thread cannot be stopped and goes on using the cores.
                overrun.get_or_insert(label);
                continue;
            }
        };
        let secs = |d: Duration| format!("{:.3}", d.as_secs_f64());
        let values = [
            label,
            r.parts.to_string(),
            r.faces.to_string(),
            r.warnings.to_string(),
            r.issues.to_string(),
            r.unpaired.to_string(),
            r.domain_failures.to_string(),
            r.meshed.to_string(),
            r.closed.to_string(),
            r.round_trip.to_string(),
            r.tolerances_changed.to_string(),
            format!("{:.1e}", r.area_change),
            r.areas_over.to_string(),
            r.unconverged.to_string(),
            secs(r.times.read),
            secs(r.times.tolerance),
            secs(r.times.mesh),
            secs(r.times.write),
            secs(r.times.areas),
            r.first_problem
                .unwrap_or_default()
                .replace(['\t', '\n'], " "),
        ];
        println!("{}", row(&COLUMNS, values.clone(), true));
        table.push_str(&row(&COLUMNS, values, full));
        table.push('\n');
    }
    if let Some(first) = overrun {
        let note = format!("# times after {first} are not reliable: its check went on running");
        println!("{note}");
        let _ = writeln!(table, "{note}");
    }
    if let Some(out) = out
        && let Err(e) = std::fs::write(&out, table)
    {
        println!("could not write {}: {e}", out.display());
        failed = true;
    }
    if failed {
        std::process::exit(1);
    }
}

/// The message a panic was raised with, where it is text.
fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".into())
}
