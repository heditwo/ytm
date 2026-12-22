use rune::tok::{Theme, type_};
use rune::{Align, Color, El, GrowthSpec, ScrollSpec, Side, TextStyle, col, el, icon, row, text};
use ytm_core::{SearchFilter, SearchResults, TopResult, format_subscribers};

use super::{SHELF_TITLE, card, icons, theme, track};
use crate::app::State;

const HERO_TITLE: TextStyle = TextStyle::new(22.0, 700.0);
const HERO_COVER: f32 = 128.0;

pub(super) fn page(s: &State, t: &Theme) -> El {
    let query = s.browse.query.text.trim();
    let results = &s.search.results;
    let stale = s.search.active_query != query;
    let body = if results.is_empty() {
        let hint =
            if s.search.loading || stale { "Searching…".to_owned() } else { format!("No results for “{query}”") };
        col()
            .key("search-empty")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .child(text(hint).font(type_::BODY).color(t.text_secondary))
    } else {
        match s.search.filter {
            SearchFilter::Top => top_results(s, t, results),
            SearchFilter::Songs | SearchFilter::Videos => track_results(s),
            SearchFilter::Albums => card_results(s, results.albums.len(), "search-albums", move |s, i| {
                let album = &s.search.results.albums[i];
                let id = album.id.clone();
                card::collection_card(s, &theme(), album).on_press(move |s: &mut State| {
                    s.open_album(&id);
                })
            }),
            SearchFilter::Artists => card_results(s, results.artists.len(), "search-artists", move |s, i| {
                let artist = &s.search.results.artists[i];
                let id = artist.id.clone();
                card::artist_card(s, &theme(), artist).on_press(move |s: &mut State| {
                    s.open_artist(&id);
                })
            }),
            SearchFilter::CommunityPlaylists => {
                card_results(s, results.playlists.len(), "search-playlists", move |s, i| {
                    let playlist = s.search.results.playlists[i].clone();
                    card::collection_card(s, &theme(), &playlist).on_press(move |s: &mut State| {
                        s.open_collection(playlist.clone());
                    })
                })
            }
        }
    };
    col().key("search-page").w_full().grow(1.0).min_h(0.0).child(filter_bar(s, t)).child(body)
}

fn filter_bar(s: &State, t: &Theme) -> El {
    let mut chips = row().key("search-filter-chips").px(24.0).pt(8.0).pb(10.0).gap(8.0).items_center();
    for filter in SearchFilter::ALL {
        let active = s.search.filter == filter;
        let chip = row()
            .key(format!("search-filter-{}", filter_key(filter)))
            .role("button")
            .label(filter.label())
            .h(32.0)
            .px(14.0)
            .items_center()
            .radius(16.0)
            .fill(if active { t.text } else { t.card })
            .border(1.0, if active { t.text } else { t.card_border })
            .hover(if active { t.text } else { t.hover })
            .on_press(move |s: &mut State| s.set_search_filter(filter))
            .child(text(filter.label()).font(type_::LABEL).color(if active { t.bg } else { t.text }));
        chips = chips.child(chip);
    }
    // Narrow windows scroll the chips sideways instead of running them under the queue panel.
    row().key("search-filters").w_full().min_w(0.0).shrink().scroll_x().child(chips)
}

fn filter_key(filter: SearchFilter) -> &'static str {
    match filter {
        SearchFilter::Top => "top",
        SearchFilter::Songs => "songs",
        SearchFilter::Videos => "videos",
        SearchFilter::Albums => "albums",
        SearchFilter::Artists => "artists",
        SearchFilter::CommunityPlaylists => "playlists",
    }
}

fn top_results(s: &State, t: &Theme, results: &SearchResults) -> El {
    let mut content = col().key("top-results").w_full().px(24.0).pt(6.0).pb(32.0).gap(26.0);
    if let Some(corrected) = &results.corrected_query
        && !corrected.eq_ignore_ascii_case(&results.query)
    {
        let corrected_text = corrected.clone();
        content = content.child(
            row()
                .key("search-corrected")
                .gap(6.0)
                .items_center()
                .role("button")
                .label(format!("Showing results for {corrected}"))
                .hover(t.hover)
                .radius(8.0)
                .on_press(move |s: &mut State| s.set_search_text(corrected_text.clone()))
                .child(text("Showing results for").font(type_::LABEL).color(t.text_secondary))
                .child(text(corrected.as_str()).font(type_::LABEL).color(t.text).truncate()),
        );
    }
    if let Some(top) = &results.top_result {
        let mut section = col().key("top-result-section").w_full().gap(10.0).child(section_title(t, "Top result"));
        section = section.child(hero_card(s, t, top));
        content = content.child(section);
    }
    if !results.songs.is_empty() {
        let mut rows = col().key("top-songs").w_full().gap(2.0);
        for (index, item) in results.songs.iter().take(5).enumerate() {
            let playing = s.playback.now_playing().is_some_and(|playing| playing.id == item.id);
            let play = item.clone();
            rows = rows.child(
                track::row(s, t, item, playing)
                    .key(format!("top-song/{index}"))
                    .on_press(move |s: &mut State| s.play_track(play.clone())),
            );
        }
        content = content.child(section(t, "top-songs-section", "Songs", rows));
    }
    if !results.albums.is_empty() {
        let strip = card::strip("search-top-albums".to_owned(), results.albums.len(), move |s, index| {
            let album = &s.search.results.albums[index];
            let id = album.id.clone();
            card::collection_card(s, &theme(), album).on_press(move |s: &mut State| {
                s.open_album(&id);
            })
        });
        content = content.child(section(t, "top-albums-section", "Albums", strip));
    }
    if !results.artists.is_empty() {
        let strip = card::strip("search-top-artists".to_owned(), results.artists.len(), move |s, index| {
            let artist = &s.search.results.artists[index];
            let id = artist.id.clone();
            card::artist_card(s, &theme(), artist).on_press(move |s: &mut State| {
                s.open_artist(&id);
            })
        });
        content = content.child(section(t, "top-artists-section", "Artists", strip));
    }
    if !results.playlists.is_empty() {
        let strip = card::strip("search-top-playlists".to_owned(), results.playlists.len(), move |s, index| {
            let playlist = s.search.results.playlists[index].clone();
            card::collection_card(s, &theme(), &playlist).on_press(move |s: &mut State| {
                s.open_collection(playlist.clone());
            })
        });
        content = content.child(section(t, "top-playlists-section", "Community playlists", strip));
    }
    col().key("search-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(content)
}

fn hero_card(s: &State, t: &Theme, top: &TopResult) -> El {
    let (kind, title, cover, seed, is_artist) = match top {
        TopResult::Track(track) => ("Song", track.title.clone(), track.cover.clone(), track.id.clone(), false),
        TopResult::Album(collection) => {
            ("Album", collection.title.clone(), collection.cover.clone(), collection.id.clone(), false)
        }
        TopResult::Artist(artist) => ("Artist", artist.name.clone(), artist.cover.clone(), artist.id.clone(), true),
        TopResult::Playlist(collection) => {
            ("Playlist", collection.title.clone(), collection.cover.clone(), collection.id.clone(), false)
        }
    };
    let mut art = track::cover_url(s, t, cover.as_deref(), &seed, HERO_COVER);
    if is_artist {
        art = art.radius(HERO_COVER / 2.0).clip_rounded(HERO_COVER / 2.0);
    }
    let subtitle = match top {
        TopResult::Track(track) => track::credits(t, track, true),
        TopResult::Album(collection) | TopResult::Playlist(collection) => {
            text(collection.subtitle.as_str()).font(type_::BODY).color(t.text_secondary).truncate()
        }
        TopResult::Artist(artist) => {
            let label = artist.subscribers.map(format_subscribers).unwrap_or_else(|| "Artist".to_owned());
            text(label).font(type_::BODY).color(t.text_secondary).truncate()
        }
    };
    let card_el = row()
        .key("top-result-card")
        .w_full()
        .max_w(540.0)
        .px(16.0)
        .py(16.0)
        .gap(18.0)
        .items_center()
        .radius(14.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .hover(t.hover)
        .role("button")
        .label(format!("{title} {}", kind.to_lowercase()))
        .child(art)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(6.0)
                .child(text(kind).font(type_::SECTION).color(t.text_secondary))
                .child(text(title).font(HERO_TITLE).color(t.text).wrap())
                .child(subtitle),
        );
    match top {
        TopResult::Track(track) => {
            let track = track.clone();
            card_el.on_press(move |s: &mut State| s.play_track(track.clone()))
        }
        TopResult::Album(collection) => {
            let id = collection.id.clone();
            card_el.on_press(move |s: &mut State| {
                s.open_album(&id);
            })
        }
        TopResult::Artist(artist) => {
            let id = artist.id.clone();
            card_el.on_press(move |s: &mut State| {
                s.open_artist(&id);
            })
        }
        TopResult::Playlist(collection) => {
            let collection = collection.clone();
            card_el.on_press(move |s: &mut State| s.open_collection(collection.clone()))
        }
    }
}

fn card_results(s: &State, count: usize, key: &'static str, build: impl Fn(&State, usize) -> El + 'static) -> El {
    let mut wrap = row().key(key).w_full().gap(card::CARD_GAP).flex_wrap();
    for index in 0..count {
        wrap = wrap.child(build(s, index));
    }
    col()
        .key(format!("{key}-scroll"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w_full().px(24.0).pt(6.0).pb(32.0).child(wrap))
}

fn track_results(s: &State) -> El {
    let count = s.search.visible_tracks().len();
    let rows = col()
        .key("search-track-list")
        .w_full()
        .px(16.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            track::ROW_HEIGHT,
            |s: &State, index| {
                let id = s.search.visible_tracks().get(index).map_or("", |track| track.id.as_str());
                format!("search/{index}/{id}").into()
            },
            |s: &State, index| {
                let Some(item) = s.search.visible_tracks().get(index) else { return el() };
                let playing = s.playback.now_playing().is_some_and(|playing| playing.id == item.id);
                let play = item.clone();
                track::row(s, &theme(), item, playing).on_press(move |s: &mut State| s.play_track(play.clone()))
            },
        )
        .on_visible_rows(|s: &mut State, rows| {
            s.search_rows_visible(rows);
            false
        });
    col()
        .key("search-track-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(rows)
}

fn section_title(t: &Theme, title: &str) -> El {
    text(title).font(SHELF_TITLE).color(t.text).truncate()
}

fn section(t: &Theme, key: &str, title: &str, body: El) -> El {
    col().key(key).w_full().gap(10.0).child(section_title(t, title)).child(body)
}

/// The dropdown under the search field, anchored to the search box in the root layer.
pub(super) fn suggestions(s: &State, t: &Theme) -> Option<El> {
    if !s.search.suggestions_open || !s.browse.query.focused || s.search.suggestions.is_empty() {
        return None;
    }
    let mut list = col()
        .key("search-suggestions")
        .w(560.0)
        .max_w(560.0)
        .py(6.0)
        .px(6.0)
        .gap(2.0)
        .radius(14.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .shadow(10.0, 28.0, Color::BLACK.alpha(0.45))
        .anchored_fit("search-box", Side::Bottom, Align::Start, 6.0)
        .anchored_margin(8.0);
    for (index, term) in s.search.suggestions.iter().enumerate() {
        let active = s.search.suggestion_index == Some(index);
        let term_text = term.clone();
        let suggestion = row()
            .key(format!("suggestion/{index}"))
            .role("button")
            .label(term.as_str())
            .w_full()
            .h(38.0)
            .px(10.0)
            .gap(10.0)
            .items_center()
            .radius(9.0)
            .fill(if active { t.control_off } else { Color::TRANSPARENT })
            .hover(t.hover)
            .on_press(move |s: &mut State| s.set_search_text(term_text.clone()))
            .child(icon(&icons::SEARCH, 15.0).color(t.text_secondary))
            .child(text(term.as_str()).font(type_::BODY).color(t.text).truncate());
        list = list.child(suggestion);
    }
    Some(list)
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Link, Runtime, col, text};

    #[derive(Default)]
    struct Probe {
        row_presses: u32,
        link_presses: u32,
    }

    fn view(_: &Probe, _: &mut Cx<Probe>) -> El {
        col().size(300.0, 100.0).child(
            rune::row().key("row").size(300.0, 40.0).on_press(|s: &mut Probe| s.row_presses += 1).child(
                text("Artist • Album")
                    .key("credits")
                    .link(Link::new(0..6, "artist:UC1"))
                    .on_link(|s: &mut Probe, _, _| s.link_presses += 1),
            ),
        )
    }

    #[test]
    fn pressing_a_name_link_does_not_press_the_track_row() {
        let mut rt = Runtime::new(Probe::default(), view, (300.0, 100.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let (x, y) = rt.find("artist:UC1").expect("link is drawn");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.link_presses, 1);
        assert_eq!(rt.state.row_presses, 0, "the link takes the click instead of the row");
    }
}
