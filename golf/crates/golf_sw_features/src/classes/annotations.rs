/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Annotation, table and label styles in the part's drawing standard.
//! The option names are unknown. The font layouts recur across the different styles.

use crate::archive::ReadError;
use crate::archive::Reader;
use crate::classes::StyleFont;
use crate::classes::sw_class;

sw_class! {
    /// A font with line and colour settings.
    pub struct AnnotationFont {
        /// Three words before the colour.
        settings: [u32; 3],
        /// Text colour.
        colour: u32,
        /// The short before the line settings.
        flags: u16,
        /// Two line settings.
        lines: [LineStyle; 2],
        /// The font face and size.
        font: StyleFont,
    }
}

sw_class! {
    /// A line selector and its scale.
    pub struct LineStyle {
        /// The selector.
        kind: u16,
        /// The scale, often -1.
        scale: f32,
    }
}

sw_class! {
    /// The annotation styles that follow the dimension styles.
    pub struct Annotations {
        /// The first group of options.
        options: [u32; 16],
        /// Further display options.
        extra: [u32; 3] => since(7000),
        /// Two more words.
        state: [u32; 2] => since(8000),
        /// One additional word.
        mode: u32 => since(13000),
        /// The default annotation font.
        default: AnnotationFont,
        /// Options before the affixes.
        flags: [u32; 6],
        /// The last option.
        option: u32 => since(8000),
        /// Two affixes.
        affixes: [String; 2],
        /// The first setting before the separator.
        kind: u32,
        /// Two lengths.
        sizes: [f64; 2],
        /// Settings for the separator.
        separator_flags: [u32; 2],
        /// The separator, such as X.
        separator: String,
        /// Additional options.
        first: [u32; 5],
        /// Additional settings.
        second: [u32; 4] => since(6000),
        /// Three additional settings.
        third: [u32; 3] => since(7000),
        /// Another font.
        font: AnnotationFont,
        /// The rest of the annotation and table formats.
        groups: Vec<AnnotationFont> = groups,
        /// The table fonts.
        tables: Vec<StyleFont> = tables,
        /// The labels and their fonts.
        labels: LabelStyles,
    }
}

/// The option words of each annotation type precede its font.
fn groups(r: &mut Reader<'_>) -> Result<Vec<AnnotationFont>, ReadError> {
    let v = r.version();
    let mut fonts = Vec::new();
    words(
        r,
        10 + 2 * usize::from(v >= 6000) + 3 * usize::from(v >= 8000) + usize::from(v >= 9000),
    )?;
    fonts.push(AnnotationFont::read(r)?);
    let extra = usize::from(v >= 8000);
    for count in [11, 5, 11] {
        words(r, count + extra)?;
        fonts.push(AnnotationFont::read(r)?);
    }
    if v >= 9000 {
        words(r, 2)?;
        StyleFont::read(r)?;
        words(r, 5)?;
    } else {
        words(r, 6 + extra)?;
    }
    fonts.push(AnnotationFont::read(r)?);
    if v >= 6000 {
        for count in [10 + extra, 5 + extra, 3 + 5 * extra] {
            words(r, count)?;
            fonts.push(AnnotationFont::read(r)?);
        }
        if v >= 8000 {
            words(r, 11 + usize::from(v >= 10000))?;
            fonts.push(AnnotationFont::read(r)?);
        }
    } else {
        words(r, 1)?;
        fonts.push(AnnotationFont::read(r)?);
    }
    fonts.push(AnnotationFont::read(r)?);
    if v >= 11000 {
        words(r, 5)?;
        r.text()?;
    } else {
        words(r, 4)?;
    }
    fonts.push(AnnotationFont::read(r)?);
    if v >= 12000 {
        r.u32()?;
        for _ in 0..3 {
            r.text()?;
        }
    } else {
        r.u32()?;
    }
    fonts.push(AnnotationFont::read(r)?);
    words(r, 15 + usize::from(v >= 5000))?;
    StyleFont::read(r)?;
    for _ in 0..if v >= 5000 { 3 } else { 2 } {
        fonts.push(AnnotationFont::read(r)?);
    }
    if v >= 5000 {
        words(r, 3 + usize::from(v >= 6000))?;
        fonts.push(AnnotationFont::read(r)?);
    }
    Ok(fonts)
}

/// The table types share a pair of fonts and, from version 5000, three further fonts.
fn tables(r: &mut Reader<'_>) -> Result<Vec<StyleFont>, ReadError> {
    let v = r.version();
    let mut fonts = Vec::new();
    for i in 0..if v >= 9000 { 5 } else { 4 } {
        let options = match (i, v) {
            (0, ..5000) => 12,
            (0, 5000..6000) => 24,
            (0, _) => 28,
            (1, ..5000) => 13,
            (2, 5000..6000) => 19,
            (2, _) => 21,
            (4, _) => 12,
            _ => 10,
        };
        words(r, options + usize::from(v >= 8000))?;
        r.u16()?;
        if v >= 6000 {
            r.text()?;
            r.text()?;
        }
        if v >= 7000 {
            words(r, 3)?;
        }
        fonts.push(StyleFont::read(r)?);
        fonts.push(StyleFont::read(r)?);
        if v >= 5000 || i == 2 {
            words(r, 3)?;
            fonts.push(StyleFont::read(r)?);
        }
        if v >= 5000 {
            fonts.push(StyleFont::read(r)?);
            fonts.push(StyleFont::read(r)?);
            if v >= 7000 {
                fonts.push(StyleFont::read(r)?);
            }
            if i == 2 {
                if v >= 7000 {
                    r.u32()?;
                }
                fonts.push(StyleFont::read(r)?);
            }
        }
    }
    Ok(fonts)
}

fn words(r: &mut Reader<'_>, n: usize) -> Result<(), ReadError> {
    for _ in 0..n {
        r.u32()?;
    }
    Ok(())
}

sw_class! {
    /// Ten labels and two saved font faces.
    pub struct Labels {
        /// The labels.
        text: [String; 10],
        /// Options for the first font.
        options: [u32; 5],
        /// A byte before the first font.
        flags: u8,
        /// The first font.
        first: StyleFont,
        /// Four additional options.
        settings: [u32; 4],
        /// Three bytes before the second font.
        state: [u8; 3],
        /// The second font.
        second: StyleFont,
    }
}

sw_class! {
    /// A font with a flag byte.
    pub struct FlaggedFont {
        /// The flag before the font.
        flags: u8,
        /// The font.
        font: StyleFont,
    }
}

sw_class! {
    /// Two pairs of strings, each with a flag.
    pub struct LabelPairs {
        /// The first string.
        name: String,
        /// A byte before the first pair.
        first: u8,
        /// The first pair.
        values: [String; 2],
        /// A byte before the second pair.
        second: u8,
        /// The second pair.
        other: [String; 2],
        /// Six lists of alternate labels.
        alternatives: [Vec<String>; 6],
        /// Two extra words.
        options: [u32; 2] => since(7000),
    }
}

sw_class! {
    /// The labels, strings and fonts after the table styles.
    pub struct LabelStyles {
        /// The first settings.
        options: [u32; 2],
        /// Extra settings in early documents.
        early: [u32; 3] => before(5000),
        /// A further word.
        option: u32 => since(7000),
        /// The first ten labels.
        labels: Labels,
        /// Eight words and a short.
        flags: [u32; 8],
        /// The short before the next four labels.
        mode: u16,
        /// Four labels.
        names: [String; 4],
        /// The options before the next font.
        settings: [u32; 19],
        /// The bytes before the font.
        state: [u8; 3],
        /// The next font.
        first: StyleFont,
        /// Five options.
        display: [u32; 5],
        /// Two additional options.
        extra: [u32; 2] => since(7000),
        /// Two more options.
        later: [u32; 2] => since(13000),
        /// The second font.
        second: StyleFont,
        /// Settings for the separator.
        separator_options: [u32; 14],
        /// A separator, such as X.
        separator: String,
        /// A byte after the separator.
        mark: u8,
        /// Settings before the next strings.
        values: [u32; 4] => since(5000),
        /// Additional options.
        style: [u32; 2] => since(6000),
        /// Three more words.
        more: [u32; 3] => since(7000),
        /// An extra byte.
        byte: u8 => since(8000),
        /// A second byte.
        byte2: u8 => since(14000),
        /// The next seventeen strings.
        strings: [String; 17],
        /// An option and a string.
        kind: u32,
        /// The string after the option.
        text: String,
        /// Seven words and a short.
        data: [u32; 7],
        /// The short before the strings.
        tag: u16,
        /// Five strings.
        names2: [String; 5],
        /// The words before the font.
        words: [u16; 3],
        /// Another font with a flag.
        font: FlaggedFont,
        /// Two additional fonts.
        fonts: [FlaggedFont; 2] => since(6000),
        /// A word before the next ten labels.
        before: u32,
        /// Two more sets of ten labels.
        sets: [LabelSet; 2],
        /// Two groups of paired labels.
        pairs: [LabelPairs; 2],
        /// Two options.
        pair_options: [u32; 2],
        /// A label.
        label: String,
        /// Two words and a byte.
        label_options: [u32; 2],
        /// The byte before the strings.
        switch: u8,
        /// Two names.
        pair: [String; 2],
        /// The first font setting.
        selection: u32,
        /// The first selected font.
        selected: StyleFont,
        /// The next four settings.
        choices: [u32; 4],
        /// The second selected font.
        alternate: FlaggedFont,
        /// Settings before the third font.
        detail: [u32; 19],
        /// One more short.
        value: u16,
        /// An additional short in later documents.
        additional: u16 => since(11000),
        /// The third selected font.
        third: StyleFont,
        /// The last options.
        tail: [u32; 13],
        /// A further pair of words.
        tail_extra: [u32; 2] => since(9000),
        /// A byte before the strings.
        end: u8,
        /// Two strings.
        last_pair: [String; 2],
        /// Seven words before the next font.
        before_font: [u32; 7],
        /// A font with its flag.
        fourth: FlaggedFont,
        /// Eight words and a short before the final labels.
        last_options: [u32; 8],
        /// The short before the labels.
        last_mode: u16,
        /// Five more labels.
        last_labels: [String; 5],
        /// The options before the last font.
        last_settings: [u32; 12],
        /// A short before the additional settings.
        last_flags: u16,
        /// Additional settings in later documents.
        extension: [u32; 10] => since(11000),
        /// The final three bytes.
        extension_flags: [u8; 3] => since(11000),
        /// The final font.
        last: StyleFont,
    }
}

sw_class! {
    /// A group of ten labels, their fonts and settings.
    pub struct LabelSet {
        /// The labels.
        labels: Labels,
        /// Nine words and a short after the second font.
        options: [u32; 9],
        /// The final short.
        end: u16,
    }
}

#[cfg(test)]
mod tests {
    use super::LabelPairs;
    use crate::archive::ClassTable;
    use crate::archive::Reader;
    use crate::classes::describe;

    #[test]
    fn alternate_labels_have_their_own_counts() {
        let empty = [0xff, 0xfe, 0xff, 0];
        let mut bytes = empty.to_vec();
        for _ in 0..2 {
            bytes.push(0);
            bytes.extend(empty);
            bytes.extend(empty);
        }
        bytes.extend([1, 0, 0xff, 0xfe, 0xff, 1, b'X', 0]);
        bytes.extend([0; 10]);
        let mut r = Reader::new(&bytes, 0, 6000, ClassTable::new(), describe);
        let labels = LabelPairs::read(&mut r).expect("label alternatives");
        assert_eq!(labels.alternatives[0], ["X"]);
        assert!(labels.alternatives[5].is_empty());
        assert!(r.at_end());
    }
}
