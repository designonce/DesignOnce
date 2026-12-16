# golf_cadir_io contract

- Accept a non-fragment CADIR 11 model in millimetres, radians, kilograms and seconds, with positive
  tolerances. Ignore unneeded records including native data. Read the current geometry without
  replaying design history. No companion, conversion report or network access is needed.
- Reject ambiguous identifiers, cyclic product graphs and documents without usable solids. The input
  limit is 256 MiB. Record arrays have at most 250,000 entries. NURBS grids have at most 250,000
  poles and degree at most 32 on each axis. Products may nest 64 levels deep. Stop expansion after
  100,000 definition, occurrence and body visits combined.
- Read lines, circles, ellipses, planes, cylinders, circular cones, spheres, tori and NURBS. Use
  solved procedural caches. Keep shared topology, face orientation and colours. The first shell of a
  solid region encloses it and the rest bound voids. Omit a body if a required boundary is missing
  or unsupported. Never replace it with its display mesh.
- Place visible, unsuppressed occurrences and share repeated definitions. Without product structure,
  read bodies directly. Report omissions including mirrored or scaled placements, instance-specific
  bodies and nested overrides. Any geometry omission makes the result incomplete. Other independent
  solids remain available.
- Read resolved cosmetic thread face picks and threaded holes with resolved positions and direction.
  Prefer a designation or a listed diameter and pitch. Keep callouts where possible. Unresolved hole
  and thread families generate warnings with feature IDs. Missing thread information does not change
  geometric completeness. Geometry alone is sufficient.
