# golf_step contract

- `StepData::parse` reads the header and every instance it can. An instance that cannot be parsed is
  skipped and listed in `issues`, as is a complex instance with no records or a number too large for
  an `f64` or an `i64`; only a file that is not Part 21, or whose structure is broken, fails. An id
  defined twice keeps its first instance and lists the second; a quote left open ends the file's
  last instance. A UTF-8 byte order mark at the start is skipped.
- Strings are decoded from Part 21's escapes; each byte that is not part of valid UTF-8 is read as
  Latin-1. Line breaks are not part of any token: a string, binary, number, keyword, reference or
  enumeration split by one reads as if it were not.
- `write` gives the header, then every instance by increasing id, so the same data always gives the
  same text. Reals are written with the shortest digits that read back to the same value, a real
  that is not finite is refused, and strings are written with escapes for anything but printable
  ASCII (`\X2\` for characters up to U+FFFF, `\X4\` beyond). An instance with no records, a keyword
  or enumeration that is not upper-case letters, digits and `_` starting with a letter or `_` (a
  keyword may start with `!`), and binary that is not a digit from 0 to 3 followed by upper-case hex
  digits are refused.
- A file written and read again holds the same header and instances.
