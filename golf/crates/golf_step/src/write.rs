/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Writing STEP physical files: the header, then every instance by increasing id, so the same data
//! always gives the same text.

use core::fmt::Write;

use crate::data::StepData;
use crate::error::WriteError;
use crate::value::Entity;
use crate::value::Id;
use crate::value::Record;
use crate::value::Value;

impl StepData {
    /// The file's text. Reals are written so they read back to the same value.
    ///
    /// # Errors
    ///
    /// - [`WriteError::NotFinite`] for a real that is not finite.
    /// - [`WriteError::NoRecords`] for an instance with no records.
    /// - [`WriteError::Malformed`] for a keyword, enumeration or binary value that is not in
    ///   Part 21's form.
    pub fn write(&self) -> Result<String, WriteError> {
        let mut out = String::from("ISO-10303-21;\nHEADER;\n");
        for record in &self.header {
            write_record(&mut out, record, None)?;
            out.push_str(";\n");
        }
        out.push_str("ENDSEC;\nDATA;\n");
        let mut entities = self.entities().collect::<Vec<_>>();
        entities.sort_by_key(|e| e.id);
        for entity in entities {
            write_entity(&mut out, entity)?;
        }
        out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        Ok(out)
    }
}

fn write_entity(out: &mut String, entity: &Entity) -> Result<(), WriteError> {
    let id = entity.id;
    let _ = write!(out, "#{id}=");
    match entity.records.as_slice() {
        [] => return Err(WriteError::NoRecords(id)),
        [record] => write_record(out, record, Some(id))?,
        records => {
            out.push('(');
            for record in records {
                write_record(out, record, Some(id))?;
            }
            out.push(')');
        }
    }
    out.push_str(";\n");
    Ok(())
}

fn write_record(out: &mut String, record: &Record, id: Option<Id>) -> Result<(), WriteError> {
    write_keyword(out, &record.name, id)?;
    write_list(out, &record.params, id)
}

fn write_list(out: &mut String, values: &[Value], id: Option<Id>) -> Result<(), WriteError> {
    out.push('(');
    for (i, value) in values.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_value(out, value, id)?;
    }
    out.push(')');
    Ok(())
}

fn write_value(out: &mut String, value: &Value, id: Option<Id>) -> Result<(), WriteError> {
    match value {
        Value::Null => out.push('$'),
        Value::Derived => out.push('*'),
        Value::Integer(n) => {
            let _ = write!(out, "{n}");
        }
        Value::Real(x) => write_real(out, *x).ok_or(WriteError::NotFinite(id))?,
        Value::String(s) => write_string(out, s),
        Value::Enum(e) => {
            if !is_name(e) {
                return Err(malformed(id, e, "an enumeration"));
            }
            let _ = write!(out, ".{e}.");
        }
        Value::Binary(b) => {
            if !is_binary(b) {
                return Err(malformed(id, b, "binary"));
            }
            let _ = write!(out, "\"{b}\"");
        }
        Value::Ref(target) => {
            let _ = write!(out, "#{target}");
        }
        Value::List(items) => write_list(out, items, id)?,
        Value::Typed(name, inner) => {
            write_keyword(out, name, id)?;
            out.push('(');
            write_value(out, inner, id)?;
            out.push(')');
        }
    }
    Ok(())
}

/// A standard keyword, or a user-defined one after `!`.
fn write_keyword(out: &mut String, name: &str, id: Option<Id>) -> Result<(), WriteError> {
    if !is_name(name.strip_prefix('!').unwrap_or(name)) {
        return Err(malformed(id, name, "a keyword"));
    }
    out.push_str(name);
    Ok(())
}

fn malformed(id: Option<Id>, text: &str, expected: &'static str) -> WriteError {
    WriteError::Malformed {
        id,
        text: text.to_string(),
        expected,
    }
}

/// Whether `name` is an upper-case letter or `_`, then upper-case letters, digits and `_`.
fn is_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_uppercase() || b == b'_')
        && bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// Whether `binary` is a count of unused bits from 0 to 3, then upper-case hex digits.
fn is_binary(binary: &str) -> bool {
    let mut bytes = binary.bytes();
    bytes.next().is_some_and(|b| (b'0'..=b'3').contains(&b))
        && bytes.all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
}

/// A real as Part 21 writes it, with the shortest digits that read back to the same value, or
/// `None` when it is not finite. [`write_real`] appends the same text to a string.
pub fn real(x: f64) -> Option<String> {
    let mut out = String::new();
    write_real(&mut out, x)?;
    Some(out)
}

/// Appends a real as Part 21 writes it: the shortest digits that read back to the same value,
/// always with a decimal point, and `E` before an exponent. A value that is not finite has no
/// form; it gives `None` and appends nothing.
pub fn write_real(out: &mut String, x: f64) -> Option<()> {
    if !x.is_finite() {
        return None;
    }
    let start = out.len();
    let _ = write!(out, "{x:?}");
    let mut exponent = out[start..].find('e').map_or(out.len(), |e| start + e);
    if !out[start..exponent].contains('.') {
        out.insert(exponent, '.');
        exponent += 1;
    }
    if exponent < out.len() {
        out.replace_range(exponent..exponent + 1, "E");
    }
    Some(())
}

/// A string as Part 21 writes it: between quotes, with `'` and `\` doubled, and anything but
/// printable ASCII written as hex in `\X2\…\X0\` (UTF-16) or `\X4\…\X0\` (beyond U+FFFF).
pub fn string(s: &str) -> String {
    let mut out = String::new();
    write_string(&mut out, s);
    out
}

/// A string between quotes, with `'` and `\` doubled, and anything but printable ASCII written as
/// hex: 4 digits per character in `\X2\…\X0\`, or 8 in `\X4\…\X0\` for characters beyond U+FFFF.
fn write_string(out: &mut String, s: &str) {
    out.push('\'');
    let mut group: Option<&str> = None;
    for c in s.chars() {
        match c {
            ' '..='~' => {
                if group.take().is_some() {
                    out.push_str("\\X0\\");
                }
                match c {
                    '\'' => out.push_str("''"),
                    '\\' => out.push_str("\\\\"),
                    c => out.push(c),
                }
            }
            c => {
                let (start, digits) = match c.len_utf16() == 1 {
                    true => ("\\X2\\", 4),
                    false => ("\\X4\\", 8),
                };
                if group != Some(start) {
                    if group.is_some() {
                        out.push_str("\\X0\\");
                    }
                    out.push_str(start);
                    group = Some(start);
                }
                let _ = write!(out, "{:0digits$X}", u32::from(c));
            }
        }
    }
    if group.is_some() {
        out.push_str("\\X0\\");
    }
    out.push('\'');
}
