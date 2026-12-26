# M3 results: the model builder

M3 makes Studio build and run studies, not only show results. This page goes through what
[the design](../specs/2026-12-23-m3-model-builder-design.md) promised: its six goals, its sixteen
calls and its eight settled answers (settled by the builders of M3 while the owner was away, and his
to confirm). For each it says what was built, which tests show it, and where
it differs from the design. [The guide](../builder.md) says how to use it,
[the performance page](m3-performance.md) how fast it is, [the rulings](m3-rulings.md) what was
decided on the way and what is open.

**In short**: the goals are met for studies in general. One task was left out by the owner's
decision: the HCC demo did not become a builder study. Some things have not been seen by anybody and
are listed under [Not verified](#not-verified).

Tests are named by their function. Those of `voxstrata-studio` are in
`crates/voxstrata-studio/tests`, unless another crate is named; "in the page" means a check of
`cargo xtask web-e2e`, in a real Chrome.

## The goals

| | Goal | Built | Shown by | Differs |
|---|---|---|---|---|
| 1 | A builder document: study and scene edited as the JSON that was written, checked by the pinned contracts, with commands, undo and redo | `voxstrata_doc::builder` and `command` | doc: `a_study_opened_and_saved_is_the_same_bytes`, `one_edit_changes_one_value_of_the_file`, `every_edit_is_undone_and_done_again` | A changed file is laid out anew, and a number that was not touched may be spelled differently. Its value and the order of the keys stay. |
| 2 | The scene drawn before a run; what is picked there is selected in the forms | `builder/scene_view.rs`, `mesh_view.rs` | `a_click_on_a_face_selects_its_boundary`, `a_click_on_the_wall_of_a_vein_selects_its_boundary`, `the_walls_of_a_3d_mesh_are_picked_on_its_faces`, `a_region_is_dragged_by_its_sides`, `a_dragged_ellipsoid_is_one_step_of_undo` | Boundaries, regions and start shapes are picked. The areas of a mesh have colours and names, and a click on one selects nothing. A field has no place of its own in the drawing. |
| 3 | A check as the user types, in plain words, each message leading to its field | `voxstrata_doc::builder::check`, on a thread, in the page in a worker | `typing_goes_on_while_a_check_is_slow`, `a_message_leads_to_its_field`; doc: `each_contract_message_leads_to_its_field_or_section`, `every_schema_error_is_told_with_its_pointer`; in the page: `typing_goes_on_while_the_worker_checks` | The contracts give one error at a time, so of the rules only they know the first is shown. Some faults only the simulator finds; the failed run then leads to the field. |
| 4 | Runs on this machine, in the browser, on a server; the result opens by itself and fills | `voxstrata_compute::run` with three runners | compute: `the_real_simulator_runs_the_channel_study`, `the_channel_runs_on_the_real_server`; `the_channel_study_runs_on_the_real_simulator`, `a_lobule_fills_as_its_times_come`, `a_view_at_the_newest_time_ends_at_the_last_one`; in the page: `a_lobule_study_runs_from_the_builder_and_fills`, `a_box_of_voxels_runs_from_the_builder` | None. `a_view_at_the_newest_time_ends_at_the_last_one` is new, see [Found while closing](#found-while-closing). |
| 5 | The model editor started, shown and stopped from Studio, its results opened, its study taken in | `voxstrata_compute::compose`, `app/model_editor`, `app/editor_pane.rs` | `compose_take_in_edit_run_and_watch`, `the_service_is_started_from_the_settings_when_it_is_asked_for`, `closing_stops_the_service_while_the_window_draws`, `open_in_studio_shows_the_field_time_and_slice`, `edit_the_model_opens_its_composition`; compute: `the_real_service_starts_and_stops`, `the_real_service_lists_its_compositions` | The whole way was tested with a stand-in for the service. By the tests the real service was started, asked for its list and stopped. By hand, in Chrome through Studio's host, the real editor's page was opened, compositions were loaded, a result was opened with "Open in Studio" (its folder laid in by hand) and "Edit the model" was used (its origin file written by hand). Composing, exporting and simulating there were not seen. |
| 6 | The warning on an early token in `url.md`, and a check of the token's binding in CI | `docs/url.md`, `voxstrata-studio-web/tests/element.rs` | studio-web: `an_early_token_is_bound_to_the_first_server_of_the_markup`, `a_geometry_written_before_the_store_does_not_take_its_token`, `a_token_does_not_follow_a_store_set_to_another_host`, run by CI in headless Chrome | None. |

## The sixteen calls

| | Call | Built as called | Shown by |
|---|---|---|---|
| 1 | The Vue model editor is hosted, not rewritten | yes | `model_editor_opens_the_hosts_address`; in the page: `the_editor_stands_in_its_pane_and_makes_way_for_a_dialog` |
| 2 | On the desktop it is a tab of the browser | yes; a window of Studio's own is [open](m3-rulings.md#open-items) | `model_editor_opens_the_hosts_address`, `the_address_is_copied_and_not_shown` |
| 3 | The builder is a third way to work in the one window | yes, "Build" beside "View" | `view_goes_back_to_the_store_with_the_study_kept`, `the_channel_in_both_themes` |
| 4 | Forms come from the schema, with hand-made editors on top | yes; hand-made are boundaries, coefficients, mesh source, cells, start in space, times, files | `a_study_opens_with_its_outline_and_forms`, `every_format_starts_as_a_scene_the_contract_takes`, `every_field_of_the_forms_takes_every_key_that_is_typed` |
| 5 | No change in voxstrata or voxstrata-models | yes. Not something a test of this repository can show: it holds by the pinned tag in `Cargo.toml` and because no work was done there | none, for that reason |
| 6 | Regions are picked and given by numbers, not drawn freehand | yes, and a box or an ellipsoid has handles | `a_region_is_dragged_by_its_sides`, `escape_gives_a_drag_up_and_no_axis_is_below_nothing` |
| 7 | The lobule and HCC demos become builder studies | the lobule: yes. HCC: no, see [Left out](#left-out) | `the_lobule_demo_opens_as_a_study`, `an_old_link_runs_the_same_study`; in the page: `the_demos_of_the_bundle_are_what_m2_ran` |
| 8 | The document is the JSON as written, the types are derived | yes | doc: `a_study_opened_and_saved_is_the_same_bytes`, `half_made_input_is_an_error_to_fix_and_not_an_unknown_field` |
| 9 | A study with errors can be saved, not run | yes | `saving_with_errors_says_how_many`, `run_is_off_while_the_study_has_an_error_and_says_which` |
| 10 | The browser runs three kinds of study and refuses the rest with the reason | yes | compute: `the_refusal_is_the_expected_one_for_every_case`; in the page: `the_engine_agrees_with_every_case`, which holds the refusal against the engine's own |
| 11 | Geometry is computed where the scene gives it, else built by `voxstrata mesh`; no trees of `voxels` before a run | yes | `a_voxel_scene_draws_its_box_and_says_when_its_trees_come`, `lobules_in_3d_ask_for_their_mesh`, `the_real_mesher_meshes_a_lobule` |
| 12 | On the web a study lives in memory, with a draft, and is saved as a ZIP | yes | `a_study_saved_as_zip_opens_again_as_the_same_bytes`; in the page: `a_study_edited_is_restored_after_a_reload_and_saved`, `an_edit_outlives_a_reload_at_any_moment` |
| 13 | A new `Runner` replaces M2's trait | yes for studies. M2's runner stays for the HCC demo | compute: the tests of `local.rs`, `server.rs`, `browser.rs` |
| 14 | A run has its own folder with a copy of the study, stops as `voxstrata serve` stops one, ends with Studio | yes; what a kill of Studio leaves is [open](m3-rulings.md#open-items) | compute: `a_run_gets_its_own_folder_and_a_copy_of_the_study`, `a_simulator_that_ignores_the_stop_is_killed_and_its_child_too`, `finish_ends_every_process_of_studio`; `closing_asks_and_stops_the_run` |
| 15 | A study from the editor is offered as one quiet entry, never a dialog | yes | `the_next_study_replaces_the_entry_and_opens_nothing` |
| 16 | The vessels folder is a setting and is written into a tree study | yes | `a_tree_study_gets_the_vessels_folder_of_the_settings` |

## The eight settled answers

| | Question | Built as settled | Shown by |
|---|---|---|---|
| 1 | What the browser can run | yes; the channel is refused with each of its reasons | compute: `the_channel_study_is_refused_with_all_its_reasons`; in the page: `a_study_the_browser_does_not_run_says_every_reason` |
| 2 | Geometry before a result | yes, for all six formats | `the_scenes_in_pictures`, `the_meshes_in_pictures`, `the_voxels_of_a_long_box_are_drawn_close_up` |
| 3 | What the document is | yes | as call 8, and doc: `relative_paths_stay_as_written_and_resolve_beside_their_file` |
| 4 | Where a study lives on the web | yes: an address, a folder, a ZIP, a draft | `a_link_of_a_study_in_memory_says_it_is_not_in_it`; in the page: `a_study_opens_from_a_folder`, `a_study_opens_by_its_address_and_is_checked_in_the_worker` |
| 5 | The demos | the lobule: yes. HCC: see [Left out](#left-out). The refusal of `dynamic` coupling on this machine is built | compute: `the_dynamic_exclusive_model_is_refused_here` |
| 6 | When "Take into the builder" is offered | yes: the latest archive only | compute: `the_archive_of_a_study_is_told_and_the_answer_unchanged`; `a_study_is_taken_from_the_entry_into_the_builder` |
| 7 | The vessels of a tree study | yes | as call 16 |
| 8 | Stopping and closing | yes. The kill on Windows is tested by CI and has not been seen to work by us | compute: `a_group_is_ended_with_its_grandchildren`, `a_child_that_ignores_the_first_signal_is_killed`; `the_window_draws_while_a_run_is_stopping` |

## Left out

The plan had a task to turn the HCC demo into a builder study. The owner left it out: the code base
and the general simulator come first. The HCC demo works as in M2, with its own form, and M2's runner
stays in the code for it (`run_panel::{Runner, RunRequest, RunMessage}`, `HccPlan`).

## Found while closing

**A run could end with its last time not shown.** Someone who watches a run at its newest time expects
to be at the last one when it ends. In a long run the panel said "4 of 4 times" and the view stayed at
the third. At the end Studio asks for the store to be read once more, and in the same frame opened it
anew at the old time, because a read that was asked for did not count as going on. It counts now
(`StoreRefresh::busy`). `a_view_at_the_newest_time_ends_at_the_last_one` failed before (time 1 instead
of 3) and passes now.

## Pictures

All of generic studies, looked at one by one. Apart from the fault above, two things were seen in them and
left. The legend and the panel of maps cover a corner of the mesh in `polygons` and parts of the map under a
scene, which is [an accepted limit](m3-rulings.md#accepted-limits). A selected terminal inside a `vessels`
block is not seen, which is [an open item](m3-rulings.md#open-items). The windows named "desktop" and "web" ran on the Intel UHD 770; the others are the pictures the
tests compare with.

| | dark | light |
|---|---|---|
| Build mode with a result | [desktop](m3-pictures/build-native-dark.webp) | [web](m3-pictures/build-web-light.webp) |
| A run going | [dark](m3-pictures/run-going-dark.webp) | [light](m3-pictures/run-going-light.webp) |
| A run done | [dark](m3-pictures/run-done-dark.webp) | [light](m3-pictures/run-done-light.webp), [a lobule on the web](m3-pictures/run-web-light.webp) |
| The settings | [dark](m3-pictures/settings-dark.webp) | [light](m3-pictures/settings-light.webp) |
| Scene `avascular` | [desktop](m3-pictures/scene-avascular-dark.webp) | [desktop](m3-pictures/scene-avascular-light.webp) |
| Scene `voxels` | [desktop](m3-pictures/scene-voxels-dark.webp) | [desktop](m3-pictures/scene-voxels-light.webp) |
| The same, with a result and its trees | [desktop](m3-pictures/run-voxels-dark.webp) | [desktop](m3-pictures/run-voxels-light.webp) |
| Scene `lobules`, 2D | [dark](m3-pictures/scene-lobules-2d-dark.webp) | [light](m3-pictures/scene-lobules-2d-light.webp) |
| Scene `lobules`, 3D | [desktop](m3-pictures/scene-lobules-dark.webp) | [desktop](m3-pictures/scene-lobules-light.webp) |
| Scene `polygons` | [desktop](m3-pictures/scene-polygons-dark.webp) | [desktop](m3-pictures/scene-polygons-light.webp) |
| Scene `gmsh` | [desktop](m3-pictures/scene-gmsh-dark.webp) | [desktop](m3-pictures/scene-gmsh-light.webp) |
| Scene `vessels` | [desktop](m3-pictures/scene-vessels-dark.webp) | [desktop](m3-pictures/scene-vessels-light.webp) |
| A map under a scene | [dark](m3-pictures/scene-map-dark.webp) | [light](m3-pictures/scene-map-light.webp) |
| The model editor's dialog | [dark](m3-pictures/editor-native-dark.webp) | [light](m3-pictures/editor-native-light.webp) |
| The editor's pane on the web, with a stand-in page | [dark](m3-pictures/editor-pane-dark.webp) | [light](m3-pictures/editor-pane-light.webp) |

The meshes of the desktop pictures were made by the real simulator through "Build the mesh".

## The gates

Of 2026-12-26, on this machine (Linux 7.0), on the code of commit `a44dceb` ("fix: the web checks' job
runs sandboxed with read rights, and reasons are said in words"), the last one that changes code: what
follows it changes documents only. The two last rows, with the real simulator and the real service,
were run on the same code. The rows of the workspace also count the
tests that need a real simulator or a real service: without one they print a line, do nothing and
pass, so the two last rows are the only ones in which they ran.

| Gate | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | clean |
| clippy for wasm32 with SIMD, the ten crates of the page and the page's tests | clean |
| `cargo xtask check-deps` | passes |
| `cargo test --workspace --locked` on llvmpipe | 1944 passed, 0 failed, 2 ignored (measurements) |
| the same on the Intel UHD 770 | 1944 passed, 0 failed, 2 ignored |
| `cargo xtask web-e2e`, whole, in headless Chrome 159 | 117 checks, all passed |
| `cargo xtask pictures --workspace --no-fail-fast`, the pinned container | 1944 passed, 0 failed, 2 ignored |
| with the real simulator (voxstrata 0.3.0-rc.1): its version, the channel run, a mesh, a run on `voxstrata serve`, and the run and the mesh through the window | 6 of 6 passed |
| with the real service of voxstrata-models: started, its list, stopped | 2 of 2 passed |

**Not run here, only CI can**: the build and the tests on macOS and on Windows. CI runs them for
each push of the pull request (`ci.yml`: `lint`, `pictures`, `test` on macos-15 and windows-2025,
`wasm`). Its first runs found faults of Studio and of the tests on both; what was changed for
them, and what the tests leave out on each system, is in
[the rulings](m3-rulings.md#after-the-first-run-of-ci) (54 to 58). `cargo xtask web-e2e` is no
job of CI any more (ruling 54): after these changes it was run here again, whole, on the Intel
UHD 770, and all 117 checks passed; the workspace's tests on llvmpipe are 1945 now, all passed.

## Not verified

Nobody has seen these work yet:

- a simulation started in the model editor's page with the real simulator behind it, and composing,
  exporting and simulating through the page with the real service;
- the real page of voxstrata-models in the web pane, and a ZIP downloaded from it;
- "Open in the browser" with a real desktop browser;
- anything of M3 on Windows or macOS by a person, among it Cmd+Q on macOS while the editor's
  service runs: CI runs the tests there, and nobody has used the window;
- the web Studio in Safari;
- `cargo xtask web-e2e` on a hosted runner: it ran once and 10 of 117 checks failed there, and
  it is started by hand only since (open item 4 of [the rulings](m3-rulings.md#open-items));
- in a browser: the sentence of the run panel on a page that is not served safely, and the pane's
  sentence for a frame the browser could not make. Both are tested with stand-ins.
