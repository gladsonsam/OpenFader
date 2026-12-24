# OpenFader agent rules

Flutter mixer app (`app`) over an embedded Rust engine (`crates/`).
Brand is **OpenFader**, one word. License GPL-3.0-or-later.
The product tagline is **Control your mixer from any device**. Keep it consistent
across the README, website, package descriptions and GitHub About. Marketing
copy must be direct and factual; avoid metaphors, jokes and lifestyle slogans.

## Layout

- `app/lib/main.dart` — entry; `BootGate` runs staged boot, then `AppShell`.
- `app/lib/boot/` — `boot_controller.dart` (staged boot), `launch_screen.dart`,
  `fake_sim_engine.dart` (offline sim backend), `ffi_engine.dart` (real engine).
- `app/lib/shell/app_router.dart` — navigation and the single shell poll loop;
  sibling `*_store.dart` adapters implement the screen contracts.
- `app/lib/screens/` — `start.dart` (Connections front door), `channel.dart`
  + `channel_toolbar.dart`, `connection.dart`, `fx/meters/routing/scenes/settings/debug.dart`.
- `app/lib/mixer/` — mixer `page.dart`, `controller.dart`, `store.dart`,
  shared tokens in `design.dart`, widgets in `components/`.
- `app/lib/state/app_store.dart` — composition of the single store; sibling
  `app_store_*.dart` parts separate session, strips, processing, appearance,
  telemetry, destinations, libraries and presets by responsibility.
- `app/lib/core/output_*.dart` — injected output processing/preset contracts;
  output screens and widgets consume provider descriptors.
- `app/lib/core/mixer_provider_policy.dart` — typed neutral contracts and named
  provider policies consumed by generic state and screens.
- `app/lib/palette.dart` — immutable `ConsolePalette` theme extension. Resolve
  with `ConsolePalette.of(context)` in widgets; pass snapshots into painters and
  compare them in `shouldRepaint`. UI colors must not be global mutable state.
- `app/lib/{theme.dart,design.dart,u4law.dart}` — theme build, shared
  geometry/type (`AppDesign`), fader law. `ConsoleDensity` (`ui/density.dart`) carries the large-targets
  setting; resolve with `ConsoleDensity.of(context)`, never a static. Never hardcode colors; never touch the fader law casually
  (protocol values depend on it).
- `app/lib/engine.dart` — `Cmds` protocol + `EngineState`. `FakeSimEngine`
  must speak the same protocol as the native engine.
- `app/assets/brand/` — approved logo SVG/PNGs + opaque app icon source.
- `crates/` — `engine core audio transport flutter_bridge proto-xair proto-dl32s sim serve cli`.
- `crates/engine/src/engine/providers/` — driver-owned scene and selector
  adapters, including their validation, writes and readback.
- `crates/engine/src/provider_library_validation.rs` — registered native archive schemas.
- `crates/engine/src/drivers.rs` — driver layer, also consumed by CLI. `drivers/dyn_driver.rs`
  is the contract, `drivers/registry.rs` the registry, and each driver has its own file.
- `crates/proto-dl32s/src/lib.rs` — driver composition; sibling modules own
  lifecycle, inputs, assignments, preamps, metadata, telemetry, FX, destinations
  and output processing. Keep protocol mappings beside their owning module.
- `scripts/` — `ci-build-app.py`, `flutter-rust-ios.sh`, `flutter-rust-macos.sh`
  (Xcode build phases), `sync-version.mjs` (keeps `VERSION` + manifests in sync).
- `.github/workflows/ci.yml` — version check, `cargo check/clippy/test`, `flutter analyze`.
- Root `README.md` is the product one-liner. Keep the root clean: no new
  top-level docs files or directories without asking.

## Toolchain

- Use the Flutter and Rust versions pinned by CI. Install them with your
  platform's normal tooling and make them available on `PATH`.
- Node 24 for `scripts/sync-version.mjs`.

## Working loop

- One screen at a time: implement, visually verify in the running app, then
  commit. On Linux, the Linux desktop app satisfies the visual verification
  requirement. Use the viewport sizes relevant to the change and compare
  screenshots against the design mock at its specified dimensions when a mock
  is available.
- The app boots into the Connections start screen. Use Work offline to reach
  the mixer for visual checks that do not require a live connection.

## Visual standards (binding)

Read this before changing a screen, panel or mixer strip.

- Fast choice menus open beside the tapped control with `showAnchoredMenu` or
  `showAnchoredPopover`. Pass the actual trigger context (use `Builder` where
  needed). Bank, layer, mute-group, source and routing choices must not open as
  bottom sheets or centered choice lists.

- Reserve mixer height for channel strips and live controls. Keep secondary
  labels, layout management and error details in Tools, Settings or a detail
  surface. Use the existing toolbar for a compact, actionable status indicator.
  Add a full-width row only while a task needs it, and check fader travel at
  the shortest supported window.
- Keep channel identity visible as strips get shorter. Give spare strip
  height to usable fader travel first. Add EQ and dynamics previews only
  after the available height can support them alongside the fader.
- Visual bounds and hit areas are separate. Input keeps at least
  `AppDesign.touchTarget` (44); painted content stays inside the space it is
  given. A row that cannot hold both is a layout bug: shrink the visual body,
  then drop the row, then show the action unavailable with a reason. Never let
  a border, outline, focus ring, label or minimum height grow into the next
  row or the enclosing strip edge.
- Size from the allocated box (`LayoutBuilder`), not a fixed guess. Use the
  provider's real channel count, `ConsoleDensity.of(context)` for target
  density, and the shortest relevant window. If the surface cannot fit the
  control, change the composition, not the target size.
- Inset rows from their surface. A strip that places rows itself keeps its
  `AppDesign.spaceXs` inset on both sides and its existing inter-row gap; do
  not expand a row to the divider or add a second inset. Use
  `AppDesign.panelPadding`, `controlPadding` and `fieldPadding` for surfaces
  and groups. Keep spacing equal on both sides; one-sided padding is only for a
  deliberate optical alignment.
- Use shared tokens and roles: `AppDesign.space*`, `ConsoleTextRole`,
  `ConsolePalette`, theme shape/radius, `ConsoleButton` and
  `ConsoleIconButton`. Do not add page-local numeric spacing, sizes, colors or
  font sizes when a token exists. `scripts/ui_guard.py` already rejects raw
  Material controls, dialogs, numeric font sizes, color literals and numeric
  breakpoints.
- Labels name the action or value in at most 5 words and 36 characters. Prefer
  one or two words; the surface supplies context. Shared-width labels use
  `maxLines: 1` with ellipsis, or wrap in their own lane. Move explanation to a
  subtitle, helper line or dialog body; never a sentence in a button,
  tab, chip or strip label. The guard rejects longer literal action labels.
- The app has no hover tips. Do not add a `Tooltip`; pass `tooltip: ''` to a
  Flutter control that makes one by itself.
- Semantics are part of the layout: every action and toggle exposes its role
  and name, a disabled control exposes why it is disabled, and the visible body
  is not the only pointer target. Do not rely on color alone.
- Use icons that depict the action or object. Avoid sparkle and magic-wand
  icons, including for templates and automatic actions.
- Verify with realistic content, not placeholder strings: long channel,
  preset, destination and provider names; the narrow window; large targets on
  and off; the shortest supported height. Inspect the default window and at
  least one narrow window for every UI change.

## Gates (binding)

- `flutter analyze` in `app` must be clean — no exceptions.
- `python3 scripts/ui_guard.py check` must pass. Screens use the `ui/` library
  (ConsoleButton variants, ConsoleDialog helpers, ConsoleText roles, palette).
  After removing violations run `update` to lower the baseline; never raise it.
- `cargo test --workspace --locked` must stay green. It guards the desk
  protocol; do not expand it without being asked.
- Do NOT write frontend tests (widget/interaction/screenshot-diff suites)
  and do not gate on them. MVP verification includes clean analysis, app
  launch, connection checks, and manual visual verification. This lifts
  only at the owner's word.

## State rules

- The single shell-owned 80 ms poll loop is the only meter ticker;
  pages own no timers.
- Hot path (fader/mute/pan drags) updates per-strip `ValueNotifier`s in
  place — never `notifyListeners()` there. Global notifies are for
  structural changes only (strips, banks, connection).
- Screens render through store contracts (`ChannelStore`, `ConnectionStore`);
  `AppShell` implements them over the engine. Constructor injection only —
  screens never import `state/app_store.dart`.

## Mixer independence (binding)

- Generic application, UI, state, engine, audio and shared code consumes
  provider/driver capability contracts and descriptors. Use the connected
  provider's actual channel counts, ranges and native option sets. Do not
  assume a default mixer, branch on a branded model, or bake in 18/32-channel,
  FX or other model-specific layouts in shared paths.
- Existing vendor-specific branches in shared paths are migration debt, not a
  precedent for new coupling. Migrate them toward provider contracts as the
  affected paths are changed; do not claim unverified hardware support.
- A driver serves every model in its family. Keep each model's name and physical
  facts in the driver's one model table (for example
  `crates/proto-xair/src/models.rs`) and make other code ask for a fact, never
  compare a model name. Gate behaviour that was measured on one firmware or
  reviewed for one model with a field in that table.
- An unsupported or unknown provider must not silently inherit another mixer's
  fader law, control ranges or native options. Register and advertise the law
  and capabilities; where absent, make affected controls and readouts
  unavailable. Do not casually modify existing laws.
- Keep protocol mappings, native identifiers, quirks, discovery ports and
  validation beside the owning driver or adapter. Model selection, registry
  labels, explicitly named simulation fixtures and hardware diagnostics may
  identify a model. Adding a mixer should require a driver/provider integration,
  not rewrites of shared screens or features.
- Recording, import, export and manual virtual soundcheck must work independently
  of a network mixer, subject to actual OS driver, sample-rate and hardware
  channel limits. Snapshots, native files and routing are optional capabilities;
  automatic routing remains gated by a verified profile. When a capability is
  unavailable, expose its reason visibly. Never report fake success, invent
  mappings or rename vendor-specific behavior as generic.
- For each relevant change or audit, examine semantic coupling beyond brand
  searches, including defaults, counts, ranges, option sets and assumptions in
  shared flows. Validate against multiple differing descriptors or fixtures
  using the existing gates; do not add frontend tests or expand desk protocol
  tests without the owner's instruction.

## Mixer support status

- Compiling, passing generic tests or working against a simulator is not proof
  of hardware support. Say what was checked and on which model and firmware.
- Mark missing or partly wired features as such. Never fill a gap with another
  model's defaults.
- The website's compatibility page reads `landing/src/data/compatibility.json`.
  Update it when support for a mixer changes. Use "Testing needed" for mixers
  that wait for device tests.
- Keep public text minimal: show the status and what a user needs. Actions in
  the app and website are clearly styled buttons, not underlined labels.

## Local files

`.local/` is ignored by Git. Keep test tools, captures and personal notes
there, never in the repository. If `.local/AGENTS.md` exists, read it too.
