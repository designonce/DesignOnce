# golf_core::part

The boundary representation store.

A `Part` keeps the `geometry` module's records in tables, gives them their versioned keys, and keeps
the indexes of which records use which. Operations construct, edit, move and mirror parts. The
records and the queries on them are in `geometry`, and read a part through `PartView`.
