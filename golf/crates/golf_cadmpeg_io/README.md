# golf_cadmpeg_io

Reads any CAD file [cadmpeg](https://github.com/cadmpeg/cadmpeg) decodes, such as CATIA, NX, Creo,
Inventor, SolidWorks, Solid Edge, Rhino, IGES and STEP, into a golf assembly. Each B-rep body is
built as a golf part from cadmpeg's records: each face on its surface, bounded by loops of edges cut
from their curves at their vertices. Cosmetic threads and threaded holes become thread notes on
their faces where the file gives a designation, or a major diameter and pitch; a thread with only a
diameter becomes a face note that `possible_threads` reads. It is not part of the `golf` crate, as
cadmpeg is built for native targets only.

## SolidWorks source reference

cadmpeg (`docs/formats/sldprt.md` §2.2 and §2.3) agrees with the map and counts in
`golf_sw_features/README.md`, and is the source of the feature block with its input pointers, the
sketch record head (state, selector, construction bit), the curve type and arc sense, the full
circle rule and the `moLogs_c` and `moStamp_c` layouts, each checked on files before use. Its
`docs/layouts/sldprt.md` lists about 125 more `ResolvedFeatures` layouts (extrusion trailers,
reference planes, coordinate systems) that are not used yet.
