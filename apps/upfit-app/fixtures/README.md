Test models for the import UI. Hand-written ones are public domain; no game files.

- `lightbar.obj` + `.mtl`: a 122 cm roof light bar written in centimetres (three boxes, three materials).
- `broken.obj`: faces that point at missing vertices (the import must refuse it in plain words).
- `locked.yft`: 56 bytes that are not a valid resource (no RSC7 header). Despite its name it is **malformed, not
  locked by an author**: Upfit must refuse it as "not a valid resource", never as "locked by its author".

Some tests also use real locked and unlocked exports of simple shapes. Those files are not published; the tests skip
without them and say so.
