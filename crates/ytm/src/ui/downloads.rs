use rune::tok::{Theme, type_};
use rune::{Color, El, Icon, ScrollSpec, TextStyle, col, el, icon, row, text};
use ytm_core::{ActiveDownload, ActiveDownloadState, Collection, DownloadedCollection, Track};

use super::{PAGE_TITLE, accent, danger, icons, track};
use crate::app::{State, TrackOrigin};

const SECTION_TITLE: TextStyle = TextStyle::new(16.0, 650.0);
const BAR_WIDTH: f32 = 180.0;

pub(super) static DOWNLOAD: Icon = Icon {
    name: "download",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M12 4v11m0 0-4.2-4.2M12 15l4.2-4.2M5 19.5h14"/>"#,
};

pub(super) fn downloads(s: &State, t: &Theme) -> El {
    let snapshot = &s.downloads.snapshot;
    let mut body = col().key("downloads-scroll-body").w_full().px(16.0).pb(16.0);
    if !snapshot.active.is_empty() {
        body = body.child(section_title(t, "In progress"));
        for active in &snapshot.active {
            body = body.child(active_row(s, t, active));
        }
    }
    if !snapshot.collections.is_empty() {
        body = body.child(section_title(t, "Collections"));
        for entry in &snapshot.collections {
            body = body.child(collection_row(s, t, entry));
        }
    }
    if !snapshot.tracks.is_empty() {
        body = body.child(section_title(t, &format!("Songs ({})", snapshot.tracks.len())));
        for entry in &snapshot.tracks {
            body = body.child(downloaded_track_row(s, t, &entry.track));
        }
    }
    if snapshot.active.is_empty() && snapshot.collections.is_empty() && snapshot.tracks.is_empty() {
        body = body.child(
            col()
                .key("downloads-empty")
                .w_full()
                .py(80.0)
                .center()
                .gap(6.0)
                .child(text("No downloads yet").font(type_::BODY).color(t.text))
                .child(
                    text("Use Download on a track or collection to keep it offline.")
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        );
    }
    let body = col()
        .key("downloads-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(body);
    col().key("downloads-page").w_full().grow(1.0).min_h(0.0).child(header(s, t)).child(body)
}

fn header(s: &State, t: &Theme) -> El {
    let snapshot = &s.downloads.snapshot;
    let summary = if snapshot.tracks.is_empty() {
        "0 tracks".to_owned()
    } else {
        format!("{} • {} tracks", format_bytes(snapshot.total_bytes), snapshot.tracks.len())
    };
    let mut heading = row().key("downloads-heading").w_full().px(24.0).pt(14.0).pb(8.0).gap(12.0).items_center().child(
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(text("Downloads").font(PAGE_TITLE).color(t.text).truncate())
            .child(text(summary).font(type_::LABEL).color(t.text_secondary).truncate()),
    );
    if !snapshot.tracks.is_empty() {
        heading = heading.child(
            action_button(t, "downloads-play-all", "Play all", &icons::PLAY, true)
                .on_press(|s: &mut State| s.play_all_downloads()),
        );
    }
    heading
}

fn section_title(t: &Theme, label: &str) -> El {
    text(label.to_owned()).font(SECTION_TITLE).color(t.text_secondary).px(12.0).pt(12.0).pb(6.0)
}

fn active_row(s: &State, t: &Theme, active: &ActiveDownload) -> El {
    let track = &active.track;
    let failed = matches!(active.state, ActiveDownloadState::Failed(_));
    let (status, status_color) = match &active.state {
        ActiveDownloadState::Queued => ("Waiting…".to_owned(), t.text_secondary),
        ActiveDownloadState::Downloading => (progress_label(active.bytes, active.total), t.text_secondary),
        ActiveDownloadState::Failed(error) => (format!("Failed: {error}"), danger()),
    };
    let fraction = match active.total {
        Some(total) if total > 0 => (active.bytes as f32 / total as f32).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let percent = (fraction * 100.0).round() as u32;
    let mut right =
        col().items_end().gap(4.0).child(text(format!("{percent}%")).font(type_::LABEL).color(t.text_secondary));
    if failed {
        right = right
            .child(text(status.as_str()).font(type_::LABEL).color(status_color).truncate().max_w(240.0))
            .child(text("Retry").font(type_::LABEL).color(t.text));
    } else {
        right = right
            .child(progress_bar(t, fraction))
            .child(text(status.as_str()).font(type_::LABEL).color(status_color).truncate().max_w(180.0));
    }
    let mut row_el = row()
        .key(format!("download-active-{}", track.id))
        .w_full()
        .h(track::ROW_HEIGHT)
        .px(8.0)
        .gap(12.0)
        .items_center()
        .radius(8.0)
        .role("button")
        .label(format!("{} by {}", track.title, track.artists))
        .child(track::cover(s, t, Some(track), 40.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text(track.title.as_str()).font(type_::BODY).color(t.text).truncate())
                .child(text(track.artists.as_str()).font(type_::LABEL).color(t.text_secondary).truncate()),
        )
        .child(right);
    if failed {
        let retry = track.clone();
        row_el = row_el.hover(t.hover).on_press(move |s: &mut State| s.retry_download(&retry));
    }
    row_el
}

fn progress_bar(t: &Theme, fraction: f32) -> El {
    let filled = (fraction * BAR_WIDTH).max(2.0);
    row()
        .key("download-progress")
        .w(BAR_WIDTH)
        .h(5.0)
        .radius(3.0)
        .fill(t.control_off)
        .child(el().h(5.0).w(filled).radius(3.0).fill(accent()))
}

fn progress_label(bytes: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 => format!("{} of {}", format_bytes(bytes), format_bytes(total)),
        _ if bytes > 0 => format!("{} downloaded", format_bytes(bytes)),
        _ => "Starting…".to_owned(),
    }
}

fn collection_row(s: &State, t: &Theme, entry: &DownloadedCollection) -> El {
    let collection = &entry.collection;
    let play_id = collection.id.clone();
    let remove = collection.clone();
    let subtitle =
        format!("{} • {} of {} downloaded", collection_kind_label(collection), entry.downloaded, entry.track_ids.len());
    row()
        .key(format!("download-collection-{}", collection.id))
        .w_full()
        .h(68.0)
        .px(8.0)
        .gap(12.0)
        .items_center()
        .radius(8.0)
        .hover(t.hover)
        .child(track::cover_url(s, t, collection.cover.as_deref(), &collection.id, 52.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text(collection.title.as_str()).font(type_::BODY).color(t.text).truncate())
                .child(text(subtitle).font(type_::LABEL).color(t.text_secondary).truncate()),
        )
        .child(
            small_button(t, "downloads-collection-play", "Play")
                .on_press(move |s: &mut State| s.play_downloaded_collection(&play_id)),
        )
        .child(
            small_button(t, "downloads-collection-remove", "Remove")
                .on_press(move |s: &mut State| s.remove_collection_download(&remove)),
        )
}

fn downloaded_track_row(s: &State, t: &Theme, track: &Track) -> El {
    let playing = s.playback.now_playing().is_some_and(|current| current.id == track.id);
    let id = track.id.clone();
    track::row_with_origin(s, t, track, playing, TrackOrigin::List)
        .key(format!("download-track-{}", track.id))
        .on_press(move |s: &mut State| s.play_downloaded(&id))
}

fn collection_kind_label(collection: &Collection) -> &'static str {
    match collection.kind {
        ytm_core::CollectionKind::Playlist => "Playlist",
        ytm_core::CollectionKind::Album => "Album",
        ytm_core::CollectionKind::Mix => "Mix",
        ytm_core::CollectionKind::Artist => "Artist",
    }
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

fn small_button(t: &Theme, key: &'static str, label: &'static str) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(30.0)
        .px(14.0)
        .items_center()
        .radius(15.0)
        .border(1.0, t.card_border)
        .hover(t.hover)
        .child(text(label).font(type_::LABEL).color(t.text))
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KIB {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{:.0} KB", value / KIB)
    } else if value < KIB * KIB * KIB {
        format!("{:.1} MB", value / (KIB * KIB))
    } else {
        format!("{:.2} GB", value / (KIB * KIB * KIB))
    }
}
