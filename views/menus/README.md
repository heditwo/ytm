# ytm.views.menus

Overlay components and update banner for the Blood rewrite of ytm. One package namespace, prefixed types per overlay.

## Track context menu
- State `TrackMenuState`, messages `TrackMenuMsg`, intents `TrackMenuIntent`.
- `track_menu_view(s, mut v, viewport_w, viewport_h)` renders the full-viewport overlay (transparent modal backdrop, panel, optional playlist submenu) with `Style.overlay` layers.
- `track_menu_update(mut s, move m)` handles Up/Down/Left/Right/Enter/Escape, mouse hover, row/backdrop activation and returns the app intent.
- Rows match the Rust menu: Play next, Add to queue, Start radio, Like/Unlike, Dislike/Remove dislike, Add to playlist submenu (saved playlists + New playlist), Download/Remove download/Cancel download/Retry download, Remove from queue or Remove from playlist (owned playlist), Go to artist, Go to album, Copy link.
- Geometry: `place_menu(anchor_x, anchor_y, menu_w, menu_h, vw, vh, margin)`, `place_submenu(...)`.
- Fixtures: `track_menu_fixture()`, `track_menu_submenu_fixture()`.

## Search suggestions dropdown
- State `SuggestionsState`, messages `SuggestionsMsg`, intents `SuggestionsIntent`.
- `suggestions_view(s, mut v, viewport_w, viewport_h)` renders only the dropdown (560 pt max width, card surface, search icon rows); the app draws the header search field and passes its anchor rect via State fields.
- `suggestions_update(mut s, move m)`: Changed -> QueryChanged, Down/Up wrapping selection (skips nothing, rows are all selectable), Accept -> AcceptSuggestion when selected else Submit, Select(index) -> AcceptSuggestion, Submit -> Submit, Close/Escape. Loaded/Focused control open state.
- `place_dropdown(anchor_x, anchor_y, anchor_w, anchor_h, row_count, vw, vh, margin)`, `suggestions_height(count)`.
- Fixture: `suggestions_fixture()` (Rust search scene query "daft punk", 5 suggestions, index 1).

## Seek-bar hover tooltip
- State `SeekHoverState`, messages `SeekHoverMsg`, intent `SeekHoverIntent`.
- `seek_hover_view<Msg>(s, mut v)` draws the 440x50 progress block: elapsed (52) + gap 10 + 316 pt bar + gap 10 + total (52), with 20 pt tooltip 21 pt above the 22 pt seek element (matches rust player_bar). Wrap in a bottom-aligned row; the view is generic over Msg and needs no events.
- `seek_hover_update` handles Hover {x,width}, Leave, Seek {fraction}, Drag, Tick.
- Math: `hover_fraction(x, width)`, `hover_geometry(duration, fraction)` -> seconds + m:ss label, `tooltip_left(fraction, bar_w)` = fraction*bar_w - 24, `knob_left(fraction, bar_w)` = fraction*bar_w - 6.
- Fixture: `seek_hover_fixture()` (1:29 / 3:44, hover at 2:35).

## Update banner
- `UpdateStatus`, `UpdateBannerState`, `UpdateBannerMsg`, `UpdateBannerIntent`.
- `update_banner_view(s, mut v)` / `update_banner_render<Msg>(s, mut v, activate_msg)` draw the header trailing pill (h 26, radius 13, px 10):
  - Available/NotifyOnly: "Update available · v<version>" on dark blue with accent text and blue border; click -> Install / OpenReleaseNotes.
  - Downloading: "Downloading <pct>%" on darker blue with accent text, non-interactive.
  - Ready: "Restart to update" on accent fill with bg text; click -> Restart.
  - Idle/Checking/Error draw nothing.
- `update_banner_update(mut s, Activate)` returns Install/Restart/OpenReleaseNotes. Fixtures: available/downloading/ready/notify.

## Dev entry
`blood build --dev -o /tmp/menus-snap views/menus`, then:
- `/tmp/menus-snap --snap out.png --scene track-menu|track-menu-submenu|suggestions|seek-hover|update-available|update-downloading|update-ready|update-notify`
- `/tmp/menus-snap --bench` prints update/placement timings, heap allocation counts and warm headless frame times.

## Integration notes
- View/update signatures for overlays take explicit viewport dimensions or anchor rect because pkg/ui has no view-level anchored-popup placement.
- Screen snapshots in `blood/docs/`: blood-menu.png, blood-suggestions.png, blood-seek-hover.png, blood-update-{available,downloading,ready,notify}.png.
- pkg/ui overlay/popup limits observed: no point/rect anchoring on View (manual placement below); `ui.kit.popover` outside-dismiss paints a dark scrim (no transparent click-outside); `ui.kit.menu_with` has flat entries only (no submenus); no public linear-RGB color mix helper (palette colors use linear RGB, `Color.mix_srgb` is encoded).
