use rune::tok::{Theme, type_};
use rune::{Color, El, GrowthSpec, Icon, ScrollSpec, TextStyle, col, el, icon, row, text};
use ytm_core::{AlbumPage, ArtistPage, format_subscribers};

use super::{SHELF_TITLE, card, icons, theme, track};
use crate::app::State;

const ARTIST_COVER: f32 = 176.0;
const ALBUM_COVER: f32 = 172.0;
const DISPLAY: TextStyle = TextStyle::new(34.0, 700.0);

pub(super) fn artist_page(s: &State, t: &Theme, id: &str) -> El {
    let Some(page) = s.artist.artist(id) else {
        let hint = if s.artist.artist_failed(id) { "Could not load this artist" } else { "Loading artist…" };
        return placeholder(t, "artist-page", hint);
    };
    let content = col()
        .key("artist-content")
        .w_full()
        .pb(32.0)
        .gap(24.0)
        .child(artist_header(s, t, id, page))
        .child(top_songs(s, t, id, page));
    let content = content
        .children(album_shelf(t, id, page, "artist-albums", "Albums", &page.albums, false))
        .children(album_shelf(t, id, page, "artist-singles", "Singles", &page.singles, false))
        .children(videos_shelf(t, id, page))
        .children(featured_shelf(t, id, page))
        .children(similar_shelf(t, id, page));
    col().key("artist-page").w_full().grow(1.0).min_h(0.0).child(
        col().key("artist-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(content),
    )
}

fn artist_header(s: &State, t: &Theme, id: &str, page: &ArtistPage) -> El {
    let avatar = track::cover_url(s, t, page.cover.as_deref(), &page.id, ARTIST_COVER)
        .radius(ARTIST_COVER / 2.0)
        .clip_rounded(ARTIST_COVER / 2.0);
    let mut info = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .child(text("Artist").font(type_::SECTION).color(t.text_secondary))
        .child(text(page.name.as_str()).font(DISPLAY).color(t.text).wrap());
    if let Some(subscribers) = page.subscribers {
        info = info.child(text(format_subscribers(subscribers)).font(type_::BODY).color(t.text_secondary));
    }
    if let Some(description) = &page.description
        && !description.trim().is_empty()
    {
        info = info.child(text(description.as_str()).font(type_::LABEL).color(t.text_secondary).wrap().max_lines(2));
    }
    if !page.tracks.is_empty() {
        let play_id = id.to_owned();
        let shuffle_id = id.to_owned();
        let play = action_button(t, "artist-play", "Play", &icons::PLAY, true)
            .on_press(move |s: &mut State| s.play_artist_top(&play_id, 0));
        let shuffle = action_button(t, "artist-shuffle", "Shuffle", &icons::SHUFFLE, false)
            .on_press(move |s: &mut State| s.shuffle_artist_top(&shuffle_id));
        info = info.child(row().key("artist-actions").gap(10.0).pt(4.0).child(play).child(shuffle));
    }
    row().key("artist-header").w_full().px(24.0).pt(20.0).pb(18.0).gap(24.0).items_center().child(avatar).child(info)
}

fn top_songs(s: &State, t: &Theme, id: &str, page: &ArtistPage) -> El {
    if page.tracks.is_empty() {
        return el();
    }
    let mut rows = col().key("artist-tracks").w_full().px(16.0).gap(2.0);
    for (index, item) in page.tracks.iter().take(5).enumerate() {
        let playing = s.playback.now_playing().is_some_and(|playing| playing.id == item.id);
        let play_id = id.to_owned();
        rows = rows.child(
            track::row(s, t, item, playing)
                .key(format!("artist-top/{index}"))
                .on_press(move |s: &mut State| s.play_artist_top(&play_id, index)),
        );
    }
    section(t, "artist-top-songs", "Top songs", rows)
}

fn album_shelf(
    t: &Theme,
    id: &str,
    _page: &ArtistPage,
    key: &str,
    title: &str,
    collections: &[ytm_core::Collection],
    _singles: bool,
) -> Option<El> {
    if collections.is_empty() {
        return None;
    }
    let state_id = id.to_owned();
    let key_owned = key.to_owned();
    let index_key = format!("{key}/{id}");
    let strip = card::strip(index_key, collections.len(), move |s: &State, index| {
        let Some(page) = s.artist.artist(&state_id) else { return el() };
        let Some(album) = collections_get(page, &key_owned, index) else { return el() };
        let album_id = album.id.clone();
        card::collection_card(s, &theme(), album).on_press(move |s: &mut State| {
            s.open_album(&album_id);
        })
    });
    Some(section(t, key, title, strip))
}

fn collections_get<'a>(page: &'a ArtistPage, key: &str, index: usize) -> Option<&'a ytm_core::Collection> {
    if key == "artist-singles" { page.singles.get(index) } else { page.albums.get(index) }
}

fn videos_shelf(t: &Theme, id: &str, page: &ArtistPage) -> Option<El> {
    if page.videos.is_empty() {
        return None;
    }
    let state_id = id.to_owned();
    let strip = card::strip(format!("artist-videos/{id}"), page.videos.len(), move |s: &State, index| {
        let Some(page) = s.artist.artist(&state_id) else { return el() };
        let Some(item) = page.videos.get(index) else { return el() };
        let track = item.clone();
        card::track_card(s, &theme(), item).on_press(move |s: &mut State| s.play_track(track.clone()))
    });
    Some(section(t, "artist-videos", "Videos", strip))
}

fn featured_shelf(t: &Theme, id: &str, page: &ArtistPage) -> Option<El> {
    if page.featured.is_empty() {
        return None;
    }
    let state_id = id.to_owned();
    let strip = card::strip(format!("artist-featured/{id}"), page.featured.len(), move |s: &State, index| {
        let Some(page) = s.artist.artist(&state_id) else { return el() };
        let Some(collection) = page.featured.get(index) else { return el() };
        let collection = collection.clone();
        card::collection_card(s, &theme(), &collection)
            .on_press(move |s: &mut State| s.open_collection(collection.clone()))
    });
    Some(section(t, "artist-featured", "Featured on", strip))
}

fn similar_shelf(t: &Theme, id: &str, page: &ArtistPage) -> Option<El> {
    if page.similar.is_empty() {
        return None;
    }
    let state_id = id.to_owned();
    let strip = card::strip(format!("artist-similar/{id}"), page.similar.len(), move |s: &State, index| {
        let Some(page) = s.artist.artist(&state_id) else { return el() };
        let Some(artist) = page.similar.get(index) else { return el() };
        let artist_id = artist.id.clone();
        card::artist_card(s, &theme(), artist).on_press(move |s: &mut State| {
            s.open_artist(&artist_id);
        })
    });
    Some(section(t, "artist-similar", "Fans also like", strip))
}

fn section(t: &Theme, key: &str, title: &str, body: El) -> El {
    col().key(key).w_full().px(24.0).gap(10.0).child(text(title).font(SHELF_TITLE).color(t.text).truncate()).child(body)
}

pub(super) fn album_page(s: &State, t: &Theme, id: &str) -> El {
    let Some(page) = s.artist.album(id) else {
        let hint = if s.artist.album_failed(id) { "Could not load this album" } else { "Loading album…" };
        return placeholder(t, "album-page", hint);
    };
    let list = if page.tracks.is_empty() {
        col()
            .key("album-empty")
            .w_full()
            .grow(1.0)
            .center()
            .child(text("No tracks in this album").font(type_::BODY).color(t.text_secondary))
    } else {
        album_track_list(id, page.tracks.len())
    };
    col().key("album-page").w_full().grow(1.0).min_h(0.0).child(album_header(s, t, id, page)).child(list)
}

fn album_header(s: &State, t: &Theme, id: &str, page: &AlbumPage) -> El {
    let mut display = String::new();
    let mut links = Vec::new();
    for artist in &page.artists {
        if !display.is_empty() {
            display.push_str(", ");
        }
        let start = display.len();
        display.push_str(&artist.name);
        let end = display.len();
        if let Some(artist_id) = &artist.id {
            links.push((start..end, format!("artist:{artist_id}")));
        }
    }
    let has_artists = !display.is_empty();
    let artists_el = if has_artists {
        let mut el = track::linked_text(t, display, links, type_::BODY, t.text_secondary);
        el = el.key("album-artists");
        el
    } else {
        el()
    };
    let mut meta_parts = Vec::new();
    if let Some(year) = page.year {
        meta_parts.push(year.to_string());
    }
    meta_parts.push(if page.track_count == 1 { "1 song".to_owned() } else { format!("{} songs", page.track_count) });
    let meta = meta_parts.join(" • ");
    let mut info = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .child(text("Album").font(type_::SECTION).color(t.text_secondary))
        .child(text(page.title.as_str()).font(DISPLAY).color(t.text).wrap());
    if has_artists {
        info = info.child(artists_el);
    }
    info = info.child(text(meta).font(type_::LABEL).color(t.text_secondary).truncate());
    if !page.tracks.is_empty() {
        let play_id = id.to_owned();
        let shuffle_id = id.to_owned();
        let play = action_button(t, "album-play", "Play", &icons::PLAY, true)
            .on_press(move |s: &mut State| s.play_album(&play_id, 0));
        let shuffle = action_button(t, "album-shuffle", "Shuffle", &icons::SHUFFLE, false)
            .on_press(move |s: &mut State| s.shuffle_album(&shuffle_id));
        info = info.child(row().key("album-actions").gap(10.0).pt(4.0).child(play).child(shuffle));
    }
    row()
        .key("album-header")
        .w_full()
        .px(24.0)
        .pt(18.0)
        .pb(16.0)
        .gap(20.0)
        .items_center()
        .child(track::cover_url(s, t, page.cover.as_deref(), &page.id, ALBUM_COVER))
        .child(info)
}

fn album_track_list(id: &str, count: usize) -> El {
    let key_id = id.to_owned();
    let build_id = id.to_owned();
    let visible_id = id.to_owned();
    let rows = col()
        .key("album-list")
        .w_full()
        .px(16.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            track::ROW_HEIGHT,
            move |s: &State, index| {
                let track_id = s
                    .artist
                    .album(&key_id)
                    .and_then(|page| page.tracks.get(index))
                    .map_or("", |track| track.id.as_str());
                format!("album/{key_id}/{index}/{track_id}").into()
            },
            move |s: &State, index| {
                let Some(page) = s.artist.album(&build_id) else { return el() };
                let Some(item) = page.tracks.get(index) else { return el() };
                let playing = s.playback.now_playing().is_some_and(|playing| playing.id == item.id);
                let play_id = build_id.clone();
                track::row(s, &theme(), item, playing).on_press(move |s: &mut State| s.play_album(&play_id, index))
            },
        )
        .on_visible_rows(move |s: &mut State, rows| {
            s.album_rows_visible(&visible_id, rows);
            false
        });
    col().key("album-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)
}

fn action_button(t: &Theme, key: &'static str, label: &'static str, glyph: &'static Icon, primary: bool) -> El {
    let (fill, ink, border) =
        if primary { (t.text, t.bg, t.text) } else { (Color::TRANSPARENT, t.text, t.card_border) };
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(36.0)
        .px(18.0)
        .gap(8.0)
        .items_center()
        .radius(18.0)
        .fill(fill)
        .border(1.0, border)
        .hover(if primary { t.text } else { t.hover })
        .child(icon(glyph, 15.0).color(ink))
        .child(text(label).font(type_::LABEL).color(ink))
}

fn placeholder(t: &Theme, key: &'static str, hint: &'static str) -> El {
    col().key(key).w_full().grow(1.0).center().child(text(hint).font(type_::BODY).color(t.text_secondary))
}
