# golf_core::mesh

Triangle meshes of a part's bodies, sheets and wireframes: the mesher reads a `part::Part` through a
`MeshScope`, which holds the faces one request covers, each read once with its domain and the
records the domain is bound to; its vertices and edges are read from the part.
