# fontpack

Builds the fonts that are embedded into Umbruch: the WOFF2 files and the list of them in
`resources/fonts/bundled`, from the sources in `resources/fonts/fonts.toml`.

```
cargo run --release --manifest-path tools/fontpack/Cargo.toml          # rebuild resources/fonts/bundled
cargo run --release --manifest-path tools/fontpack/Cargo.toml -- --check   # verify that it is up to date
```

The sources are downloaded with `curl` into `tools/fontpack/cache` (or the directory given with
`--cache`) and checked against the SHA-256 in the manifest, so a source that changes upstream is
noticed. Every font is subset (hinting is removed; the CJK fonts keep the characters of
`resources/fonts/cjk-charset.txt` and some blocks), encoded as WOFF2 with the glyf transform and
decoded again to compare it with the subset.

To update a font, change its URL (the Noto fonts are pinned by commit) and SHA-256 in
`fonts.toml`, rebuild, and run the tests: the glyph shapes, metrics and metadata of a new version
can change what the tests see. The writing of the files is deterministic for the versions of
`skera` and `ttf2woff2` in `Cargo.lock`.
