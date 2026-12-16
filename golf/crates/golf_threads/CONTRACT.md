# golf_threads contract

- `Designation::parse` accepts every spelling its documentation lists, and refuses a size, pitch,
  series or class its standard does not list with the nearest ones it does.
- `Designation`'s `Display` writes one spelling for each value, and `parse` reads it back to the
  same value. Every alternative spelling of a designation parses to the same value as its canonical
  spelling.
- `Spec::from_record` reads back the spec `Spec::record` wrote.
- `Designation::listed` gives each series' sizes in size order, smallest diameter first and then
  from the coarsest pitch, with no repeats. A metric designation without a pitch names the coarse
  pitch, which is the largest ISO 261 lists for the diameter.
- With no class, `Spec::diameters` is the basic profile the standards print, the same for both
  sides; a trapezoidal thread's external and internal roots differ by the crest clearance. A class
  moves only its own side, by its allowance: the maximum-material profile. `with_allowance` replaces
  that movement on both sides. `Spec::basic_diameters` is the profile before any movement.
- `Spec::limits` are the standards' limits of size for the class, to the rounding the standards
  print, moved with the allowance as the diameters are.
- `Spec::mating` keeps the size, pitch, hand, starts and allowance, and pairs the class with one of
  the other side: a metric external class with `H` at its pitch grade from 4 to 8 (`6g` and `6H`,
  `5g6g` and `5H`), an internal one with `g` at its pitch grade and the nearest major-diameter grade
  of 4, 6 and 8 (`7H` and `7g6g`); a unified class with the same fit (`2A` and `2B`). No class stays
  none, and a pipe or trapezoidal class, or a metric class with no tolerance at the size, gives
  none.
- `Spec::blank_diameter` is the crest of `diameters`: the major diameter outside, the minor inside,
  with a Whitworth form's round crest cut halfway down.
- The tests check each computed column against a table printed by a source other than this crate's
  tables, cited in `tests/reference/`.
- `Spec::tap_drill` is ISO 2306's drill for a metric thread, which lies within its 6H minor
  diameter, and the common 75 % table's for UNC and UNF from `#0` to 1 inch; `clearance_hole` is ISO
  273's fine, medium or coarse hole (`ClearanceFit`) for a metric thread, and JIS B 1001's class 4
  hole (mainly for cast-in holes; its classes 1 to 3 are ISO 273's) for `ExtraCoarse`; for a unified
  thread ASME B18.2.8's close, normal or loose minimum hole, in inches as printed, at 25.4 mm to the
  inch; each fit's hole is larger than the one before, but class 4's is only at least coarse's (both
  are 10 at M8). UNC and UNF threads of one size share their holes. Both are the standards' printed
  values, not computed. `clearance_hole` refuses other series, `ExtraCoarse` for a unified thread,
  and a size its standard does not list (`ThreadError::NotListed`, naming the nearest sizes it
  lists).
- `Spec::cosmetic_diameters` runs inside from the basic minor diameter to grade 6's largest, and
  outside from `6g`'s (`2A`'s) smallest major diameter to the basic one, whatever the spec's class.
- `Spec::recorded_diameters` runs outside from the least of `cosmetic_diameters`' smallest, the
  blank and the made major diameter to the basic or made major diameter, and inside from the basic
  or made minor diameter to the basic or made major diameter. `diameter_allowance` is the tolerance
  and half the last digit of the diameter printed with at least two decimals.
- `Designation::find_in` gives the designations in a text, in order, each the longest run from a
  word's start that `parse` reads.
