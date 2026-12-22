use rune::tok::{Theme, type_};
use rune::{Align, Color, El, SurfaceFit, TextStyle, col, el, oklch, row, text};
use ytm_core::{ArtistSummary, Collection, ShelfItem, Track, format_subscribers};

use super::track;
use crate::app::State;

pub(super) const CARD_WIDTH: f32 = 176.0;
pub(super) const CARD_HEIGHT: f32 = 220.0;
pub(super) const CARD_GAP: f32 = 16.0;
/// Smallest column for the responsive library grid: 3 columns at 1120 px, 5 at 1600 px.
pub(super) const CARD_GRID_MIN_WIDTH: f32 = 150.0;
const CARD_COVER: f32 = 160.0;
const CARD_TITLE: TextStyle = TextStyle::new(13.5, 550.0);

pub(super) fn card(s: &State, t: &Theme, item: &ShelfItem) -> El {
    match item {
        ShelfItem::Collection(collection) => collection_card(s, t, collection),
        ShelfItem::Track(track) => track_card(s, t, track),
    }
}

pub(super) fn collection_card(s: &State, t: &Theme, collection: &Collection) -> El {
    collection_card_with(s, t, collection, false)
}

/// A collection card that stretches to its grid column.
pub(super) fn collection_card_fill(s: &State, t: &Theme, collection: &Collection) -> El {
    collection_card_with(s, t, collection, true)
}

fn collection_card_with(s: &State, t: &Theme, collection: &Collection, fill: bool) -> El {
    let subtitle = text(collection.subtitle.as_str()).font(type_::LABEL).color(t.text_secondary).truncate();
    card_shell(
        s,
        t,
        CardSpec {
            cover: collection.cover.as_deref(),
            seed: &collection.id,
            title: collection.title.as_str(),
            subtitle_text: &collection.subtitle,
            fill,
        },
        subtitle,
    )
}

pub(super) fn track_card(s: &State, t: &Theme, track: &Track) -> El {
    let subtitle = track::credits(t, track, false);
    card_shell(
        s,
        t,
        CardSpec {
            cover: track.cover.as_deref(),
            seed: &track.id,
            title: track.title.as_str(),
            subtitle_text: track.artists.as_str(),
            fill: false,
        },
        subtitle,
    )
}

struct CardSpec<'a> {
    cover: Option<&'a str>,
    seed: &'a str,
    title: &'a str,
    subtitle_text: &'a str,
    fill: bool,
}

fn card_shell(s: &State, t: &Theme, spec: CardSpec<'_>, subtitle: El) -> El {
    let shell = col()
        .px(8.0)
        .py(8.0)
        .gap(8.0)
        .radius(10.0)
        .hover(t.hover)
        .role("button")
        .label(format!("{} by {}", spec.title, spec.subtitle_text));
    let shell = if spec.fill { shell.w_full() } else { shell.w(CARD_WIDTH).h(CARD_HEIGHT) };
    let cover = if spec.fill {
        cover_fill(s, t, spec.cover, spec.seed, false)
    } else {
        track::cover_url(s, t, spec.cover, spec.seed, CARD_COVER)
    };
    shell.child(cover).child(
        col().w_full().gap(2.0).child(text(spec.title).font(CARD_TITLE).color(t.text).truncate()).child(subtitle),
    )
}

pub(super) fn artist_card(s: &State, t: &Theme, artist: &ArtistSummary) -> El {
    artist_card_with(s, t, artist, false)
}

/// An artist card that stretches to its grid column.
pub(super) fn artist_card_fill(s: &State, t: &Theme, artist: &ArtistSummary) -> El {
    artist_card_with(s, t, artist, true)
}

fn artist_card_with(s: &State, t: &Theme, artist: &ArtistSummary, fill: bool) -> El {
    let subtitle = artist.subscribers.map(format_subscribers).unwrap_or_else(|| "Artist".to_owned());
    let shell = col()
        .px(8.0)
        .py(8.0)
        .gap(8.0)
        .radius(10.0)
        .hover(t.hover)
        .role("button")
        .label(format!("{} artist", artist.name));
    let shell = if fill { shell.w_full() } else { shell.w(CARD_WIDTH).h(CARD_HEIGHT) };
    let avatar = if fill {
        cover_fill(s, t, artist.cover.as_deref(), &artist.id, true)
    } else {
        track::cover_url(s, t, artist.cover.as_deref(), &artist.id, CARD_COVER)
            .radius(CARD_COVER / 2.0)
            .clip_rounded(CARD_COVER / 2.0)
    };
    shell.child(row().w_full().center().child(avatar)).child(
        col()
            .w_full()
            .items_center()
            .gap(2.0)
            .child(text(artist.name.as_str()).font(CARD_TITLE).color(t.text).align(Align::Center).truncate())
            .child(text(subtitle).font(type_::LABEL).color(t.text_secondary).align(Align::Center).truncate()),
    )
}

fn cover_fill(s: &State, t: &Theme, url: Option<&str>, seed: &str, round: bool) -> El {
    let fill = if url.is_none() && !seed.is_empty() { placeholder_color(seed) } else { t.control_off };
    let radius = if round { 999.0 } else { 10.0 };
    let cover = el().w_full().aspect_ratio(1.0).radius(radius).clip_rounded(radius).fill(fill);
    match s.artwork.get(url) {
        Some(image) => cover.pixels_fit(image.pixels(), SurfaceFit::Fill),
        None => cover,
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

/// A horizontally scrolling row of cards. `build` gets the item index in the current state.
pub(super) fn strip(key: String, count: usize, build: impl Fn(&State, usize) -> El + 'static) -> El {
    let key_closure = key.clone();
    let cols = row().key(format!("{key}-cols")).h_full().gap(CARD_GAP).virtual_cols(
        count,
        CARD_WIDTH,
        move |_: &State, column| format!("{key_closure}/{column}").into(),
        move |s: &State, column| build(s, column),
    );
    row().key(key).w_full().h(CARD_HEIGHT).scroll_x().scroll_x_wheel(true).scroll_edge_fade(24.0).child(cols)
}
