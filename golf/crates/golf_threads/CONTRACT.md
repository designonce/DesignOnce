# golf_threads contract

- `Designation::parse` accepts every spelling its documentation lists, and refuses a size, pitch,
  series or class its standard does not list with the nearest ones it does.
- `Designation`'s `Display` writes one spelling for each value, and `parse` reads it back to the
  same value. Every alternative spelling of a designation parses to the same value as its canonical
  spelling.
- `Designation::listed` gives each series' sizes in size order, smallest diameter first and then
  from the coarsest pitch, with no repeats. A metric designation without a pitch names the coarse
  pitch, which is the largest ISO 261 lists for the diameter.
- With no class, `Spec::diameters` is the basic profile the standards print, the same for both
  sides; a trapezoidal thread's external and internal roots differ by the crest clearance. A class
  moves only its own side, by its allowance: the maximum-material profile. `with_allowance` replaces
  that movement on both sides. `Spec::basic_diameters` is the profile before any movement.
- `Spec::limits` are the standards' limits of size for the class, to the rounding the standards
  print, moved with the allowance as the diameters are.
- The tests check each computed column against a table printed by a source other than this crate's
  tables, cited in `tests/reference/`.
