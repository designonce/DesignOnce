/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use golf_step::Entity;
use golf_step::Id;
use golf_step::ParseError;
use golf_step::Record;
use golf_step::StepData;
use golf_step::Value;
use golf_step::WriteError;

/// Every instance of `data`, by increasing id.
fn sorted(data: &StepData) -> Vec<&Entity> {
    let mut entities = data.entities().collect::<Vec<_>>();
    entities.sort_by_key(|e| e.id);
    entities
}

/// A file with an empty header and one data section holding `instances`.
fn with_instances(instances: &[u8]) -> StepData {
    let file = [
        b"ISO-10303-21;HEADER;ENDSEC;DATA;".as_slice(),
        instances,
        b"ENDSEC;END-ISO-10303-21;",
    ]
    .concat();
    StepData::parse(&file).expect("the file's structure holds")
}

/// Each issue's id and its message up to the excerpt of the text it was found near.
fn issues(data: &StepData) -> Vec<(Option<Id>, &str)> {
    data.issues
        .iter()
        .map(|i| (i.id, i.message.split(", near").next().unwrap_or_default()))
        .collect()
}

/// The string parameter of `#1=A('...');` with `body` between the quotes.
fn decoded(body: &[u8]) -> String {
    let data = with_instances(&[b"#1=A('".as_slice(), body, b"');"].concat());
    assert_eq!(data.issues, vec![]);
    data.record(Id(1), "A")
        .and_then(|r| r.string(0))
        .expect("#1's parameter is a string")
        .to_string()
}

/// `data` with one instance, #1, of the given records.
fn one_instance(records: Vec<Record>) -> StepData {
    let mut data = StepData::default();
    data.insert(Entity { id: Id(1), records });
    data
}

/// A record named `name` with parameters `params`.
fn record(name: &str, params: Vec<Value>) -> Record {
    Record {
        name: name.into(),
        params,
    }
}

#[test]
fn instances_that_cannot_be_parsed_are_skipped_and_listed() {
    let data = with_instances(b"#1=A(1);#2=B(#1,;#3=C(2);#4=();#5=D($);");
    assert_eq!(
        issues(&data),
        vec![
            (Some(Id(2)), "expected a value"),
            (Some(Id(4)), "a complex instance has no records"),
        ]
    );
    let ids = sorted(&data).iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(ids, vec![Id(1), Id(3), Id(5)]);
}

#[test]
fn a_header_record_that_cannot_be_parsed_is_listed_with_no_id() {
    let data = StepData::parse(
        b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('a'),'2;1');FILE_NAME('a',;\
          FILE_SCHEMA(('S'));ENDSEC;END-ISO-10303-21;",
    )
    .expect("the file's structure holds");
    assert_eq!(issues(&data), vec![(None, "expected a value")]);
    let names = data
        .header
        .iter()
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["FILE_DESCRIPTION", "FILE_SCHEMA"]);
}

#[test]
fn only_text_that_is_not_part_21_or_broken_structure_fails() {
    assert_eq!(
        StepData::parse(b"solid cube").unwrap_err(),
        ParseError::NotPart21
    );
    for broken in [
        b"ISO-10303-21;HEADER;ENDSEC;SECTION;ENDSEC;".as_slice(),
        b"ISO-10303-21;HEADER;ENDSEC;DATA('a',(1,);#1=A(1);ENDSEC;",
        b"ISO-10303-21 HEADER;ENDSEC;",
    ] {
        assert!(
            matches!(StepData::parse(broken), Err(ParseError::Syntax { .. })),
            "{}",
            String::from_utf8_lossy(broken)
        );
    }
}

#[test]
fn sections_comments_and_data_parameters_are_read() {
    let data = StepData::parse(
        b"ISO-10303-21;\n/* a comment */HEADER;FILE_SCHEMA(('S'));ENDSEC;\n\
          ANCHOR;<a>=#1;ENDSEC;\n\
          DATA('one',('S'));#1=A(/* inside */1,'a /* kept */ b');ENDSEC;\n\
          REFERENCE;#9=<x>;ENDSEC;SIGNATURE;abc;ENDSEC;\n\
          DATA;#2=B(#1);ENDSEC;END-ISO-10303-21;",
    )
    .expect("the file's structure holds");
    assert_eq!(data.issues, vec![]);
    assert_eq!(data.header.len(), 1);
    assert_eq!(
        data.record(Id(1), "A").map(|r| r.params.clone()),
        Ok(vec![
            Value::Integer(1),
            Value::String("a /* kept */ b".into())
        ])
    );
    assert_eq!(
        data.record(Id(2), "B").and_then(|r| r.reference(0)),
        Ok(Id(1))
    );
    assert_eq!(data.len(), 2);
}

#[test]
fn a_repeated_id_keeps_the_first_and_an_open_quote_ends_the_last_instance() {
    let data = with_instances(b"#1=A(1);#1=A(2);#2=B(#1,'open);#3=C(3);");
    assert_eq!(
        issues(&data),
        vec![
            (Some(Id(1)), "#1 is defined again; the first is kept"),
            (Some(Id(2)), "unterminated string"),
        ]
    );
    assert_eq!(data.record(Id(1), "A").and_then(|r| r.integer(0)), Ok(1));
    assert_eq!(data.len(), 1);
}

#[test]
fn issues_name_their_lines() {
    for line_end in ["\n", "\r\n"] {
        let text = [
            "ISO-10303-21;",
            "HEADER;",
            "ENDSEC;",
            "DATA;",
            "#1=A(1);",
            "#2=B(",
            "#1,;",
            "",
            "#3=C(2);",
            "#3=",
            "C(3);",
            "ENDSEC;",
        ]
        .join(line_end);
        let data = StepData::parse(text.as_bytes()).expect("the file's structure holds");
        let lines = data
            .issues
            .iter()
            .map(|i| (i.id, i.line))
            .collect::<Vec<_>>();
        assert_eq!(lines, vec![(Some(Id(2)), 6), (Some(Id(3)), 10)]);
    }
}

#[test]
fn a_byte_order_mark_is_skipped() {
    let data = StepData::parse(b"\xEF\xBB\xBFISO-10303-21;HEADER;ENDSEC;DATA;#1=A(1);ENDSEC;")
        .expect("a file with a byte order mark is Part 21");
    assert_eq!(data.issues, vec![]);
    assert_eq!(data.record(Id(1), "A").and_then(|r| r.integer(0)), Ok(1));
}

#[test]
fn an_enumeration_left_open_loses_only_its_instance() {
    let data = with_instances(b"#1=A(.T);#2=B(1.5);#3=C(2);");
    assert_eq!(issues(&data), vec![(Some(Id(1)), "expected '.'")]);
    assert_eq!(data.record(Id(2), "B").and_then(|r| r.real(0)), Ok(1.5));
    assert_eq!(data.record(Id(3), "C").and_then(|r| r.integer(0)), Ok(2));
}

#[test]
fn numbers_too_large_to_hold_are_issues() {
    let data = with_instances(
        b"#1=A(1.E999);#2=A(-1.E999);\
          #3=A(99999999999999999999);#4=A(-99999999999999999999);#5=A(1.E-999);",
    );
    assert_eq!(
        issues(&data),
        vec![
            (Some(Id(1)), "the real 1.E999 is too large"),
            (Some(Id(2)), "the real -1.E999 is too large"),
            (Some(Id(3)), "the integer 99999999999999999999 is too large"),
            (
                Some(Id(4)),
                "the integer -99999999999999999999 is too large"
            ),
        ]
    );
    // A real too small to hold is zero, which is within its rounding.
    assert_eq!(data.record(Id(5), "A").and_then(|r| r.real(0)), Ok(0.0));
}

#[test]
fn reals_read_in_every_form_part_21_writes_and_malformed_ones_are_issues() {
    let data = with_instances(b"#1=A(1.,1.E3,.5,-.5E2,+2.5e-1);#2=A(1.5.);#3=A(1..);");
    assert_eq!(
        data.record(Id(1), "A").map(|r| r.params.clone()),
        Ok(vec![
            Value::Real(1.0),
            Value::Real(1e3),
            Value::Real(0.5),
            Value::Real(-50.0),
            Value::Real(0.25),
        ])
    );
    assert_eq!(
        issues(&data),
        vec![
            (Some(Id(2)), "expected a number"),
            (Some(Id(3)), "expected a number"),
        ]
    );
}

#[test]
fn strings_are_decoded_from_escapes() {
    assert_eq!(decoded(b"it''s"), "it's");
    assert_eq!(decoded(b"a\\\\b"), "a\\b");
    assert_eq!(decoded(b"\\X2\\00E9006C00E8\\X0\\ve"), "\u{e9}l\u{e8}ve");
    assert_eq!(decoded(b"\\X4\\0001F600\\X0\\"), "\u{1f600}");
    assert_eq!(decoded(b"caf\\X\\E9"), "caf\u{e9}");
    assert_eq!(decoded(b"\\S\\i"), "\u{e9}");
    assert_eq!(decoded(b"x\\S\\''y"), "x\u{a7}y");
    assert_eq!(decoded(b"\\PA\\x"), "x");
}

#[test]
fn only_the_bytes_that_are_not_utf8_are_read_as_latin1() {
    assert_eq!(decoded("ünï".as_bytes()), "ünï");
    assert_eq!(decoded(b"caf\xE9"), "caf\u{e9}");
    assert_eq!(decoded(b"\xC3\xA9\xE9 caf\xE9"), "\u{e9}\u{e9} caf\u{e9}");
}

#[test]
fn line_breaks_inside_tokens_are_ignored() {
    assert_eq!(decoded(b"a\nb\r\nc'\n'd\\X2\\00\nE9\\X0\\"), "abc'd\u{e9}");
    let data = with_instances(
        b"\n#1\n2=CARTESIAN_\r\nPOINT(1.\n5E\n-3,-\n2,.T\nRUE.,#\n1\n2,\"0\r\nF\");\n",
    );
    assert_eq!(data.issues, vec![]);
    let point = data
        .record(Id(12), "CARTESIAN_POINT")
        .expect("#12 is a point");
    assert_eq!(
        point.params,
        vec![
            Value::Real(1.5e-3),
            Value::Integer(-2),
            Value::Enum("TRUE".into()),
            Value::Ref(Id(12)),
            Value::Binary("0F".into()),
        ]
    );
}

#[test]
fn a_corpus_file_written_and_read_again_is_the_same() {
    for file in [
        golf_test_data::CONE,
        golf_test_data::TORUS_HOLES,
        golf_test_data::BOILER_4_0,
    ] {
        let first = StepData::parse(&file.bytes()).expect("the file parses");
        let text = first.write().expect("the file's reals are finite");
        let second = StepData::parse(text.as_bytes()).expect("the written file parses");
        assert_eq!(second.issues, vec![], "{}", file.label);
        assert_eq!(second.header, first.header, "{}", file.label);
        assert_eq!(sorted(&second), sorted(&first), "{}", file.label);
        assert_eq!(
            second.write().expect("the file's reals are finite"),
            text,
            "{}",
            file.label
        );
    }
}

#[test]
fn every_kind_of_value_reads_back_as_written() {
    let mut data = StepData::default();
    let params = vec![
        Value::Null,
        Value::Derived,
        Value::Integer(-3),
        Value::Real(0.1),
        Value::Real(-1e-300),
        Value::String("it's a \\ back, élève 😀".into()),
        Value::Enum("T".into()),
        Value::Binary("0F".into()),
        Value::Ref(Id(7)),
        Value::List(vec![Value::Real(1.), Value::List(vec![])]),
        Value::Typed("LENGTH_MEASURE".into(), Box::new(Value::Real(25.4))),
    ];
    data.insert(Entity {
        id: Id(7),
        records: vec![record("THING", params)],
    });
    data.insert(Entity {
        id: Id(8),
        records: vec![record("A", vec![]), record("B", vec![Value::Integer(1)])],
    });
    let text = data.write().expect("every real is finite");
    let read = StepData::parse(text.as_bytes()).expect("the written file parses");
    assert_eq!(sorted(&read), sorted(&data));
    assert_eq!(read.last_id(), Id(8));
}

#[test]
fn instances_are_written_by_increasing_id() {
    let mut data = StepData::default();
    for id in [3, 1, 2] {
        data.insert(Entity {
            id: Id(id),
            records: vec![record("A", vec![Value::Integer(id as i64)])],
        });
    }
    assert_eq!(
        data.write(),
        Ok(
            "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=A(1);\n#2=A(2);\n#3=A(3);\n\
            ENDSEC;\nEND-ISO-10303-21;\n"
                .to_string()
        )
    );
}

#[test]
fn reals_are_written_with_the_shortest_digits_that_read_back() {
    let cases = [
        (1.0, "1.0"),
        (-2.5, "-2.5"),
        (0.1 + 0.2, "0.30000000000000004"),
        (1e-7, "1.E-7"),
        (1.5e300, "1.5E300"),
        (1e16, "1.E16"),
        (-0.0, "-0.0"),
        (5e-324, "5.E-324"),
    ];
    for (x, text) in cases {
        assert_eq!(golf_step::real(x).as_deref(), Some(text));
        let read = with_instances(format!("#1=A({text});").as_bytes());
        assert_eq!(
            read.record(Id(1), "A")
                .and_then(|r| r.real(0))
                .map(f64::to_bits),
            Ok(x.to_bits()),
            "{text}"
        );
    }
    let mut out = String::from("(1.5,");
    assert_eq!(golf_step::write_real(&mut out, 2e-7), Some(()));
    assert_eq!(golf_step::write_real(&mut out, f64::NAN), None);
    assert_eq!(out, "(1.5,2.E-7");
}

#[test]
fn a_real_that_is_not_finite_is_refused() {
    for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(golf_step::real(x), None);
    }
    let mut data = StepData::default();
    data.insert(Entity {
        id: Id(3),
        records: vec![record(
            "THING",
            vec![Value::List(vec![Value::Real(f64::NAN)])],
        )],
    });
    assert_eq!(data.write(), Err(WriteError::NotFinite(Some(Id(3)))));
    let mut header = StepData::default();
    header
        .header
        .push(record("FILE_SCHEMA", vec![Value::Real(f64::INFINITY)]));
    assert_eq!(header.write(), Err(WriteError::NotFinite(None)));
}

#[test]
fn strings_are_written_as_printable_ascii() {
    assert_eq!(
        golf_step::string("it's a \\, é😀\u{1}"),
        "'it''s a \\\\, \\X2\\00E9\\X0\\\\X4\\0001F600\\X0\\\\X2\\0001\\X0\\'"
    );
}

#[test]
fn names_and_binary_in_part_21_form_read_back() {
    let data = one_instance(vec![
        record("_A1", vec![Value::Enum("_T2".into())]),
        record(
            "!USER",
            vec![
                Value::Typed("_M".into(), Box::new(Value::Integer(1))),
                Value::Binary("3A0".into()),
            ],
        ),
    ]);
    let text = data.write().expect("every name is in Part 21 form");
    let read = StepData::parse(text.as_bytes()).expect("the written file parses");
    assert_eq!(read.issues, vec![]);
    assert_eq!(sorted(&read), sorted(&data));
}

#[test]
fn names_and_binary_that_would_not_read_back_are_refused() {
    let malformed = |text: &str, expected| WriteError::Malformed {
        id: Some(Id(1)),
        text: text.into(),
        expected,
    };
    let cases = [
        (record("Thing", vec![]), malformed("Thing", "a keyword")),
        (record("1A", vec![]), malformed("1A", "a keyword")),
        (record("", vec![]), malformed("", "a keyword")),
        (
            record("A", vec![Value::Typed("m".into(), Box::new(Value::Null))]),
            malformed("m", "a keyword"),
        ),
        (
            record("A", vec![Value::Enum("T.F".into())]),
            malformed("T.F", "an enumeration"),
        ),
        (
            record("A", vec![Value::Binary("0\"".into())]),
            malformed("0\"", "binary"),
        ),
        (
            record("A", vec![Value::Binary("4F".into())]),
            malformed("4F", "binary"),
        ),
    ];
    for (record, error) in cases {
        assert_eq!(one_instance(vec![record]).write(), Err(error));
    }
    assert_eq!(
        one_instance(vec![]).write(),
        Err(WriteError::NoRecords(Id(1)))
    );
    let mut header = StepData::default();
    header.header.push(record("file_schema", vec![]));
    assert_eq!(
        header.write(),
        Err(WriteError::Malformed {
            id: None,
            text: "file_schema".into(),
            expected: "a keyword",
        })
    );
}
