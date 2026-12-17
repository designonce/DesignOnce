# golf_sw_features contract

- `read` fails only when `golf_xt_extract` cannot read the container. Everything else that cannot be
  decoded is left out of the result or listed in `Document::issues`, and the rest is kept.
- `keywords` is `swXmlContents/KeyWords`, read as XML after any bytes before the first `<`: the
  root's id and name, its `Configuration` children, and one `KeywordFeature` per other child, with
  every attribute, its `Dimension` children (name, text as shown, the last number in the text with
  markup such as `<MOD-DIAM>` removed, and its count of decimals), and the text of other children.
- `trees` has one `FeatureTree` per configuration id that has a `Contents/Config-<n>` or
  `Contents/Config-<n>-ResolvedFeatures` section (names compared without case) and that `KeyWords`
  lists, when it lists any, in increasing id order; `active` marks the configuration
  `golf_xt_extract` names active.
- With the writer's document version, `Config-<n>` and then `ResolvedFeatures` are read exactly with
  the class descriptions of `classes`, up to the first object the reader cannot read; the scanner
  reads the rest of each stream from there, with the map the reader left. `configuration_read` and
  `features_read` say whether each stream was read to its end, where the reader stopped, the class
  of the object it stopped in and why. From document version 11000, the part maps the header of
  `Config-<n>-ModelHeader` and each object of its ext list. Without the version, the scanner reads
  both streams. A partial sketch description keeps the map entries of its points and handles. The
  exploded view manager in the part indicates whether a zero word follows the top-level objects in
  `ResolvedFeatures`.
- A tree's `records` are the objects that own a name, in stream order, `Config-<n>` first: every
  place where a name object's tag (an old-class tag of `moNodeName_c`) directly follows another tag.
  Each has its stream, its offsets, its class index, its own map index as counted, its name, its id
  (`None` for -1), the flag byte, its input pointers, and its bytes (`raw`, from its tag to the next
  record).
- `class_source` says how the class name was found: `NewTag` (the record starts with a new-class
  tag: certain), `Read` (the exact reader, or the scanner inside an object it read with its class's
  description, read the tag: certain where the count is), `Counted` (looked up in the map as the
  scanner counted it: right where the count is right), `Keywords` (the only class that records with
  the same `KeyWords` element and type have), or `Unknown`. A counted class is dropped where records
  with new-class tags give the record's `KeyWords` element and type only other classes.
- `owner` is the last record with an id before a record without one, in the same stream. `keyword`
  is the `KeyWords` entry with the record's id (`ResolvedFeatures` records, and `Config-<n>` records
  whose id `ResolvedFeatures` lacks).
- `parameter` is set on a record without an id whose class name contains `Parameter`, or whose class
  is not certain (`NewTag` or `Read`): the f64 at the version's position after the id (below).
  Lengths are metres, angles radians; `ParameterKind::Unknown` when the class is not known.
- `sketch` is set on sketch records identified by class or the `Sketch` element of `KeyWords` when
  their range (to the next record with an id) holds sketch entity records: points (id, coordinate
  flags, x and y in metres in the sketch plane), then lines and arcs as indices into the points,
  with `construction` (selector bit 3) and `in_profile` (state not 0); an arc has its centre and its
  sense, and is a full circle when its two end points are the same. Records of other shapes are
  listed by offset in `other_entities`.
- `profile` names the sketches a feature uses: from its input pointers when they name an earlier
  sketch record's map index (`Likely`, `profile_from_inputs`), else from `KeyWords`
  `DissectableChildren` (`Likely`), else the sketch record right before a feature of an extrusion,
  cut, revolve, boss, sweep or loft class (`Guess`).
- `face_refs` are the `...IdRep_c` objects in a record's range, each with the `moFR_c` objects after
  it as (feature id, time stamp, entity id).
- `hole_wizards` are the records of the feature stream with an id that are Hole Wizard features
  (class `moHoleWzd_c`, or `KeyWords` element `HoleWizard`) whose selection and data block read. The
  reader uses the document version and the scanned body or component tags after the children. It
  follows the body selection, persistent mark, lists of references and end condition.
  `end_condition` is the u32 before the reference and depth, or null before version 4700.
  `HoleWizardData` then reads a u32 1, two `CString`s, three u32, three `CString`s, five finite f64,
  a `CString`, two u32 and two more `CString`s. All strings use UTF-16. Both dimension names must be
  nonempty. Except for family 5 (a simple hole), the standard, fastener, size and description must
  also be nonempty. `cosmetic_threads` are the cosmetic thread features between the feature and its
  block. A hole is tapped for family 3 and hole type 243 (blind) or 254 (through); only a tapped
  hole has a `designation`, `tap_drill` (inch where the standard's name has `Inch`, else
  millimetres, in metres) and `thread_length`. `modelled_thread_length` is the length its cosmetic
  threads give (`CosmeticThread::length`) when all that give one agree, else `thread_length`.
- `cosmetic_threads` are the cosmetic thread features of the feature stream whose data reads: the
  records with an id of class `moCosmeticThread_c`, `moDerivedCosmeticThread_c` or
  `moCThreadInstanceId_c`, or of another class not from a new-class tag whose `KeyWords` element and
  type are those of such a record, or of unknown class. The data is the first object between the
  feature and the next record with an id whose tag names `moCThreadData_c` and whose fields read;
  where none does, the first offset after a byte with bit 7 set, or after the class's name, where
  they read. The fields read are `ThreadHead`: u32 1, u32 0 or 1, u32 0, an end of 0, 1 or 2, a side
  of 0 or 1, a positive thread depth and radius, a finite non-negative length, a unit direction
  (within 1e-9) and, on a shaft, a thread depth less than the radius. Where it has no instances and
  the document version is known, `ThreadText` follows, with the strings the version writes; the four
  strings are empty where it does not read. `length` is `None` for a blind thread of length 0, and
  `Through` for one through or up to next.
- `threads` reads only the active configuration's tree. `holes` has one `HoleThread` per tapped hole
  with a designation: the feature id, name, designation, the callout
  `<description> (<standard>, <thread>)`, tap drill and `modelled_thread_length`. `standalone` has
  one `StandaloneThread` per cosmetic thread outside the Hole Wizard features: the feature id, name,
  the designation (the size when there is a standard, else that of a tapped hole a face reference of
  the feature names, else `metric_designation`), the callout, the thread's data and its length.
  `metric_designation` is `M<d>x<p>` when there is no standard, the major diameter is within 0.5e-6
  mm of a whole tenth of a millimetre `d`, and the thread depth is that of an ISO 261 pitch `p`
  within 0.5e-3 mm of minor diameter.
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
  by a length from the file beyond the section's own size. The map grows by a bounded number of
  entries per byte of the streams read and by the `ModelHeader` ext list's u16 count; a class the
  scanner makes from a name's owner has an index of at most `0x7ffe`.
- `operation_listing` gives a rough operation sequence for the active configuration or the first
  available one. After the key, each line binds one feature. References use earlier bindings.
  Arguments show their source or `TODO`. Counts group features by operation and exclude unresolved
  features from the complete count. The listing uses millimetres and degrees. Arc sweeps have a
  sign. A positive sweep goes counterclockwise. For a known start and parallel target plane, the
  listing gives the travel to the plane and the signed displacement along the sketch normal. A draft
  gives the pull direction along the neutral plane normal. Each identified wall gives its lean and
  signed angle relative to that direction. Drill sections use radius and depth along the drill
  direction. For a pointed blind hole, the listing distinguishes the cylinder depth from the depth
  to the point, both from the entry. A feature mirror or pattern lists its seeds in operation order.
  A mirrored tool has a separate result for subsequent face selections. Edge groups identify the
  earlier face sets and give the number of distinct support pairs. The listing distinguishes those
  pairs from the surviving faces of the fillet or chamfer.
