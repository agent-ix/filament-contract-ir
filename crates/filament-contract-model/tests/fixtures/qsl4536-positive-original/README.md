# QSL-4536 exact positive package

`package.json` is the exact `actual.payload.package_bytes` emitted by the
FSL `positive-original` runtime authority packet fixture using current
Contract IR. Its SHA-256 is
`bc58fdad4f7646c79a6a4c5c8f21cddf9c5f720c1f0458d6005ea631c7fbbd8f`.

`model.semantic-ir.json` is that fixture's selected model document. The
allocator control reads the package bytes directly and supplies this model as
evidence; it does not synthesize a package or rewrite its wire fields.
