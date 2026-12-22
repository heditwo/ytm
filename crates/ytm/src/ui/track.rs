use std::time::Duration;

use rune::tok::{Theme, type_};
use rune::{Color, El, Link, LinkPaint, PointerButton, PointerEvent, SurfaceFit, TextStyle, Tx, col, el, oklch, text};
use ytm_core::{Track, format_duration};

use super::accent;
use crate::app::{HOVER_DELAY, State, TrackOrigin};

pub(super) const ROW_HEIGHT: f32 = 56.0;
const ROW_COVER: f32 = 40.0;

/// A track in a list: cover, title, artists and duration. Its context menu acts on a plain list.
pub(super) fn row(s: &State, t: &Theme, track: &Track, playing: bool) -> El {
    row_with_origin(s, t, track, playing, TrackOrigin::List)
}

/// A track in a list with a context menu that knows where the row lives.
pub(super) fn row_with_origin(s: &State, t: &Theme, track: &Track, playing: bool, origin: TrackOrigin) -> El {
    let title_color = if playing { accent() } else { t.text };
    let id = track.id.clone();
    let right_click_track = track.clone();
    let right_click_origin = origin.clone();
    rune::row()
        .role("button")
        .label(format!("{} by {}", track.title, track.artists))
        .w_full()
        .h(ROW_HEIGHT)
        .px(8.0)
        .gap(12.0)
        .items_center()
        .radius(8.0)
        .hover(t.hover)
        .hover_group()
        .hover_delays(HOVER_DELAY, Duration::ZERO)
        .focusable(true)
        .focus_on_press()
        .on_hover_change(move |s: &mut State, inside, tx| {
            if inside {
                s.hovered(&id);
            }
            tx.live_only();
        })
        .on_secondary_press(move |s: &mut State, press, _: &mut Tx| {
            s.open_track_menu(&right_click_track, right_click_origin.clone(), press);
        })
        .child(cover(s, t, Some(track), ROW_COVER))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(text(track.title.as_str()).font(type_::BODY).color(title_color).truncate())
                .child(credits(t, track, true)),
        )
        .child(text(track.duration.map(format_duration).unwrap_or_default()).font(type_::LABEL).color(t.text_secondary))
        .child(menu_button(t, track, origin))
}

/// The hover-revealed "more" button that opens the track's context menu.
fn menu_button(t: &Theme, track: &Track, origin: TrackOrigin) -> El {
    let menu_track = track.clone();
    rune::row()
        .key("track-menu-button")
        .role("button")
        .label("More actions")
        .size(28.0, 28.0)
        .center()
        .radius(14.0)
        .group_opacity(0.0, 1.0)
        .hover(t.hover)
        .child(text("…").font(type_::BODY).color(t.text_secondary))
        .on_any_press(move |s: &mut State, button: PointerButton, press: PointerEvent, _: &mut Tx| {
            let inside = press.x >= 0.0 && press.y >= 0.0 && press.x <= press.w && press.y <= press.h;
            if button == PointerButton::Primary && inside {
                s.open_track_menu(&menu_track, origin.clone(), press.window());
            }
        })
        .on_press(|_: &mut State, _: &mut Tx| {})
}

/// The artist and album line of a track, with pressable names.
pub(super) fn credits(t: &Theme, track: &Track, include_album: bool) -> El {
    let mut display = track.artists.clone();
    let mut links = Vec::new();
    let mut cursor = 0usize;
    for artist in &track.artist_links {
        let Some(id) = &artist.id else { continue };
        if artist.name.is_empty() {
            continue;
        }
        let Some(offset) = display.get(cursor..).and_then(|rest| rest.find(&artist.name)) else { continue };
        let start = cursor + offset;
        let end = start + artist.name.len();
        links.push((start..end, format!("artist:{id}")));
        cursor = end;
    }
    if include_album && let Some(album) = &track.album {
        if !display.is_empty() {
            display.push_str(" • ");
        }
        let start = display.len();
        display.push_str(album);
        let end = display.len();
        if let Some(id) = &track.album_id {
            links.push((start..end, format!("album:{id}")));
        }
    }
    linked_text(t, display, links, type_::LABEL, t.text_secondary)
}

/// Text with link ids such as `artist:UC...` and `album:MPREb...` that open their page on press.
pub(super) fn linked_text(
    t: &Theme,
    display: String,
    links: Vec<(std::ops::Range<usize>, String)>,
    font: TextStyle,
    color: Color,
) -> El {
    let mut element = text(display).font(font).color(color).truncate();
    let hover = LinkPaint::new().underline(t.text).color(t.text);
    for (range, id) in links {
        element = element.link(Link::new(range, id).hover(hover));
    }
    element.on_link(|s: &mut State, id: &str, _tx: &mut Tx| {
        if let Some(artist) = id.strip_prefix("artist:") {
            s.open_artist(artist);
        } else if let Some(album) = id.strip_prefix("album:") {
            s.open_album(album);
        }
    })
}

/// Album art, or a placeholder square until it loads.
pub(super) fn cover(s: &State, t: &Theme, track: Option<&Track>, size: f32) -> El {
    let (url, seed) = match track {
        Some(track) => (track.cover.as_deref(), track.id.as_str()),
        None => (None, ""),
    };
    cover_url(s, t, url, seed, size)
}

pub(super) fn cover_url(s: &State, t: &Theme, url: Option<&str>, seed: &str, size: f32) -> El {
    let fill = if url.is_none() && !seed.is_empty() { placeholder_color(seed) } else { t.control_off };
    let square = el().size(size, size).radius((size * 0.06).clamp(4.0, 12.0)).fill(fill);
    match s.artwork.get(url) {
        Some(image) => square.pixels_fit(image.pixels(), SurfaceFit::Fill),
        None => square,
    }
}

fn placeholder_color(seed: &str) -> Color {
    let hash = seed
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3));
    let hue = (hash % 360) as f32;
    let lightness = 0.32 + ((hash >> 16) % 12) as f32 * 0.006;
    oklch(lightness, 0.075, hue)
}
