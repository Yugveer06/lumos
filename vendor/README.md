# Vendored crates

## i-slint-renderer-skia 1.17.1

Slint's renderer from crates.io, changed in `font_cache.rs`, `itemrenderer.rs`, `lib.rs` and, for the
`skia-bindings` dependency that needs, in `Cargo.toml`.

Upstream hands every font to Skia through `FontMgr::new_from_data`, which copies
the whole file, once for every weight of a variable font. The emoji font of
Windows is more than 12 MB. Here Skia reads the font file that is already mapped
into memory, and all weights share one typeface.

In `lib.rs`, `free_graphics_resources` also clears the cached layers of a
destroyed component. Without that, a new component at the same address showed the
picture of the old one, such as another emoji. Upstream fixed it after 1.17.1.

A `drop-shadow-blur` below zero blurs what was drawn before the element inside of its
shape, which Slint has no property for, as much as the opacity of `drop-shadow-color` says. `itemrenderer.rs` draws it, and as long as there is
one, `lib.rs` redraws the whole window.

Licensed under the Slint licenses in `i-slint-renderer-skia/LICENSES`.

To update Slint, copy the new version of the crate here and apply the changes to
`font_cache.rs`, `itemrenderer.rs` and `lib.rs` again, or drop this folder and the `[patch.crates-io]` entry in
the root `Cargo.toml` once upstream no longer copies.
