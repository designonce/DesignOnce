# golf_sw_features contract

- `read` fails only when `golf_xt_extract` cannot read the container. Everything else that cannot be
  decoded is left out of the result or listed in `Document::issues`, and the rest is kept.
- `keywords` is `swXmlContents/KeyWords`, read as XML after any bytes before the first `<`: the
  root's id and name, its `Configuration` children, and one `KeywordFeature` per other child, with
  every attribute, its `Dimension` children (name, text as shown, the last number in the text with
  markup such as `<MOD-DIAM>` removed, and its count of decimals), and the text of other children.
- `trees` has one `FeatureTree` per configuration id that has a `Contents/Config-<n>` or
  `Contents/Config-<n>-ResolvedFeatures` section (names compared without case), in increasing id
  order; `active` marks the configuration `golf_xt_extract` names active.
- A tree's `records` are the objects that own a name, in stream order, `Config-<n>` first: every
  place where a name object's tag (an old-class tag of `moNodeName_c`) directly follows another tag.
  Each has its stream, its offsets, its class index, its own map index as counted, its name, its id
  (`None` for -1), the flag byte, its input pointers, and its bytes (`raw`, from its tag to the next
  record).
- `class_source` says how the class name was found: `NewTag` (the record starts with a new-class
  tag: certain), `Counted` (looked up in the map as the scanner counted it: right where the count is
  right), `Keywords` (the only class that records with the same `KeyWords` element and type have),
  or `Unknown`.
- `owner` is the last record with an id before a record without one, in the same stream. `keyword`
  is the `KeyWords` entry with the record's id (`ResolvedFeatures` records, and `Config-<n>` records
  whose id `ResolvedFeatures` lacks).
- `parameter` is set on a record without an id whose class name contains `Parameter`, or whose class
  is not certain: the f64 at the version's position after the id (below). Lengths are metres, angles
  radians; `ParameterKind::Unknown` when the class is not known.
- `sketch` is set on records of a class whose name contains `ProfileFeature` when their range (to
  the next record with an id) holds sketch entity records in the 2015-and-later layout: points (id,
  coordinate flags, x and y in metres in the sketch plane), then lines and arcs as indices into the
  points, with `construction` (selector bit 3) and `in_profile` (state not 0); an arc has its centre
  and its sense, and is a full circle when its two end points are the same. Records of other shapes
  are listed by offset in `other_entities`.
- `profile` names the sketches a feature uses: from its input pointers when they name an earlier
  sketch record's map index (`Likely`, `profile_from_inputs`), else from `KeyWords`
  `DissectableChildren` (`Likely`), else the sketch record right before a feature of an extrusion,
  cut, revolve, boss, sweep or loft class (`Guess`).
- `face_refs` are the `...IdRep_c` objects in a record's range, each with the `moFR_c` objects after
  it as (feature id, time stamp, entity id).
- `partition` is the active configuration's partition read with `golf_xt`: every face and edge that
  has attributes, with their names and values, the lengths of straight edges and the radii of
  circles. `EntityAttributes::face_id` reads `FACE_ID_2001`.
- `appearances` are the colours of `ThirdPtyStore/VisualStates` when its one `visStateKeyData_c` key
  is `<configuration>_<display state>` (the name may be in angle brackets) for one configuration and
  that configuration is the active one; otherwise none. The part's colour is the first colour of a
  `moVisualProperties_c` whose four classes before it are `moCompHolder_c`, `moUnitComponent_c`,
  `visStateVisualPropertiesAttribute_c` (body `01 00 00 00` or `01 00 00 00 00 00`), in one of the
  three orders seen, optionally with `visStateVisualStateAttribute_c`. Appearance records (36 bytes:
  a prelude, feature id, time stamp, the u32 values 1, 1, 2, `07 80 01 00 00 00`, `09 80`, colour
  `0x00BBGGRR`) colour the part in `moCompHolder_c`, a body in `moCompSolidBody_c` (by the identity
  in its first 17 bytes, which `ATOM_ID_2001` holds), a feature's faces in `moCompFeature_c` (by
  feature id and time stamp, which `FACE_ID_2001` holds), and a face in `moCompFace_c` and
  `...SurfIdRep_c` (not resolved). `Likely`: read on many parts; not checked against SolidWorks.
- `assembly` is `swXmlContents/COMPINSTANCETREE` when present: the components of the configuration
  marked `swMostRecentConfiguration="YES"` (else the first), depth first, each with its instance
  name, the referenced file's saved path and type, the configuration it uses, suppressed, hidden,
  virtual and BOM flags, and its 4x4 transform. At most 32 levels and 100 000 components are read.
- `read_assembly` accepts a configuration name. If that configuration is unavailable, it returns the
  saved configuration. The tree marks any expansion that stops at a cycle or a limit.
- Any input gives a result without a panic, overflow or unbounded recursion. No allocation is sized
  by a length from the file beyond the section's own size; the map grows to at most index `0x7ffe`.
