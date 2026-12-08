/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Lists the sections and XT streams of SolidWorks or XT files, and writes
//! them to a folder.
//!
//! ```text
//! xt-extract [--out DIR] [--id NAME] [--sections] FILE...
//! ```
//!
//! With `--out`, each file's XT streams go to `DIR/<id>/<stream>.x_b` (or
//! `.x_t` for text), with `manifest.tsv` and `sections.tsv` beside them; with
//! `--sections`, every decoded section also goes to `DIR/<id>/sections/`.
//! `<id>` is `--id` (one file only) or the file's stem.

use std::error::Error;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;

use golf_xt_extract::Extracted;
use golf_xt_extract::XtEncoding;
use golf_xt_extract::extract;

struct Args {
    out: Option<PathBuf>,
    id: Option<String>,
    sections: bool,
    files: Vec<PathBuf>,
}

fn parse_args() -> Result<Args, Box<dyn Error>> {
    let mut args = Args {
        out: None,
        id: None,
        sections: false,
        files: Vec::new(),
    };
    let mut raw = std::env::args_os().skip(1);
    while let Some(arg) = raw.next() {
        match arg.to_str() {
            Some("--out") => args.out = Some(raw.next().ok_or("--out needs a folder")?.into()),
            Some("--id") => {
                let id = raw.next().ok_or("--id needs a name")?;
                args.id = Some(id.to_string_lossy().into_owned());
            }
            Some("--sections") => args.sections = true,
            _ => args.files.push(arg.into()),
        }
    }
    if args.files.is_empty() {
        return Err("usage: xt-extract [--out DIR] [--id NAME] [--sections] FILE...".into());
    }
    if args.id.is_some() && args.files.len() > 1 {
        return Err("--id names the output of one file only".into());
    }
    Ok(args)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = parse_args()?;
    let mut failed = 0;
    for file in &args.files {
        let bytes = fs::read(file)?;
        match extract(&bytes) {
            Ok(extracted) => {
                print_listing(file, &extracted);
                if let Some(out) = &args.out {
                    let id = args.id.clone().unwrap_or_else(|| stem(file));
                    write_out(&out.join(id), file, &extracted, args.sections)?;
                }
            }
            Err(error) => {
                failed += 1;
                println!("{}\terror\t{error}", file.display());
            }
        }
    }
    if failed > 0 {
        eprintln!("{failed} of {} files could not be read", args.files.len());
    }
    Ok(())
}

fn stem(file: &Path) -> String {
    file.file_stem().map_or_else(
        || "file".to_string(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

fn print_listing(file: &Path, extracted: &Extracted) {
    println!(
        "{}\t{:?}\tdocument version {}\trelease {}",
        file.display(),
        extracted.format,
        extracted
            .document_version
            .map_or_else(|| "-".to_string(), |v| v.to_string()),
        extracted
            .solidworks_release()
            .map_or_else(|| "-".to_string(), |v| v.to_string())
    );
    for configuration in &extracted.configurations {
        println!(
            "  configuration {}\t{}\t{}",
            configuration.id,
            configuration.name.as_deref().unwrap_or("-"),
            if configuration.active { "active" } else { "" }
        );
    }
    for section in &extracted.sections {
        println!(
            "  section\t{}\t{:?}\t{:?}\tstored {}\tsize {}{}",
            section.name,
            section.kind,
            section.encoding,
            section.stored_size,
            section.size,
            if section.data.is_none() {
                "\tno data"
            } else {
                ""
            }
        );
    }
    let part = &extracted.part;
    println!(
        "  part\t{:?}\tconfiguration {}\t{}",
        part.source,
        part.configuration
            .map_or_else(|| "-".to_string(), |id| id.to_string()),
        part.configuration_basis
            .map_or_else(|| "-".to_string(), |basis| format!("{basis:?}"))
    );
    for (at, stream) in extracted.streams.iter().enumerate() {
        println!(
            "  stream\t{}\t{:?}\t{:?}\t{}\t{}\t{}\t{}{}",
            stream.name,
            stream.kind,
            stream.header.guise,
            stream.size,
            stream.header.modeller_version.as_deref().unwrap_or("-"),
            stream.header.schema.as_deref().unwrap_or("-"),
            bodies_of(extracted, at),
            if part.streams.contains(&at) {
                "\tmain"
            } else {
                ""
            }
        );
    }
    for issue in &extracted.issues {
        println!(
            "  issue\t{}\t{:?}",
            issue.section.as_deref().unwrap_or("-"),
            issue.kind
        );
    }
}

/// A candidate stream's bodies as `solid:1 sheet:2 faces 30`, `unread`, or
/// `-` for a stream that is not a candidate (deltas).
fn bodies_of(extracted: &Extracted, stream: usize) -> String {
    let Some(candidate) = extracted
        .part
        .candidates
        .iter()
        .find(|candidate| candidate.stream == stream)
    else {
        return "-".to_string();
    };
    let Some(bodies) = &candidate.bodies else {
        return "unread".to_string();
    };
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for body in &bodies.bodies {
        let name = match body.body_type {
            Some(1) => "solid",
            Some(2) => "wire",
            Some(3) => "sheet",
            Some(6) => "general",
            _ => "other",
        };
        *counts.entry(name).or_default() += 1;
    }
    let mut text: Vec<String> = counts.iter().map(|(k, v)| format!("{k}:{v}")).collect();
    text.push(format!("faces {}", bodies.faces()));
    text.join(" ")
}

/// A file name for a section or stream name: `/` kept as a folder separator
/// when `folders`, otherwise written `__`; control characters as `_`.
fn file_name(name: &str, folders: bool) -> String {
    name.chars()
        .map(|c| match c {
            '/' if folders => "/".to_string(),
            '/' => "__".to_string(),
            '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => "_".to_string(),
            c if c.is_control() => "_".to_string(),
            c => c.to_string(),
        })
        .collect()
}

fn write_out(
    dir: &Path,
    source: &Path,
    extracted: &Extracted,
    sections: bool,
) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(dir)?;
    let mut manifest = fs::File::create(dir.join("manifest.tsv"))?;
    writeln!(
        manifest,
        "source\tcontainer\tstream\tkind\tconfiguration\tbytes\tmodeller_version\tschema\tmain\tbodies\tpart"
    )?;
    for (at, stream) in extracted.streams.iter().enumerate() {
        let extension = match stream.header.encoding {
            XtEncoding::Text => "x_t",
            XtEncoding::NeutralBinary | XtEncoding::BareBinary => "x_b",
        };
        if let Some(data) = &stream.data {
            fs::write(
                dir.join(format!("{}.{extension}", file_name(&stream.name, false))),
                data,
            )?;
        }
        writeln!(
            manifest,
            "{}\t{:?}\t{}\t{:?}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}",
            source.display(),
            extracted.format,
            stream.name,
            stream.kind,
            stream
                .configuration
                .map_or_else(String::new, |id| id.to_string()),
            stream.size,
            stream.header.modeller_version.as_deref().unwrap_or(""),
            stream.header.schema.as_deref().unwrap_or(""),
            if extracted.part.streams.contains(&at) {
                "yes"
            } else {
                ""
            },
            bodies_of(extracted, at),
            extracted.part.source,
        )?;
    }
    let mut listing = fs::File::create(dir.join("sections.tsv"))?;
    writeln!(
        listing,
        "section\tkind\tencoding\tconfiguration\tstored_size\tsize\thas_data"
    )?;
    for section in &extracted.sections {
        writeln!(
            listing,
            "{}\t{:?}\t{:?}\t{}\t{}\t{}\t{}",
            file_name(&section.name, true),
            section.kind,
            section.encoding,
            section
                .configuration
                .map_or_else(String::new, |id| id.to_string()),
            section.stored_size,
            section.size,
            section.data.is_some()
        )?;
        if let (true, Some(data)) = (sections, &section.data) {
            let path = dir
                .join("sections")
                .join(format!("{}.bin", file_name(&section.name, true)));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, data)?;
        }
    }
    Ok(())
}
