# taffy overlay

taffy 0.14.0 as published on crates.io (MIT,
https://github.com/DioxusLabs/taffy), built by the workspace as a path
dependency, with these changes:

- `src/compute/flexbox.rs`, `determine_container_main_size`: a flex
  container's min- and max-content size takes a scroll container item's
  contribution as its flex base size limited by the item's `min-width` and
  `max-width` (heights in a column), as it limits every other item's
  contribution and as browsers do. Upstream took the flex base size as it
  was, so an item with `overflow: hidden; max-width: 100px` and longer text
  sized its container by the whole text. Upstream main (v0.17.0) has the
  same code.
- `src/compute/flexbox.rs`, `determine_container_main_size`: an item's
  min- and max-content contribution is its size limited by its min and max
  sizes, plus its margins, as browsers add them. Upstream added the margins
  before limiting, so an item with `min-height: 22px`, 18px of content and
  14px of margins contributed 32px instead of 36px. Upstream main has the
  same code.

- `src/geometry.rs`, `src/compute/flexbox.rs`: a flex item's preferred size
  transfers through its `aspect-ratio` after the size it transfers is
  limited by the item's min and max sizes, as browsers transfer it. Upstream
  transferred the unlimited size, so an item with `width: 100%;
  max-width: 256px; aspect-ratio: 1` in a 320px column was 320 tall (VS
  Code's empty editor letterpress).

- `src/compute/block.rs`, `src/compute/flexbox.rs`,
  `perform_absolute_layout_on_absolute_children`: an absolutely positioned
  box of automatic width is measured and laid out in the inset-modified
  containing block, the area less its `left` and `right` (an auto one
  counting as zero when the other is set), as CSS Position 3 says and
  browsers size it. Upstream gave it the whole area, so a box at
  `left: -999em` wrapped its text at the container's width (VS Code's
  off-screen alerts), and one at `left: 50%` took the whole width.

- `src/compute/flexbox.rs`, `perform_absolute_layout_on_absolute_children`:
  the auto margins of an absolutely positioned box with both insets set in
  an axis share the containing block's size (the padding box) less the
  insets, the box and its other margins, as CSS2 §10.3.7 and §10.6.4 solve
  them and the block algorithm here does. Upstream shared the container's
  border-box size and ignored the insets, so `top: 0; bottom: 0;
  height: 100%; margin: auto` in a flex item with 4px borders got 4px
  margins and sat 4px low (VS Code's activity bar badges at the top of the
  side bar). Upstream main has the same code.

- `src/compute/flexbox.rs`, `determine_container_main_size`: a single-line
  row of automatic width sized into a definite space narrower than its
  flex base sizes takes that space, but no less than its min-content size
  (now computed by `intrinsic_main_size`, the former min- and max-content
  branch), as browsers fit a container's automatic width. Upstream took the
  sum of the base sizes, the max-content size, so an absolutely positioned
  box holding a row of wrapping text and a button grew to its `max-width`
  instead of shrinking to its containing block (VS Code's hovers were
  750px wide in a 458px editor). Upstream main has the same code.
  The space it is given is its content box's, so the fitted row adds its
  own padding and border (VS Code's webview find widget lost its 10px).

`Cargo.toml` keeps the published features and dependencies and leaves out
the examples, dev-dependencies and docs.rs metadata.
