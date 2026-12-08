/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The feature list in `swXmlContents/KeyWords`.

use crate::xml;

/// The `KeyWords` section: one entry per feature, as SolidWorks lists them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeywordList {
    /// The root element's `id`.
    pub id: Option<String>,
    /// The root element's `Name`.
    pub name: Option<String>,
    /// The root's `Configuration` children, in file order.
    pub configurations: Vec<KeywordConfiguration>,
    /// Every child element other than `Configuration`, in file order.
    pub features: Vec<KeywordFeature>,
}

/// A `Configuration` element of `KeyWords`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeywordConfiguration {
    /// Its `id` attribute, when it is an integer.
    pub id: Option<i64>,
    /// Its `Name` attribute; empty when it has none.
    pub name: String,
    /// Its `Material` attribute.
    pub material: Option<String>,
}

/// A child element of `KeyWords` other than `Configuration`: usually one feature. Text directly
/// in the root is one more entry, with the element name `#text`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeywordFeature {
    /// The element name, such as `Extrusion`, `Sketch`, `HoleWizard`, `Feature`.
    pub element: String,
    /// Its `id` attribute, when it is an integer: the feature id that
    /// [`Record::id`](crate::Record::id) also holds.
    pub id: Option<i64>,
    /// Its `Name` attribute; empty when it has none.
    pub name: String,
    /// The `Type` attribute, such as `Boss-Extrude`; absent on some elements.
    pub feature_type: Option<String>,
    /// All attributes, including those above.
    pub attributes: Vec<(String, String)>,
    /// Its `Dimension` children, in file order.
    pub dimensions: Vec<KeywordDimension>,
    /// Text of child elements that are not dimensions (`Cell`, note text).
    pub texts: Vec<String>,
}

/// A `Dimension` element of a [`KeywordFeature`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeywordDimension {
    /// Its `Name` attribute; empty when it has none.
    pub name: String,
    /// The value as displayed, in the document's units, with any markup.
    pub text: String,
    /// The last number in `text`, once markup such as `<MOD-DIAM>` is removed.
    pub value: Option<f64>,
    /// Digits after the decimal point in that number.
    pub decimals: u32,
}

/// Parses the section's bytes. Returns `None` when they hold no XML root.
pub fn parse(bytes: &[u8]) -> Option<KeywordList> {
    let text = String::from_utf8_lossy(bytes);
    let start = text.find('<')?;
    let root = xml::parse(&text[start..])?;
    let mut list = KeywordList {
        id: root.attribute("id").map(str::to_string),
        name: root.attribute("Name").map(str::to_string),
        ..KeywordList::default()
    };
    for child in root.children {
        if child.name == "Configuration" {
            list.configurations.push(KeywordConfiguration {
                id: child.attribute("id").and_then(|v| v.parse().ok()),
                name: child.attribute("Name").unwrap_or_default().to_string(),
                material: child.attribute("Material").map(str::to_string),
            });
            continue;
        }
        let (dimensions, texts): (Vec<_>, Vec<_>) =
            child.children.iter().partition(|c| c.name == "Dimension");
        list.features.push(KeywordFeature {
            id: child.attribute("id").and_then(|v| v.parse().ok()),
            name: child.attribute("Name").unwrap_or_default().to_string(),
            feature_type: child.attribute("Type").map(str::to_string),
            dimensions: dimensions
                .into_iter()
                .map(|d| dimension(d.attribute("Name").unwrap_or_default(), &d.text))
                .collect(),
            texts: texts.into_iter().map(|t| t.text.clone()).collect(),
            element: child.name.clone(),
            attributes: child.attributes.clone(),
        });
    }
    if !root.text.trim().is_empty() {
        list.features.push(KeywordFeature {
            element: "#text".to_string(),
            texts: vec![root.text.trim().to_string()],
            ..KeywordFeature::default()
        });
    }
    Some(list)
}

fn dimension(name: &str, text: &str) -> KeywordDimension {
    let (value, decimals) = last_number(&strip_markup(text)).unzip();
    KeywordDimension {
        name: name.to_string(),
        text: text.to_string(),
        value,
        decimals: decimals.unwrap_or(0),
    }
}

/// Removes `<...>` markup that `KeyWords` keeps in dimension text.
fn strip_markup(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// The last decimal number in `text` and its count of decimals. A comma is a
/// decimal point when the number has no full stop.
fn last_number(text: &str) -> Option<(f64, u32)> {
    let chars: Vec<char> = text.chars().collect();
    let mut end = chars.len();
    while end > 0 && !chars[end - 1].is_ascii_digit() {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    let mut start = end;
    while start > 0 && (chars[start - 1].is_ascii_digit() || matches!(chars[start - 1], '.' | ','))
    {
        start -= 1;
    }
    while start < end && !chars[start].is_ascii_digit() {
        start += 1;
    }
    let negative = start > 0 && chars[start - 1] == '-';
    let mut number: String = chars[start..end].iter().collect();
    if !number.contains('.') && number.matches(',').count() == 1 {
        number = number.replace(',', ".");
    }
    let number = number.replace(',', "");
    let decimals = number
        .find('.')
        .map_or(0, |p| u32::try_from(number.len() - p - 1).unwrap_or(0));
    let value: f64 = number.parse().ok()?;
    Some((if negative { -value } else { value }, decimals))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_dimension_text() {
        assert_eq!(last_number("3.175"), Some((3.175, 3)));
        assert_eq!(last_number(&strip_markup("<MOD-DIAM>11")), Some((11.0, 0)));
        assert_eq!(
            last_number(&strip_markup("10X <MOD-DIAM> 4.5")),
            Some((4.5, 1))
        );
        assert_eq!(last_number("-2,5"), Some((-2.5, 1)));
        assert_eq!(last_number("R"), None);
    }
}
