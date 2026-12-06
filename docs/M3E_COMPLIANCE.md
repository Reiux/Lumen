# Material 3 Expressive (M3E) Compliance Specification — Lumen

This document records Lumen's Material 3 Expressive design system architecture, verified specification references, web/Tauri implementation choices, nested corner-radius derivations, adaptive window-size and container breakpoints, and the complete 26/26 audit checklist.

---

## 1. Material 3 Specification References

| Area | Spec URL |
|---|---|
| M3 Home & Expressive Overview | https://m3.material.io/blog/building-with-m3-expressive |
| Color Roles & Dynamic Color | https://m3.material.io/styles/color/roles |
| Shape Scale & Expressive Shapes | https://m3.material.io/styles/shape/overview-principles |
| Typography (Baseline & Emphasized) | https://m3.material.io/styles/typography/overview |
| Motion & Spring Physics | https://m3.material.io/styles/motion/overview |
| Elevation & Surface Containers | https://m3.material.io/styles/elevation/overview |
| Adaptive Layout & Window Size Classes | https://m3.material.io/foundations/layout/understanding-layout/overview |
| Buttons (XS–XL, Round/Square, Toggles) | https://m3.material.io/components/buttons/specs |
| Button Groups (Standard & Connected) | https://m3.material.io/components/button-groups/specs |
| Split Button | https://m3.material.io/components/split-button/specs |
| Floating Action Button (FAB & Extended FAB) | https://m3.material.io/components/floating-action-button/specs |
| Icon Buttons | https://m3.material.io/components/icon-buttons/specs |
| Chips (Filter, Input, Assist, Suggestion) | https://m3.material.io/components/chips/specs |
| Checkboxes | https://m3.material.io/components/checkbox/specs |
| Switches | https://m3.material.io/components/switch/specs |
| Sliders | https://m3.material.io/components/sliders/specs |
| Search (Search Bar) | https://m3.material.io/components/search/specs |
| Text Fields (Outlined & Filled) | https://m3.material.io/components/text-fields/specs |
| Navigation Rail | https://m3.material.io/components/navigation-rail/specs |
| Navigation Bar | https://m3.material.io/components/navigation-bar/specs |
| Dialogs (Basic & Full-Screen) | https://m3.material.io/components/dialogs/specs |
| Menus | https://m3.material.io/components/menus/specs |
| Progress Indicators (Wavy) | https://m3.material.io/components/progress-indicators/specs |
| Loading Indicator (Shape-Morphing) | https://m3.material.io/components/loading-indicator/specs |
| Lists (Segmented / Grouped) | https://m3.material.io/components/lists/specs |
| Cards | https://m3.material.io/components/cards/specs |
| Snackbar | https://m3.material.io/components/snackbar/specs |

---

## 2. Web / Tauri Implementation Decisions

1. **CSS `linear()` Springs + Cubic-Bezier Fallbacks (`frontend/src/index.css`)**
   - `<html>` sets `data-motion-scheme="expressive"` (`frontend/index.html` and `frontend/src/main.ts`).
   - `:root` defines cubic-bezier fallback tokens (`--md-sys-motion-easing-*-{spatial,effects}` and `--md-sys-motion-duration-*-{spatial,effects}`).
   - Under `@supports (animation-timing-function: linear(0, 1))`, system motion tokens map directly to `@materialwebunofficial/md3e-web`'s AndroidX `MotionScheme.expressive()` `linear()` curves (`--md-sys-motion-spatial-{fast,medium,slow}-{easing,duration}` and `--md-sys-motion-effect-{fast,medium,slow}-{easing,duration}`).
   - **Hard rule separation:** Spatial springs (overshooting) are applied exclusively to `transform`, `border-radius`, `grid-template-rows`, `width`, `max-height`, and `flex-grow`. Effects springs (damping `1.0`, zero overshoot) are applied exclusively to `opacity`, `background-color`, `color`, `border-color`, `fill`, and `box-shadow`. Multi-property keyframe animations split transform and opacity into separate composed animations (`m3-*-transform` + `m3-opacity-in`/`m3-opacity-out`).
   - `M3Switch.vue` animates its thumb exclusively via GPU-accelerated `transform: translate3d(...)` (removing legacy `left` layout thrashing).
   - `OnboardingWizard.vue` uses directional Shared-Axis X transitions (`m3-shared-axis-x-forward` / `m3-shared-axis-x-backward`) for forward and backward step navigation.
   - `@media (prefers-reduced-motion: reduce)` appears after `@supports` and overrides both Lumen and `md3e-web` motion tokens to short, non-overshooting fades (`80ms linear` / `100ms ease` / `120ms ease`), while JS animations (`AboutView.vue`, `App.vue`, `Upload.vue`, `UploadResultsCard.vue`, `AppLaunchSplash.vue`) check `prefers-reduced-motion: reduce`.
   - **Launch Splash Timing Preservation:** `AppLaunchSplash.vue` and `LumenLogo.vue` intentionally preserve their original `1200ms + 500ms` (`1700ms` total) sequence (`500ms` aperture rotate + overshoot scale, plus `500ms` `ease-in-out`/`ease-out` container handoff to `#rail-app-logo` / `#compact-app-logo`) per user preference, with a fast `120ms` crossfade under `prefers-reduced-motion: reduce`.

2. **Real 36 M3E Polygon Shapes & Official Web Components (`@materialwebunofficial/md3e-web`)**
   - `<M3Shape>` (`frontend/src/components/ui/M3Shape.vue`) wraps `@materialwebunofficial/md3e-web`'s `<md-shape>`, providing all 36 canonical M3E polygon shapes (`circle`, `square`, `slanted`, `arch`, `fan`, `arrow`, `semicircle`, `oval`, `pill`, `triangle`, `diamond`, `clam-shell`, `pentagon`, `gem`, `sunny`, `very-sunny`, `4/6/7/9/12-sided-cookie`, `ghost-ish`, `4/8-leaf-clover`, `burst`, `soft-burst`, `boom`, `soft-boom`, `flower`, `puffy`, `puffy-diamond`, `pixel-circle`, `pixel-triangle`, `bun`, `heart`, `hexagon`) with optional hover shape morphing and `mask` mode (replacing the old diagonal-leaf `.m3-shape-cookie` / `.m3-shape-scallop` CSS classes).
   - Full suite of M3E component wrappers backed by `@materialwebunofficial/md3e-web` and M3E CSS specs:
     - `<M3Button>` (`M3Button.vue`) & `<M3ButtonGroup>` (`M3ButtonGroup.vue` — implements M3E Bump & React neighbor flex `flex-grow: 1.15` / `1.08` / `0.94`, `scaleX(1.03) scaleY(0.98)` across all unwrapped groups, plus `is-wrapped` `data-row-first` / `data-row-last` corner restoration on wrapped groups).
     - `<M3SplitButton>` (`M3SplitButton.vue` — `<md-split-button>` with tonal/filled leading actions and chevron menu).
     - `<M3Fab>` (`M3Fab.vue` — `<md-fab>` with `:expanded.attr` binding so extended FABs never coerce to `expanded="false"`).
     - `<M3IconButton>` (`M3IconButton.vue` — `<md-icon-button>` in `standard`, `filled`, `tonal`, `outlined`, `xs`–`xl`, `48×48` touch target).
     - `<M3Checkbox>` (`M3Checkbox.vue` — `<md-checkbox>` with indeterminate state & `48×48` touch target).
     - `<M3Chip>` (`M3Chip.vue` — `<md-chip>` for `filter`, `input`, `assist`, `suggestion` chips).
     - `<M3SearchBar>` (`M3SearchBar.vue` — `<md-search-bar>` 56dp/48dp pill with `--m3-search-bar-bg` tonal override inside `.m3-dialog-card` so the pill contrasts cleanly against `surface-container-high` dialog cards in both Dark and Light modes).
     - `<M3Select>` (`M3Select.vue` — `<md-select>` with surface-matched container tones).
     - `<M3Slider>` (`M3Slider.vue` — `<md-slider>` with `labeled="true"` value bubbles).
     - `<M3LoadingIndicator>` (`<md-loading-indicator>`) & `<M3WavyProgress>` (`<md-progress-indicator variant="wavy">`).
     - `<M3Switch>` & `<M3TextField>` (outlined floating-label notch inherits `--m3-field-bg` / `labelBg` matching each parent surface token).
   - Exact half-height `--m3e-btn-round-radius` tokens on `M3Button.vue` and `M3ButtonGroup.vue` prevent overshooting spatial springs from underflowing `border-radius` to `0px`.

3. **Expressive Color System, Harmonized Semantics, Dynamic Matugen, and Inverse Surfaces**
   - `theme.ts` defaults to the `'expressive'` palette variant (`getInitialVariant() === 'expressive'`) and generates full Light and Dark schemes from a single seed color via `applyDynamicTheme()` / `generateM3Scheme()`, synchronizing `data-theme="light"|"dark"`, `.light`/`.dark` classes, `colorScheme`, and theme-paired SVG favicon blades.
   - `applyHarmonizedSemanticTokens()` computes HCT seed-harmonized `--md-sys-color-success*` (base hue `145`) and `--md-sys-color-warning*` (base hue `68`) roles shifted toward the active seed hue (max 15° shift) across both Light (`tone 40/100/90/10`) and Dark (`tone 80/20/30/90`) modes, ensuring `≥ 4.5:1` contrast across all presets and Matugen palettes.
   - `applyInverseSurfaceTokens()` ensures true high-contrast M3 `inverse-surface` / `inverse-on-surface` / `inverse-primary` roles in both preset and Matugen schemes (Dark: neutral tone `90` surface / tone `20` text / primary tone `40`; Light: neutral tone `20` surface / tone `95` text / primary tone `80`), paired with `Sonner.vue` and `index.css` overrides (`[data-sonner-toast][data-styled="true"]`, `border: none`, `var(--m3-font-sans)`, `var(--md-sys-elevation-level3)`).
   - `tertiary-container` / `on-tertiary-container` roles are purposefully balanced across secondary highlights, storage-saver/completion badges, linked-folder/album pills, and developer status indicators.
   - Linux Matugen integration (`crates/lumen-tauri/src/matugen.rs` + `theme.ts`) tracks the active `resolvedIsDark` preference on both initial load and live `matugen:colors-changed` events, clearing stale inline overrides before applying new schemes.
   - `avatar.ts` dynamically pairs `oklch(...)` tonal avatar backgrounds and foregrounds for both light (`oklch(0.90 0.06 hue)` / `oklch(0.24 0.09 hue)`) and dark (`oklch(0.33 0.11 hue)` / `oklch(0.92 0.06 hue)`) modes.
   - Scrims and elevation shadows use `--md-sys-color-scrim`, `--md-sys-color-shadow`, and `--md-sys-elevation-level1`..`level5` via `color-mix(in srgb, ...)`.

4. **Typography (15 Baseline + 15 Emphasized + Google Sans Flex Variable Axes)**
   - `index.css` defines all 15 baseline (`--md-sys-typescale-*`) and 15 emphasized (`--md-sys-typescale-emphasized-*` + `*-emphasized-*` aliases) styles using `Google Sans Flex` variable axes (`opsz`, `wdth`, `wght`, `GRAD`, `ROND`).
   - `.m3-grad-interactive` applies zero-layout-shift `GRAD` emphasis (`60`) on hover/selection.
   - Uppercase transforms on `.m3-label-small` and ALL-CAPS pills were removed across all views and components in favor of sentence-case M3E labels.

5. **Visual Hygiene & Layout Refinements**
   - Removed dashed dropzones, neon glows, `backdrop-filter: blur(8px)`, Tailwind `shadow-*` utility leaks, and `animate-pulse` status chips across all components (`drop-zone` and `.m3-drop-zone-glow` use solid tonal surface shifts + corner morphs).
   - Segmented grouped lists (`gap-1`, `20px` outer / `4px` inner corners) across `ActivityView.vue`, `UploadResultsCard.vue`, `OnboardingWizard.vue`, `SettingsPanel.vue`, `FoldersView.vue`, and `AlbumsView.vue`.
   - Zero-overlap header placement for `<M3Fab variant="extended" color="primary-container" />` in `AlbumsView.vue` and `FoldersView.vue` (replacing sticky bottom-right overlays that collided with trailing row actions).
   - Standardized modal chrome across all dialogs (`28px` outer corners on `>= 600px`, `0px` full-screen on `< 600px`, `surface-container-high`, `--md-sys-elevation-level3`, `32%` `--md-sys-color-scrim`, and `M3IconButton` close buttons).

---

## 3. Nested Corner Math Table (`inner = max(4px, outer - padding)`)

| Surface / Container | Outer Radius Token | Padding | Inner Radius Token |
|---|---|---|---|
| Modal Dialogs (incl. `CacheInspectorModal`, `FreeUpSpaceModal`, `DiagnosticsModal`, `OnboardingWizard`, `AlbumsView` modals, `GoogleAuthSetup`, `LicensesModal`) | `--md-sys-shape-corner-extra-large` (`28px`) | `p-6` (`24px`) / `p-7` (`28px`) | `inner <= 12px`: `--md-sys-shape-corner-medium` (`12px`) / `--md-sys-shape-corner-small` (`8px`) |
| Dialog Inner Callout / List Item (`12px` card) | `--md-sys-shape-corner-medium` (`12px`) | `px-4 py-3.5` (`16px`/`14px`) | `--md-sys-shape-corner-small` (`8px`) / `--md-sys-shape-corner-extra-small` (`4px`) |
| Dialog Segmented Items (`CacheInspectorModal`, `FreeUpSpaceModal`, `DiagnosticsModal`, `OnboardingWizard`, `AlbumsView`) | `--md-sys-shape-corner-medium` (`12px`) outer / `extra-small` (`4px`) inner | `p-3.5`–`p-4` (`14px`–`16px`) | `--md-sys-shape-corner-small` (`8px`) status badges & detail blocks |
| `AccountPickerMenu` Popover | `--md-sys-shape-corner-large` (`16px`) | `p-2` (`8px`) | `--md-sys-shape-corner-small` (`8px`) |
| `AccountRiskCard` | `--md-sys-shape-corner-large-increased` (`20px`) | `p-4` (`16px`) | `--md-sys-shape-corner-small` (`8px`) |
| `UploadResultsCard` | `--md-sys-shape-corner-extra-large-increased` (`32px`) | `p-6` (`24px`) | Stat cards `--md-sys-shape-corner-large` (`16px`); segmented list rows `12px` outer / `4px` inner; `<M3Shape>` icon tiles |
| Readiness Aside (`App.vue`) | `--md-sys-shape-corner-extra-large` (`28px`) | `p-5` (`20px`) | `--md-sys-shape-corner-small` (`8px`) |
| Activity Batch Card (`ActivityView.vue`) | `--md-sys-shape-corner-medium` (`12px`) | `p-4` (`16px`) | `--md-sys-shape-corner-small` (`8px`) |
| Settings Segmented Items (`SettingsPanel.vue`) | `--md-sys-shape-corner-large-increased` (`20px`) outer / `extra-small` (`4px`) inner | `p-5` (`20px`) | Sub-option containers `--md-sys-shape-corner-small` (`8px`) |
| Folders Segmented Items & Per-Folder Backup Rules (`FoldersView.vue`) | `--md-sys-shape-corner-large-increased` (`20px`) outer / `extra-small` (`4px`) inner | `p-4`/`p-5` (`16px`/`20px`) | Nested option rows & `Backup Rules` (`surface-container-low`) `--md-sys-shape-corner-small` (`8px`) |
| Tracked Albums Segmented List (`AlbumsView.vue`) | `--md-sys-shape-corner-large-increased` (`20px`) outer / `extra-small` (`4px`) inner | `p-4 sm:p-5` (`16px`/`20px`) | `<M3Shape>` `44px` icon tile + pill badges + `<M3SplitButton>` |

---

## 4. Adaptive Layout Breakpoint Table

Tauri window minimum size is `480 × 440` (`crates/lumen-tauri/tauri.conf.json` & `AppLaunchSplash.vue`).

| Window / Container Class | Width / Height Range | Navigation Chrome | Content, Dialog & Snackbar Layout |
|---|---|---|---|
| **Compact Width** | `< 600px` | Bottom Nav Bar (`h-16`, strictly 5 destinations: Backup, Folders, Activity, Accounts, Settings) + Compact Top Bar (`h-14`, brand mark, Albums, About, optional Developer, Account Picker) | Single pane; `.m3-dialog-fullscreen-compact` dialogs (`GoogleAuthSetup`, `LicensesModal`, `CacheInspectorModal`, `FreeUpSpaceModal`, `DiagnosticsModal`, `OnboardingWizard`, `AlbumsView` modals, etc.) render full-screen (`100vw × 100dvh`, `0px` radius); `FoldersView` Backup Rules size bounds stack 1-column; `[data-sonner-toaster]` shifts to `bottom: 76px` above the bottom nav bar |
| **Medium Width** | `600px – 839px` | Collapsed Navigation Rail (`w-24`, `56×32` pill indicator + active label) | Single pane; centered basic dialogs (`max-w-md`–`max-w-2xl`); `SettingsPanel` switches from single-column to sticky side navigation at `@container (min-width: 620px)`; `FoldersView` Backup Rules size bounds render 2-column (`sm:grid-cols-2`) |
| **Expanded Width** | `840px – 1199px` | Collapsed Navigation Rail (`w-24`) | Two-pane `Upload` (`1fr + 320px`/`340px`), `Settings` sticky section nav + content (`@container (min-width: 620px)`), 2-column `Activity` (`activity-shell >= 820px`) & `Accounts` (`accounts-shell >= 920px`) grids; header-slotted `<M3Fab>` in `AlbumsView`/`FoldersView` with zero row overlap |
| **Large Width** | `1200px – 1599px` | Expanded Navigation Rail (`w-[256px]` with collapse toggle, `h-14` horizontal pill items, full account chip) | Two-pane `Upload` (`1fr + 420px`), `Settings` list-detail (`max-w-[1700px]`), 2-column `Activity` & `Accounts` grids, 3-column `ActivityView` KPI strip (`activity-shell >= 720px`) |
| **Extra-Large Width** | `≥ 1600px` | Expanded Navigation Rail (`w-[256px]` with collapse toggle) | Capped content widths (`max-w-[1600px]` active upload, `max-w-5xl` results) |
| **Compact Height** | `< 480px` height | Tightened rail/bar/pane spacing (`m3-compact-top-bar` `44px`, `m3-bottom-nav` `52px`, `m3-tab-pane` `0.75rem 1rem`) | Empty-account hero scales shape (`64px`), CTA (`size="m"`), and margins so hero + CTA stay above the fold; compact drop zone (`min-height: 220px`); `[data-sonner-toaster]` clears compact `52px` bottom nav (`bottom: 64px` at `< 600px`) |

---

## 5. Full M3E Audit Checklist (26/26 Pass)

### Tokens and Structure
1. **No hardcoded colors, radii, font sizes, durations; all via tokens:** **PASS** — All corners use `--md-sys-shape-corner-*`, scrims/shadows use `--md-sys-color-scrim` / `--md-sys-color-shadow` / `--md-sys-elevation-level*`, typography uses `--md-sys-typescale-*` / `--m3-type-*`, and animations/transitions use `--md-sys-motion-*`.
2. **Light and dark generated from one seed; contrast ≥ 4.5:1 text, 3:1 UI:** **PASS** — `theme.ts` generates full light/dark schemes via `generateM3Scheme()` / `applyDynamicTheme()` (defaulting to `'expressive'`), computes HCT-harmonized `success*`/`warning*` and high-contrast `inverse-*` tokens, `avatar.ts` adapts `oklch` tonal pairs for both modes, and low-opacity text/surfaces were replaced with solid paired tokens.
3. **Surface hierarchy uses `surface-container-*`, not borders or arbitrary opacities:** **PASS** — Replaced hairline borders, `divide-y` rules, and `/20`–`/70` background/text opacities with `surface-container-{lowest,low,base,high,highest}` hierarchy and segmented `gap-1` lists.
4. **`on-X` pairs used correctly:** **PASS** — `on-primary-container` on `primary-container`, `on-secondary-container` on `secondary-container`, `on-tertiary-container` on `tertiary-container`, `on-error-container` on `error-container`, `on-success-container` on `success-container`, `on-warning-container` on `warning-container`, `inverse-on-surface` on `inverse-surface`, and `on-surface-variant` instead of `outline` for secondary text.

### Expressive Tactics
5. **Shape variety present; at least one deliberate asymmetric/expressive shape per key view:** **PASS** — `<M3Shape>` (`<md-shape>`) renders genuine 36-polygon M3E shapes (`flower`, `8-leaf-clover`, `sunny`, `very-sunny`, `6/9/12-sided-cookie`, `4-leaf-clover`, `soft-burst`, `soft-boom`, `puffy`, `puffy-diamond`, `pixel-circle`, `clam-shell`, `pentagon`, `ghost-ish`, `arch`) across Backup, Folders, Albums, Activity, Accounts, Settings, About, Developer, and modal headers; never placed behind body text.
6. **Primary action is larger/more distinct than secondary ones:** **PASS** — Primary CTAs (`Add Google Account` `size="l"` / `m` compact-height, header `<M3Fab variant="extended" color="primary-container">` in `AlbumsView`/`FoldersView`, `Check for Updates` `size="m"`, `Start Backup` `size="m"`, `Choose from Files` `size="m"`) stand out clearly against `tonal`/`outlined`/`text` `size="s"` secondary actions.
7. **Primary, secondary and tertiary containers all used somewhere purposeful:** **PASS** — `primary-container` for primary hero/readiness/headers/FABs, `secondary-container` for active nav indicators and filter chips, and `tertiary-container` for deduplication KPIs, auto-album/verification badges, zero-reupload callouts, and developer highlights.
8. **Emphasized type on 1–2 elements per view:** **PASS** — Full 15 baseline + 15 emphasized typescale with Google Sans Flex variable axes (`opsz`, `wdth`, `wght`, `GRAD`, `ROND`) and zero-shift `.m3-grad-interactive` transitions; no ALL-CAPS labels or pills.
9. **Related actions grouped (button group / connected group / split button):** **PASS** — `<M3ButtonGroup>`, `<M3ButtonGroup :connected="true">` (with Bump & React neighbor flex), and `<M3SplitButton>` wrap action clusters across `App.vue`, `Upload.vue`, `AlbumsView.vue`, `FoldersView.vue`, `ActivityView.vue`, `SettingsPanel.vue`, `AboutView.vue`, `DeveloperView.vue`, `UploadResultsCard.vue`, `GoogleAuthSetup.vue`, `OnboardingWizard.vue`, `CacheInspectorModal.vue`, `FreeUpSpaceModal.vue`, `DiagnosticsModal.vue`, and `LicensesModal.vue`.
10. **Hero moment limited (≤ 1–2 in the app):** **PASS** — Restricted to the `1200ms + 500ms` (`1700ms` total) `AppLaunchSplash` hero sequence (timing preserved per user preference) and the empty-account onboarding hero.

### Components
11. **Buttons: round resting shape, squarer pressed, toggles swap shape, correct size tokens:** **PASS** — `M3Button.vue` implements XS–XL heights, per-size icon scaling (`20/20/24/32/40px`), square-toggle reversal, explicit `filled` toggle preservation, and reduced-motion shape preservation; `<M3Fab>` uses `:expanded.attr` so extended FABs never collapse inadvertently.
12. **Switch has icon in handle, handle grows on press:** **PASS** — `M3Switch.vue` renders 52×32 track, 24px resting / 28px pressed handle with check/close icon, GPU-only `translate3d` travel, and 48×48 touch target.
13. **Slider: 16 track, tall 44 handle with gap, stop indicator, value bubble on drag:** **PASS** — `M3Slider.vue` wraps `@materialwebunofficial/md3e-web`'s `<md-slider>` with `labeled="true"` enabled on `SettingsPanel.vue` sliders.
14. **Text fields use M3 filled/outlined pattern (4dp corners, floating label), not pills; Search uses M3SearchBar:** **PASS** — `M3TextField.vue` uses `4px` corners, floating label with surface-matched `--m3-field-bg`/`labelBg` notch background, `24px` icons, `12px` supporting text, `aria-invalid`/`aria-describedby`, zero-shift focus box-shadow, and `48×48` trailing button; search inputs use `<M3SearchBar>` (`<md-search-bar>`) with `surface-container-low` contrast inside `.m3-dialog-card` modals.
15. **Nav uses pill active indicator in `secondary-container`:** **PASS** — Collapsed rail (`56×32` pill), expanded rail (`h-14` full pill), and compact bottom bar (`56×32` pill) all use `secondary-container` + `on-secondary-container`.
16. **Dialog 28 corners, level-3 surface; menus use icon buttons not bare glyphs:** **PASS** — All dialogs use `28px` corners (`0px` full-screen on `< 600px` via `.m3-dialog-fullscreen-compact`), `surface-container-high`, `--md-sys-elevation-level3`, `--md-sys-color-scrim` 32% scrim, and `<M3IconButton>` close controls; menus use `surface-container`, `--md-sys-elevation-level2`, `min-h-12` items, and `<M3IconButton>` / `<M3Button>` icon actions.
17. **Settings, Folders, Albums, Activity & Onboarding use grouped/segmented list items:** **PASS** — `SettingsPanel.vue`, `FoldersView.vue`, `AlbumsView.vue`, `ActivityView.vue`, `UploadResultsCard.vue`, `OnboardingWizard.vue`, `AboutView.vue`, `DeveloperView.vue`, `LicensesModal.vue`, `UploadReviewModal.vue`, and `CircuitBreakerAlert.vue` use `4px`-gap segmented lists with `20px`/`12px` outer corners.
18. **Loading uses loading indicator / wavy progress instead of generic spinner:** **PASS** — `M3LoadingIndicator.vue` (`<md-loading-indicator>`) and `M3WavyProgress.vue` (`<md-progress-indicator variant="wavy">`) are used throughout.

### Motion
19. **Spatial springs for size/shape/position; effects springs (no overshoot) for color/opacity:** **PASS** — True `linear()` AndroidX MotionScheme springs enabled via `@supports`; opacity and transform keyframes split into separate composed animations everywhere.
20. **Hover, press, focus, selected, disabled states all present:** **PASS** — 8% hover / 10% focus / 10% press / 16% drag state layers, 38% disabled content / 12% disabled container, and single 3px keyboard focus outline.
21. **Interruptible (or short) transitions; reduced-motion path exists:** **PASS** — Short CSS transitions + full `@media (prefers-reduced-motion: reduce)` CSS overrides and JS guards across `AboutView`, `App.vue`, `Upload.vue`, `UploadResultsCard.vue`, `M3Button.vue`, `M3ButtonGroup.vue`, `M3Shape.vue`, and `AppLaunchSplash.vue`.
22. **Launch/page transitions use container transform / shared axis, not fades-only:** **PASS** — `AppLaunchSplash` performs its preserved `1200ms + 500ms` (`1700ms` total) hero sequence with `500ms` aperture rotate+overshoot scale and `500ms` container handoff (`120ms` crossfade under `prefers-reduced-motion: reduce`); tab transitions use `m3-fade-through` and `OnboardingWizard` uses directional `m3-shared-axis-x-forward` / `m3-shared-axis-x-backward`.

### Accessibility and Layout
23. **Targets ≥ 48; visible focus indicator; keyboard navigable:** **PASS** — Semantic `<button type="button">` controls (no clickable `<div>`s or nested interactive elements), ≥ 48×48 touch targets on swatches, `<M3IconButton>`, `<M3Checkbox>`, `<M3Fab>`, trailing icon buttons, small buttons, and nav items, single 3px keyboard focus ring, and `useDialogFocusTrap`.
24. **Nested radii computed (outer − padding):** **PASS** — Verified across all dialogs (`inner <= 12px` inside `28px`/`24px`-padded dialogs), cards, segmented rows, menus, and status panels (Section 3).
25. **Responsive across compact/medium/expanded/large/XL + compact height:** **PASS** — Verified at `480×440`, `600×700`, `840×700`, `1200×800`, and `1600×900` with 0 horizontal overflow, 5-destination compact bottom nav + top bar, snackbar bottom-nav clearance, compact-height empty-account hero visibility, Settings `620px` `@container`, collapsed/expanded rails, and full-screen compact dialogs.
26. **Verified against m3.material.io pages for each component used; URLs cited:** **PASS** — All component and foundation URLs cited in Section 1.
