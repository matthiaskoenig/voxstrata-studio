# M3: decisions open to the owner

What was decided while building M3 and is a matter of taste: what was chosen, why, and how to
change it.

## The weight of text in the light theme

![The same window at gamma 0.6, 0.8 and 1.0](m3-pictures/light-text-gamma.png)

- Chosen: no correction (gamma 1.0). The 0.6 of M2 made up for text that was drawn in the font's
  thinnest weight; at its true 400 it made body text look semibold, and the tab "Time courses" like
  the title under it. It costs some strength of the light words over the dark views, which keep
  about three quarters of the ink they have in the dark theme (0.6 kept 0.96, 0.8 kept 0.85).
- To change it: in `crates/voxstrata-ui/src/style.rs`, for the light theme, set
  `v.text_options.color_transfer_function` to `egui::epaint::FontColorTransferFunction::Gamma(0.8)`
  (less is heavier), and remake the pictures with `cargo xtask pictures --update --workspace`.
