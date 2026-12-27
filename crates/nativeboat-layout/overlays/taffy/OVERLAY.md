# taffy overlay

taffy 0.14.0 as published on crates.io (MIT,
https://github.com/DioxusLabs/taffy), built by the workspace as a path
dependency, with one change:

- `src/compute/flexbox.rs`, `determine_container_main_size`: a flex
  container's min- and max-content size takes a scroll container item's
  contribution as its flex base size limited by the item's `min-width` and
  `max-width` (heights in a column), as it limits every other item's
  contribution and as browsers do. Upstream took the flex base size as it
  was, so an item with `overflow: hidden; max-width: 100px` and longer text
  sized its container by the whole text. Upstream main (v0.17.0) has the
  same code.

`Cargo.toml` keeps the published features and dependencies and leaves out
the examples, dev-dependencies and docs.rs metadata.
