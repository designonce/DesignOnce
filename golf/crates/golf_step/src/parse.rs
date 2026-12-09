/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The Part 21 grammar: sections of instances `#n = KEYWORD(params);`.

use core::cell::Cell;
use core::num::IntErrorKind;
use std::borrow::Cow;

use crate::data::StepData;
use crate::error::ParseError;
use crate::error::ParseIssue;
use crate::string::decode;
use crate::string::find;
use crate::value::Entity;
use crate::value::Id;
use crate::value::Record;
use crate::value::Value;

/// The UTF-8 byte order mark, which some writers put before `ISO-10303-21`.
const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

pub(crate) fn parse(bytes: &[u8]) -> Result<StepData, ParseError> {
    let mut p = Parser {
        bytes,
        pos: if bytes.starts_with(BYTE_ORDER_MARK) {
            BYTE_ORDER_MARK.len()
        } else {
            0
        },
        counted: Cell::new((0, 1)),
        line_break: false,
    };
    p.skip();
    if !p.eat_word("ISO-10303-21") {
        return Err(ParseError::NotPart21);
    }
    p.expect(b';').map_err(|e| p.fail(e))?;
    let mut data = StepData::default();
    loop {
        p.skip();
        if p.at_end() || p.eat_word("END-ISO-10303-21") {
            break;
        }
        if p.eat_word("HEADER") {
            p.expect(b';').map_err(|e| p.fail(e))?;
            while !p.section_end() {
                let start = p.pos;
                match p.record().and_then(|r| p.expect(b';').map(|_| r)) {
                    Ok(record) => data.header.push(record),
                    Err(error) => {
                        data.issues.push(p.issue(None, start, error.message));
                        p.recover();
                    }
                }
            }
        } else if p.eat_word("DATA") {
            // `DATA;`, or `DATA('name', (schema));` in later editions.
            p.skip();
            if p.peek() == Some(b'(') {
                p.value().map_err(|e| p.fail(e))?;
            }
            p.expect(b';').map_err(|e| p.fail(e))?;
            while !p.section_end() {
                let start = p.pos;
                match p.instance() {
                    // The first instance with an id is kept, and any later one is an issue.
                    Ok(entity) if data.entities.contains_key(&entity.id) => {
                        let id = entity.id;
                        let message = format!("#{id} is defined again; the first is kept");
                        data.issues.push(p.issue(Some(id), start, message));
                    }
                    Ok(entity) => {
                        data.entities.insert(entity.id, entity);
                    }
                    Err((id, error)) => {
                        data.issues.push(p.issue(id, start, error.message));
                        p.recover();
                    }
                }
            }
        } else if p.eat_word("ANCHOR") || p.eat_word("REFERENCE") || p.eat_word("SIGNATURE") {
            // Sections this reader has no use for: skip to their ENDSEC.
            while !p.section_end() {
                p.recover();
            }
        } else {
            return Err(p.fail(p.error("expected HEADER, DATA or END-ISO-10303-21")));
        }
    }
    data.entities.shrink_to_fit();
    Ok(data)
}

/// How many bytes of the text after an error its message quotes.
const NEAR: usize = 24;

/// A syntax error at byte `pos`.
struct Syntax {
    pos: usize,
    message: String,
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    /// The last position whose line was counted, and its line.
    counted: Cell<(usize, usize)>,
    /// Whether a line break was passed since the last token was taken.
    line_break: bool,
}

impl<'a> Parser<'a> {
    fn at_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    /// The next byte of a token, past any line breaks, which are not part of the exchange
    /// structure.
    fn peek_in_token(&mut self) -> Option<u8> {
        loop {
            match self.peek() {
                Some(b) if is_line_break(b) => {
                    self.line_break = true;
                    self.pos += 1;
                }
                other => return other,
            }
        }
    }

    /// The bytes from `start` to the current position, without line breaks.
    fn token(&mut self, start: usize) -> Cow<'a, [u8]> {
        let bytes = &self.bytes[start..self.pos];
        match core::mem::take(&mut self.line_break) {
            true => Cow::Owned(
                bytes
                    .iter()
                    .copied()
                    .filter(|&b| !is_line_break(b))
                    .collect(),
            ),
            false => Cow::Borrowed(bytes),
        }
    }

    /// Skips whitespace and `/* comments */`.
    fn skip(&mut self) {
        loop {
            while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
                self.pos += 1;
            }
            if self
                .bytes
                .get(self.pos..)
                .is_some_and(|r| r.starts_with(b"/*"))
            {
                match find(&self.bytes[self.pos + 2..], b"*/") {
                    Some(end) => self.pos += 2 + end + 2,
                    None => self.pos = self.bytes.len(),
                }
            } else {
                return;
            }
        }
    }

    fn eat_word(&mut self, word: &str) -> bool {
        self.skip();
        let rest = &self.bytes[self.pos..];
        let after = rest.get(word.len()).copied();
        let ends = !after.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if rest.starts_with(word.as_bytes()) && ends {
            self.pos += word.len();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), Syntax> {
        self.skip();
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(&format!("expected '{}'", byte as char)))
        }
    }

    /// At `ENDSEC;` (consumed) or the end of the input.
    fn section_end(&mut self) -> bool {
        self.skip();
        if self.eat_word("ENDSEC") {
            let _ = self.expect(b';');
            return true;
        }
        self.at_end()
    }

    /// The line of `pos`, counted from the last position counted.
    fn line(&self, pos: usize) -> usize {
        let pos = pos.min(self.bytes.len());
        let (from, line) = self.counted.get();
        let newlines = |range: &[u8]| range.iter().filter(|&&b| b == b'\n').count();
        let line = match pos >= from {
            true => line + newlines(&self.bytes[from..pos]),
            false => line - newlines(&self.bytes[pos..from]),
        };
        self.counted.set((pos, line));
        line
    }

    fn error(&self, message: &str) -> Syntax {
        let near: String = self.bytes[self.pos..]
            .iter()
            .take(NEAR)
            .map(|&b| b as char)
            .collect();
        Syntax {
            pos: self.pos,
            message: format!("{message}, near {near:?}"),
        }
    }

    /// The error that fails the whole file.
    fn fail(&self, error: Syntax) -> ParseError {
        ParseError::Syntax {
            line: self.line(error.pos),
            message: error.message,
        }
    }

    /// An issue for the instance or header record that starts at `start`.
    fn issue(&self, id: Option<Id>, start: usize, message: String) -> ParseIssue {
        ParseIssue {
            id,
            line: self.line(start),
            message,
        }
    }

    /// Skips past the next `;` outside strings, comments and binary.
    fn recover(&mut self) {
        while let Some(b) = self.peek() {
            match b {
                b'\'' => {
                    self.pos += 1;
                    let _ = self.string_body();
                }
                b'"' => {
                    self.pos += 1;
                    while self.peek().is_some_and(|b| b != b'"') {
                        self.pos += 1;
                    }
                    // Past the closing quote, where there is one.
                    self.pos = (self.pos + 1).min(self.bytes.len());
                }
                b'/' if self.bytes[self.pos..].starts_with(b"/*") => self.skip(),
                b';' => {
                    self.pos += 1;
                    return;
                }
                _ => self.pos += 1,
            }
        }
    }

    /// `#n = record;` or `#n = (record record ...);`.
    fn instance(&mut self) -> Result<Entity, (Option<Id>, Syntax)> {
        let id = self.reference().map_err(|e| (None, e))?;
        let with_id = |e| (Some(id), e);
        self.expect(b'=').map_err(with_id)?;
        self.skip();
        let records = if self.peek() == Some(b'(') {
            self.pos += 1;
            let mut records = Vec::new();
            loop {
                self.skip();
                if self.peek() == Some(b')') {
                    self.pos += 1;
                    break;
                }
                records.push(self.record().map_err(with_id)?);
            }
            if records.is_empty() {
                return Err(with_id(self.error("a complex instance has no records")));
            }
            records
        } else {
            vec![self.record().map_err(with_id)?]
        };
        self.expect(b';').map_err(with_id)?;
        Ok(Entity { id, records })
    }

    fn reference(&mut self) -> Result<Id, Syntax> {
        self.expect(b'#')?;
        let start = self.pos;
        while self.peek_in_token().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        core::str::from_utf8(&self.token(start))
            .ok()
            .and_then(|s| s.parse().ok())
            .map(Id)
            .ok_or_else(|| self.error("expected an instance number"))
    }

    fn keyword(&mut self) -> Result<String, Syntax> {
        self.skip();
        let start = self.pos;
        // User-defined keywords start with '!'.
        if self.peek() == Some(b'!') {
            self.pos += 1;
        }
        while self
            .peek_in_token()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            self.pos += 1;
        }
        let keyword = self.token(start);
        if keyword.is_empty() {
            return Err(self.error("expected a keyword"));
        }
        Ok(String::from_utf8_lossy(&keyword).to_ascii_uppercase())
    }

    /// `KEYWORD(params)`.
    fn record(&mut self) -> Result<Record, Syntax> {
        let name = self.keyword()?;
        self.expect(b'(')?;
        let params = self.list_items()?;
        Ok(Record { name, params })
    }

    /// The items of a list whose `(` has been read, and its `)`.
    fn list_items(&mut self) -> Result<Vec<Value>, Syntax> {
        let mut items = Vec::new();
        self.skip();
        if self.peek() == Some(b')') {
            self.pos += 1;
            return Ok(items);
        }
        loop {
            items.push(self.value()?);
            self.skip();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b')') => {
                    self.pos += 1;
                    return Ok(items);
                }
                _ => return Err(self.error("expected ',' or ')'")),
            }
        }
    }

    fn value(&mut self) -> Result<Value, Syntax> {
        self.skip();
        let Some(b) = self.peek() else {
            return Err(self.error("unexpected end of file"));
        };
        match b {
            b'$' => {
                self.pos += 1;
                Ok(Value::Null)
            }
            b'*' => {
                self.pos += 1;
                Ok(Value::Derived)
            }
            b'#' => self.reference().map(Value::Ref),
            b'\'' => {
                self.pos += 1;
                self.string_body().map(Value::String)
            }
            b'"' => {
                self.pos += 1;
                let start = self.pos;
                while self.peek_in_token().is_some_and(|b| b != b'"') {
                    self.pos += 1;
                }
                let text = String::from_utf8_lossy(&self.token(start)).into_owned();
                self.expect(b'"')?;
                Ok(Value::Binary(text))
            }
            b'.' if self
                .bytes
                .get(past_line_breaks(self.bytes, self.pos + 1))
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_') =>
            {
                self.pos += 1;
                let start = self.pos;
                while self
                    .peek_in_token()
                    .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    self.pos += 1;
                }
                let name = String::from_utf8_lossy(&self.token(start)).to_ascii_uppercase();
                self.expect(b'.')?;
                Ok(Value::Enum(name))
            }
            b'(' => {
                self.pos += 1;
                self.list_items().map(Value::List)
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => self.number(),
            b if b.is_ascii_alphabetic() || b == b'_' || b == b'!' => {
                let name = self.keyword()?;
                self.expect(b'(')?;
                let mut items = self.list_items()?;
                let inner = match items.len() {
                    1 => items.pop().expect("one item"),
                    _ => Value::List(items),
                };
                Ok(Value::Typed(name, Box::new(inner)))
            }
            _ => Err(self.error("expected a value")),
        }
    }

    /// The rest of a string whose opening quote has been read.
    fn string_body(&mut self) -> Result<String, Syntax> {
        let start = self.pos;
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated string")),
                Some(b'\'') => {
                    let next = past_line_breaks(self.bytes, self.pos + 1);
                    if self.bytes.get(next) != Some(&b'\'') {
                        break;
                    }
                    self.line_break |= next > self.pos + 1;
                    self.pos = next + 1;
                }
                Some(b) => {
                    self.line_break |= is_line_break(b);
                    self.pos += 1;
                }
            }
        }
        let text = decode(&self.token(start));
        self.pos += 1;
        Ok(text)
    }

    fn number(&mut self) -> Result<Value, Syntax> {
        let start = self.pos;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut real = false;
        let mut exponent = false;
        while let Some(b) = self.peek_in_token() {
            match b {
                b'0'..=b'9' => exponent = false,
                b'.' => real = true,
                b'E' | b'e' => {
                    real = true;
                    exponent = true;
                }
                b'+' | b'-' if exponent => exponent = false,
                _ => break,
            }
            self.pos += 1;
        }
        let bytes = self.token(start);
        let text = core::str::from_utf8(&bytes).expect("ascii");
        match real {
            true => match text.parse::<f64>() {
                Ok(x) if x.is_finite() => Ok(Value::Real(x)),
                Ok(_) => Err(self.error(&format!("the real {text} is too large"))),
                Err(_) => Err(self.error("expected a number")),
            },
            false => match text.parse() {
                Ok(n) => Ok(Value::Integer(n)),
                Err(e)
                    if matches!(
                        e.kind(),
                        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow
                    ) =>
                {
                    Err(self.error(&format!("the integer {text} is too large")))
                }
                Err(_) => Err(self.error("expected a number")),
            },
        }
    }
}

fn is_line_break(b: u8) -> bool {
    b == b'\n' || b == b'\r'
}

/// The first position from `pos` that is not a line break.
fn past_line_breaks(bytes: &[u8], pos: usize) -> usize {
    pos + bytes.get(pos..).map_or(0, |rest| {
        rest.iter().take_while(|&&b| is_line_break(b)).count()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('a test'),'2;1');
FILE_NAME('cube.step','2026-10-09T12:00:00',('me'),(''),'golf','golf','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));
ENDSEC;
DATA;
/* a comment */
#1 = CARTESIAN_POINT('',(0.,1.5,-2.E-3));
#2=DIRECTION('',(0.0,0.0,1.0));
#3 = AXIS2_PLACEMENT_3D('', #1, #2, $);
#10 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );
#11 = LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#10);
#12 = PRODUCT('it''s a part','name','',(#13));
#20 = BROKEN(#1,;
#21 = VERTEX_POINT('',#1);
ENDSEC;
END-ISO-10303-21;
";

    #[test]
    fn a_file_parses() {
        let data = StepData::parse(FILE.as_bytes()).expect("the test file parses");
        assert_eq!(data.len(), 7);
        assert_eq!(data.header.len(), 3);
        assert_eq!(
            data.schemas().expect("the schemas are a list of strings")[0]
                .split(' ')
                .next(),
            Some("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF")
        );

        let point = data
            .record(Id(1), "CARTESIAN_POINT")
            .expect("#1 is a point");
        assert_eq!(
            point.reals(1).expect("its coordinates are numbers"),
            vec![0.0, 1.5, -2e-3]
        );
        let axes = data
            .record(Id(3), "AXIS2_PLACEMENT_3D")
            .expect("#3 is a placement");
        assert_eq!(
            axes.reference(1).expect("its location is a reference"),
            Id(1)
        );
        assert_eq!(
            axes.optional_reference(3)
                .expect("its x axis may be left out"),
            None
        );

        let unit = data.entity(Id(10)).expect("#10 is in the file");
        assert!(unit.is("LENGTH_UNIT") && unit.is("SI_UNIT"));
        assert_eq!(
            unit.expect("SI_UNIT")
                .expect("#10 is an SI unit")
                .enumeration(0)
                .expect("its prefix is an enumeration"),
            "MILLI"
        );
        assert_eq!(unit.name(), "LENGTH_UNIT+NAMED_UNIT+SI_UNIT");

        let measure = data
            .record(Id(11), "LENGTH_MEASURE_WITH_UNIT")
            .expect("#11 is a measure");
        assert_eq!(measure.real(0).expect("its value is a typed number"), 25.4);
        assert!(
            matches!(measure.param(0).expect("it has a value"), Value::Typed(name, _) if name == "LENGTH_MEASURE")
        );
        assert_eq!(
            data.record(Id(12), "PRODUCT")
                .expect("#12 is a product")
                .string(0)
                .expect("its id is a string"),
            "it's a part"
        );

        // The broken instance is skipped, and what follows it still read.
        assert_eq!(data.issues.len(), 1);
        assert_eq!(data.issues[0].id, Some(Id(20)));
        assert!(data.get(Id(21)).is_some());
    }

    #[test]
    fn a_file_schema_that_is_not_a_list_of_strings_is_an_error() {
        let file = |schema: &str| {
            format!(
                "ISO-10303-21;HEADER;FILE_SCHEMA({schema});ENDSEC;DATA;ENDSEC;END-ISO-10303-21;"
            )
        };
        let data = StepData::parse(file("'AP214'").as_bytes()).expect("the file parses");
        assert_eq!(
            data.schemas().unwrap_err().to_string(),
            "FILE_SCHEMA parameter 0: expected a list, found 'AP214'"
        );
        let data = StepData::parse(file("(1)").as_bytes()).expect("the file parses");
        assert!(matches!(
            data.schemas(),
            Err(crate::DecodeError::WrongValue { index: 0, .. })
        ));
        let data = StepData::parse(file("()").as_bytes()).expect("the file parses");
        assert_eq!(data.schemas(), Ok(Vec::new()));
    }

    #[test]
    fn decode_errors_say_what_was_wrong() {
        let data = StepData::parse(FILE.as_bytes()).expect("the test file parses");
        let point = data
            .record(Id(1), "CARTESIAN_POINT")
            .expect("#1 is a point");
        assert_eq!(
            point.reference(1).unwrap_err().to_string(),
            "CARTESIAN_POINT parameter 1: expected a reference, found a list of 3"
        );
        assert_eq!(
            data.record(Id(2), "VERTEX_POINT").unwrap_err().to_string(),
            "#2 is a DIRECTION, not a VERTEX_POINT"
        );
        assert_eq!(
            data.entity(Id(99)).unwrap_err().to_string(),
            "#99 is missing"
        );
    }
}
