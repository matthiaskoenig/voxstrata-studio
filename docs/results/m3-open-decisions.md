# M3: decisions open to the owner

What was decided while building M3 and is a matter of taste: what was chosen, why, and how to
change it.

## The weight of text in the light theme

![The dark theme, and the light one at gamma 0.6, at 1.0, and at 1.0 with a heavier font over the views](m3-pictures/light-text-gamma.png)

- Chosen for the panels: no correction (gamma 1.0). The 0.6 of M2 made up for text that was drawn in
  the font's thinnest weight; at its true 400 it made body text look semibold, and the tab "Time
  courses" like the title under it.
- Chosen over the dark views: a heavier weight of the font. The gamma is one setting for all text of a
  theme, and at 1.0 the words over the views kept only about three quarters of the ink they have in
  the dark theme, the small muted ones ("glucose [mM]", the lines of a legend) the least. They now
  take a heavier cut at one pixel per point, less on a finer screen, and have 0.93 to 1.08 of the dark
  theme's ink, over a light slide too (a test of the gallery holds them there). The ground of the
  overlays and their shadow are the dark theme's as well; with the light theme's shadow some words
  were too bold. The store's notice and the number in a hollow pin take the same weight. Icons over
  the views do not yet: they have up to 9 % less ink than in the dark theme
  ([open](m3-rulings.md#for-the-owner-to-decide)).
- What it costs: these words are up to 3.6 % wider than in the dark theme (the numbers are not), so a
  long line may break or be cut a letter earlier. Everything measures them as they are drawn.
- To change it: the weights are `over_views_weight` in `crates/voxstrata-ui/src/fonts.rs`. For the
  panels, set `v.text_options.color_transfer_function` in `crates/voxstrata-ui/src/style.rs`, for the
  light theme, to `egui::epaint::FontColorTransferFunction::Gamma(0.8)` (less is heavier); the words
  over the views then need less weight. Remake the pictures with
  `cargo xtask pictures --update --workspace`.
