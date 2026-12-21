use std::time::Duration;

use rune::tok::{Theme, type_};
use rune::{Color, El, SurfaceFit, col, el, oklch, text};
use ytm_core::{Track, format_duration};

use super::accent;
use crate::app::{HOVER_DELAY, State};

pub(super) const ROW_HEIGHT: f32 = 56.0;
const ROW_COVER: f32 = 40.0;

/// A track in a list: cover, title, artists and duration.
pub(super) fn row(s: &State, t: &Theme, track: &Track, playing: bool) -> El {
    let title_color = if playing { accent() } else { t.text };
    let id = track.id.clone();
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
        .hover_delays(HOVER_DELAY, Duration::ZERO)
        .on_hover_change(move |s: &mut State, inside, tx| {
            if inside {
                s.hovered(&id);
            }
            tx.live_only();
        })
        .child(cover(s, t, Some(track), ROW_COVER))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(text(track.title.as_str()).font(type_::BODY).color(title_color).truncate())
                .child(text(track.artists.as_str()).font(type_::LABEL).color(t.text_secondary).truncate()),
        )
        .child(text(track.duration.map(format_duration).unwrap_or_default()).font(type_::LABEL).color(t.text_secondary))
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
