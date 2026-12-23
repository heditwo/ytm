use rune::tok::{Theme, type_};
use rune::{ChromeInsets, Color, El, Key, TextStyle, el, icon, row, text, text_input};

use super::{accent, danger, icons};
use crate::app::{Page, State, UpdateState};

/// Search field key, for keyboard focus.
pub(crate) const SEARCH_KEY: &str = "search";

/// Titlebar band height, shared with the window's caption controls.
pub(crate) const HEIGHT: f32 = 52.0;

const BRAND: TextStyle = TextStyle::new(15.5, 650.0);
/// Aligns the brand with the sidebar icon column.
const SIDE_PAD: f32 = 30.0;
const CHROME_GAP: f32 = 12.0;
const SEARCH_MAX: f32 = 500.0;

pub(super) fn header(s: &State, t: &Theme, insets: ChromeInsets, titlebar_inset: f32, focused: bool) -> El {
    let leading = insets.leading.max(titlebar_inset).max(0.0);
    let trailing = insets.trailing.max(0.0);
    let left = (leading + CHROME_GAP).max(SIDE_PAD);
    let right = (trailing + CHROME_GAP).max(16.0);
    let center = row()
        .key("header-center")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .items_center()
        .justify_center()
        .child(search_box(s, t));
    let bar = row()
        .key("header")
        .w_full()
        .h(HEIGHT)
        .pl(left)
        .pr(right)
        .gap(12.0)
        .items_center()
        .fill(t.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.separator)
        .window_drag()
        .child(brand(t, focused))
        .child(back_button(s, t))
        .child(center);
    let mut trailing = row().key("header-trailing").gap(10.0).items_center().shrink();
    if has_status(s) {
        trailing = trailing.child(status(s, t));
    }
    if let Some(pill) = update_pill(s, t) {
        trailing = trailing.child(pill);
    }
    if s.sleep.timer.is_active() {
        trailing = trailing.child(sleep_status(s, t));
    }
    bar.child(trailing.child(settings_button(s, t)).child(account_button(s, t)))
}

fn has_status(s: &State) -> bool {
    s.error.is_some()
        || !s.is_ready()
        || s.browse.searching
        || s.account.signing_in
        || s.offline
        || s.playback.is_retrying()
}

fn update_pill(s: &State, t: &Theme) -> Option<El> {
    let pill = |label: String, ink: Color, fill: Color, border: Option<Color>| {
        let mut pill =
            row().key("update-pill").h(26.0).px(10.0).items_center().radius(13.0).fill(fill).shrink().min_w(0.0).child(
                text(label.clone())
                    .key("update-pill-label")
                    .font(type_::LABEL)
                    .color(ink)
                    .shrink()
                    .min_w(0.0)
                    .truncate(),
            );
        if let Some(border) = border {
            pill = pill.border(1.0, border);
        }
        pill.label(label)
    };
    match &s.updates.machine.state {
        UpdateState::Ready(_) => {
            let label = "Restart to update".to_owned();
            Some(
                pill(label, t.bg, accent(), None)
                    .role("button")
                    .hover(accent().mix(t.bg, 0.14))
                    .on_press(|s: &mut State| s.restart_for_update()),
            )
        }
        UpdateState::Available(release) => {
            let label = format!("Update available · {}", release.display_version());
            Some(
                pill(label, accent(), accent().mix(t.bg, 0.86), Some(accent().mix(t.bg, 0.55)))
                    .role("button")
                    .hover(accent().mix(t.bg, 0.78))
                    .on_press(|s: &mut State| s.install_update()),
            )
        }
        UpdateState::NotifyOnly(release) => {
            let label = format!("Update available · {}", release.display_version());
            Some(
                pill(label, accent(), accent().mix(t.bg, 0.86), Some(accent().mix(t.bg, 0.55)))
                    .hover(accent().mix(t.bg, 0.78))
                    .href(release.notes_url.clone()),
            )
        }
        UpdateState::Downloading { pct } => {
            let label = format!("Downloading {pct}%");
            Some(pill(label, accent(), accent().mix(t.bg, 0.9), None).role("status"))
        }
        _ => None,
    }
}

fn brand(t: &Theme, focused: bool) -> El {
    let ink = if focused { t.text } else { t.text.mix(t.bg, 0.45) };
    let logo = el()
        .key("brand-logo")
        .size(24.0, 24.0)
        .radius(7.0)
        .linear_gradient(
            135f32.to_radians(),
            [(0.0, Color::srgb(0xFF3D5E)), (0.55, Color::srgb(0xD0186E)), (1.0, Color::srgb(0x6A1BD6))],
        )
        .center()
        .opacity(if focused { 1.0 } else { 0.72 })
        .child(icon(&icons::PLAY, 22.0).color(Color::WHITE));
    row()
        .key("brand")
        .gap(8.0)
        .items_center()
        .child(logo)
        .child(text("YouTube Music").key("brand-wordmark").font(BRAND).color(ink).truncate())
}

fn sleep_status(s: &State, t: &Theme) -> El {
    text(s.sleep.status.get().to_string())
        .key("sleep-status")
        .font(type_::LABEL)
        .color(t.text_secondary)
        .live_text(&s.sleep.status)
        .role("button")
        .no_window_drag()
        .on_press(|s: &mut State| s.navigate(Page::Settings))
}

fn settings_button(s: &State, t: &Theme) -> El {
    let active = !s.browse.has_query() && s.nav.page.same(&Page::Settings);
    let ink = if active { t.text } else { t.text_secondary };
    row()
        .key("open-settings")
        .role("button")
        .label("Settings")
        .size(32.0, 32.0)
        .center()
        .radius(16.0)
        .fill(if active { t.control_off } else { t.card })
        .border(1.0, if active { t.control_off } else { t.card_border })
        .hover(t.hover)
        .on_press(|s: &mut State| s.navigate(Page::Settings))
        .child(icon(&icons::SETTINGS, 17.0).color(ink))
}

fn back_button(s: &State, t: &Theme) -> El {
    let enabled = s.can_go_back();
    let button = row()
        .key("back")
        .role("button")
        .label("Back")
        .size(32.0, 32.0)
        .center()
        .radius(16.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(icon(&icons::BACK, 18.0).color(if enabled { t.text } else { t.text_secondary }));
    if enabled {
        button.hover(t.hover).on_press(|s: &mut State| {
            s.go_back();
        })
    } else {
        button
    }
}

fn search_box(s: &State, t: &Theme) -> El {
    let field = text_input(&s.browse.query, type_::BODY)
        .key(SEARCH_KEY)
        .label("Search")
        .placeholder("Search", t.text_secondary)
        .color(t.text)
        .grow(1.0)
        .shrink()
        .on_edit(|s: &mut State| &mut s.browse.query)
        .on_input_key(|s: &mut State, ev: &rune::KeyEvent, _| match ev.key {
            Key::Down if s.search.suggestions_open => s.move_suggestion(1),
            Key::Up if s.search.suggestions_open => s.move_suggestion(-1),
            Key::Enter if s.search.suggestion_index.is_some() => {
                s.accept_suggestion();
                true
            }
            Key::Escape if s.search.suggestions_open => {
                s.close_suggestions();
                true
            }
            _ => false,
        })
        .on_submit(|s: &mut State, _| s.close_suggestions())
        .on_input_change(|s: &mut State, _| s.query_changed());
    let search = row()
        .key("search-box")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .max_w(SEARCH_MAX)
        .h(36.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .radius(18.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .no_window_drag()
        .child(icon(&icons::SEARCH, 16.0).color(t.text_secondary))
        .child(field);
    if s.browse.has_query() {
        search.child(
            el().key("clear-search")
                .role("button")
                .label("Clear")
                .size(24.0, 24.0)
                .radius(12.0)
                .center()
                .hover(t.hover)
                .on_press(|s: &mut State| s.clear_search())
                .child(icon(&icons::CLOSE, 14.0).color(t.text_secondary)),
        )
    } else {
        search
    }
}

fn status(s: &State, t: &Theme) -> El {
    let (label, color) =
        match (&s.error, s.is_ready(), s.browse.searching, s.account.signing_in, s.playback.is_retrying()) {
            (Some(err), ..) => (err.as_str(), danger()),
            (None, false, ..) => ("Starting…", t.text_secondary),
            (None, true, _, true, _) => ("Finish sign-in in the Google window", t.text_secondary),
            (None, true, true, false, _) => ("Searching…", t.text_secondary),
            (None, true, false, false, true) => ("Reconnecting…", t.text_secondary),
            (None, true, false, false, false) => ("", t.text_secondary),
        };
    let mut content = row()
        .key("header-status")
        .gap(8.0)
        .items_center()
        .shrink()
        .min_w(0.0)
        .child(text(label).key("status").font(type_::LABEL).color(color).shrink().truncate());
    if s.offline {
        content = content.child(
            row()
                .key("offline-badge")
                .role("status")
                .label("Offline")
                .h(22.0)
                .px(8.0)
                .gap(5.0)
                .items_center()
                .radius(11.0)
                .fill(t.control_off)
                .border(1.0, t.card_border)
                .child(el().size(6.0, 6.0).radius(3.0).fill(danger()))
                .child(text("Offline").font(type_::LABEL).color(t.text)),
        );
    }
    content
}

fn account_button(s: &State, t: &Theme) -> El {
    let (key, label, primary) = match (s.account.signed_in, s.account.signing_in) {
        (true, _) => ("sign-out", "Sign out", false),
        (false, true) => ("signing-in", "Signing in…", false),
        (false, false) => ("sign-in", "Sign in", true),
    };
    let button = row()
        .key(key)
        .role("button")
        .label(label)
        .h(32.0)
        .px(16.0)
        .items_center()
        .radius(16.0)
        .fill(if primary { t.text } else { Color::TRANSPARENT })
        .border(1.0, if primary { Color::TRANSPARENT } else { t.card_border })
        .hover(if primary { t.text } else { t.hover })
        .child(text(label).font(type_::LABEL).color(if primary { t.bg } else { t.text }));
    match (s.is_ready(), s.account.signed_in, s.account.signing_in) {
        (false, ..) | (_, false, true) => button,
        (true, true, _) => button.on_press(|s: &mut State| s.sign_out()),
        (true, false, false) => button.on_press(|s: &mut State| s.sign_in()),
    }
}
