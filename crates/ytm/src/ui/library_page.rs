use rune::tok::{Theme, type_};
use rune::{Color, El, GrowthSpec, ScrollSpec, col, el, row, text};
use ytm_core::Track;

use super::{PAGE_TITLE, card, theme, track};
use crate::app::{LibrarySection, LibrarySort, State};

const CHIP_HEIGHT: f32 = 34.0;
const SORT_HEIGHT: f32 = 30.0;

#[derive(Clone, Copy)]
enum TrackListKind {
    Songs,
    Uploads,
}

pub(super) fn library_page(s: &State, t: &Theme) -> El {
    let body = if !s.account.signed_in {
        placeholder(t, "library-signed-out", "Sign in to see your library")
    } else if s.library_page.has_data() || s.is_ready() {
        section_body(s, t)
    } else {
        placeholder(t, "library-starting", "Loading your library…")
    };
    col().key("library-page").w_full().grow(1.0).min_h(0.0).child(header(s, t)).child(body)
}

fn header(s: &State, t: &Theme) -> El {
    let mut top = row()
        .key("library-heading")
        .w_full()
        .px(24.0)
        .pt(14.0)
        .pb(8.0)
        .gap(12.0)
        .items_center()
        .child(text("Library").font(PAGE_TITLE).color(t.text).truncate());
    if s.account.signed_in {
        top = top.child(el().key("library-heading-spacer").grow(1.0)).child(sort_control(s, t));
    }
    col().key("library-header").w_full().child(top).child(chip_bar(s, t))
}

fn chip_bar(s: &State, t: &Theme) -> El {
    let mut bar = row().key("library-chips").w_full().px(24.0).pb(10.0).gap(8.0).items_center();
    for section in LibrarySection::ALL {
        let active = s.library_page.section == section;
        let chip = row()
            .key(format!("library-chip-{}", section.key()))
            .role("button")
            .label(section.label())
            .h(CHIP_HEIGHT)
            .px(16.0)
            .items_center()
            .radius(CHIP_HEIGHT / 2.0)
            .fill(if active { t.text } else { t.card })
            .border(1.0, if active { t.text } else { t.card_border })
            .hover(if active { t.text } else { t.hover })
            .on_press(move |s: &mut State| s.set_library_section(section))
            .child(text(section.label()).font(type_::LABEL).color(if active { t.bg } else { t.text }));
        bar = bar.child(chip);
    }
    bar
}

fn sort_control(s: &State, t: &Theme) -> El {
    let mut bar = row()
        .key("library-sort")
        .gap(4.0)
        .items_center()
        .child(text("Sort").font(type_::LABEL).color(t.text_secondary));
    for sort in LibrarySort::ALL {
        let active = s.library_page.sort == sort;
        bar = bar.child(
            row()
                .key(format!("library-sort-{}", sort.key()))
                .role("button")
                .label(sort.label())
                .h(SORT_HEIGHT)
                .px(12.0)
                .items_center()
                .radius(SORT_HEIGHT / 2.0)
                .fill(if active { t.control_off } else { Color::TRANSPARENT })
                .border(1.0, if active { t.card_border } else { Color::TRANSPARENT })
                .hover(t.hover)
                .on_press(move |s: &mut State| s.set_library_sort(sort))
                .child(text(sort.label()).font(type_::LABEL).color(if active { t.text } else { t.text_secondary })),
        );
    }
    bar
}

fn section_body(s: &State, t: &Theme) -> El {
    match s.library_page.section {
        LibrarySection::Playlists => {
            let count = s.library_page.view.playlists.len();
            if count == 0 {
                return placeholder(t, "library-empty-playlists", empty_hint(s, LibrarySection::Playlists));
            }
            card_grid(s, "library-playlists", count, |s, index| {
                let collection = &s.library_page.view.playlists[index];
                let item = collection.clone();
                card::collection_card_fill(s, &theme(), collection)
                    .on_press(move |s: &mut State| s.open_collection(item.clone()))
            })
        }
        LibrarySection::Albums => {
            let count = s.library_page.view.albums.len();
            if count == 0 {
                return placeholder(t, "library-empty-albums", empty_hint(s, LibrarySection::Albums));
            }
            card_grid(s, "library-albums", count, |s, index| {
                let album = &s.library_page.view.albums[index];
                let id = album.id.clone();
                card::collection_card_fill(s, &theme(), album).on_press(move |s: &mut State| {
                    s.open_album(&id);
                })
            })
        }
        LibrarySection::Artists => {
            let count = s.library_page.view.artists.len();
            if count == 0 {
                return placeholder(t, "library-empty-artists", empty_hint(s, LibrarySection::Artists));
            }
            card_grid(s, "library-artists", count, |s, index| {
                let artist = &s.library_page.view.artists[index];
                let id = artist.id.clone();
                card::artist_card_fill(s, &theme(), artist).on_press(move |s: &mut State| {
                    s.open_artist(&id);
                })
            })
        }
        LibrarySection::Podcasts => {
            let count = s.library_page.view.podcasts.len();
            if count == 0 {
                return placeholder(t, "library-empty-podcasts", empty_hint(s, LibrarySection::Podcasts));
            }
            card_grid(s, "library-podcasts", count, |s, index| {
                let podcast = &s.library_page.view.podcasts[index];
                let item = podcast.clone();
                card::collection_card_fill(s, &theme(), podcast)
                    .on_press(move |s: &mut State| s.open_collection(item.clone()))
            })
        }
        LibrarySection::Songs => {
            if s.library_page.view.songs.is_empty() {
                return placeholder(t, "library-empty-songs", empty_hint(s, LibrarySection::Songs));
            }
            track_list(s, TrackListKind::Songs)
        }
        LibrarySection::Uploads => uploads_body(s, t),
    }
}

fn uploads_body(s: &State, t: &Theme) -> El {
    let albums = s.library_page.view.upload_albums.len();
    if albums > 0 {
        return card_grid(s, "library-upload-albums", albums, |s, index| {
            let album = &s.library_page.view.upload_albums[index];
            let id = album.id.clone();
            card::collection_card_fill(s, &theme(), album).on_press(move |s: &mut State| {
                s.open_album(&id);
            })
        });
    }
    if s.library_page.view.upload_tracks.is_empty() {
        return placeholder(t, "library-empty-uploads", empty_hint(s, LibrarySection::Uploads));
    }
    track_list(s, TrackListKind::Uploads)
}

fn card_grid(s: &State, key: &'static str, count: usize, build: impl Fn(&State, usize) -> El + 'static) -> El {
    let mut wrap = el().key(key).w_full().gap(card::CARD_GAP).auto_fit_columns(card::CARD_GRID_MIN_WIDTH);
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

fn track_list(s: &State, kind: TrackListKind) -> El {
    let (count, prefix) = match kind {
        TrackListKind::Songs => (s.library_page.view.songs.len(), "library-songs"),
        TrackListKind::Uploads => (s.library_page.view.upload_tracks.len(), "library-uploads"),
    };
    let rows = col()
        .key(format!("{prefix}-list"))
        .w_full()
        .px(16.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            track::ROW_HEIGHT,
            move |s: &State, index| {
                let id = track_at(s, kind, index).map_or("", |track| track.id.as_str());
                format!("{prefix}/{index}/{id}").into()
            },
            move |s: &State, index| {
                let Some(item) = track_at(s, kind, index) else { return el() };
                let playing = s.playback.now_playing().is_some_and(|playing| playing.id == item.id);
                track::row(s, &theme(), item, playing).on_press(move |s: &mut State| match kind {
                    TrackListKind::Songs => s.play_library_songs(index),
                    TrackListKind::Uploads => s.play_library_uploads(index),
                })
            },
        )
        .on_visible_rows(|s: &mut State, rows| {
            s.library_rows_visible(rows);
            false
        });
    col()
        .key(format!("{prefix}-scroll"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(rows)
}

fn track_at(s: &State, kind: TrackListKind, index: usize) -> Option<&Track> {
    match kind {
        TrackListKind::Songs => s.library_page.view.songs.get(index),
        TrackListKind::Uploads => s.library_page.view.upload_tracks.get(index),
    }
}

fn empty_hint(s: &State, section: LibrarySection) -> &'static str {
    if s.library_page.is_loading() && !s.library_page.has_data() {
        return "Loading your library…";
    }
    match section {
        LibrarySection::Playlists => "No saved playlists yet",
        LibrarySection::Albums => "No saved albums yet",
        LibrarySection::Songs => "No saved songs yet",
        LibrarySection::Artists => "No subscribed artists yet",
        LibrarySection::Podcasts => "No podcasts yet",
        LibrarySection::Uploads => "No uploads yet",
    }
}

fn placeholder(t: &Theme, key: &'static str, hint: &'static str) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).center().child(text(hint).font(type_::BODY).color(t.text_secondary))
}
