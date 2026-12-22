//! Overlays above the main view: the track context menu, playlist dialogs and toasts.

use rune::tok::Theme;
use rune::{El, Tx};
use rune_kit::{
    Button, ButtonVariant, Dialog, Kit, MenuEntry, MenuItem, PaletteSeed, TextInput, Toast, ToastRegion, context_menu,
};
use ytm_core::{ActiveDownloadState, CollectionKind, Track};

use super::accent;
use crate::app::{PlaylistDialog, State, TrackOrigin};

pub(super) fn overlay(s: &State, t: &Theme, layer: &mut Vec<El>) {
    let k = kit(t);
    track_menu(s, &k, layer);
    dialog(s, &k, layer);
    toast(s, &k, layer);
}

pub(super) fn kit(t: &Theme) -> Kit {
    let mut kit = Kit::from_palette(PaletteSeed { bg: t.bg, fg: t.text, accent: accent() });
    kit.c.layer_03 = t.control_track;
    kit.c.knob = t.knob;
    kit.c.knob_on = t.knob;
    kit.c.hover = t.hover;
    kit.c.pressed = t.press;
    kit
}

fn track_menu(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(target) = &s.menu.target else { return };
    let track = target.track.clone();
    let origin = target.origin.clone();
    let at = target.at;

    let mut menu = context_menu("track-menu", rune::el(), Some(at))
        .label("Track actions")
        .on_close(|s: &mut State| s.close_track_menu());

    let next_track = track.clone();
    menu = menu.item(MenuItem::new("Play next").key("track-play-next").on_select(move |s: &mut State| {
        s.close_track_menu();
        s.play_next(next_track.clone());
    }));
    let queue_track = track.clone();
    menu = menu.item(MenuItem::new("Add to queue").key("track-add-queue").on_select(move |s: &mut State| {
        s.close_track_menu();
        s.add_to_queue(queue_track.clone());
    }));
    let radio_track = track.clone();
    menu = menu.item(MenuItem::new("Start radio").key("track-start-radio").on_select(move |s: &mut State| {
        s.close_track_menu();
        s.play_track(radio_track.clone());
    }));
    menu = menu.separator();

    let liked = s.is_liked(&track.id);
    let like_label = if liked { "Remove like" } else { "Like" };
    let like_track = track.clone();
    menu = menu.item(MenuItem::new(like_label).key("track-like").on_select(move |s: &mut State| {
        s.close_track_menu();
        if liked {
            s.remove_like(&like_track);
        } else {
            s.like(&like_track);
        }
    }));
    let disliked = s.is_disliked(&track.id);
    let dislike_label = if disliked { "Remove dislike" } else { "Dislike" };
    let dislike_track = track.clone();
    menu = menu.item(MenuItem::new(dislike_label).key("track-dislike").on_select(move |s: &mut State| {
        s.close_track_menu();
        if disliked {
            s.remove_like(&dislike_track);
        } else {
            s.dislike(&dislike_track);
        }
    }));
    menu = menu.separator();

    let submenu = playlist_submenu(s, &track);
    menu = menu.item(
        MenuItem::new("Add to playlist")
            .key("track-add-playlist")
            .submenu(submenu, s.menu.playlist_submenu_open)
            .on_submenu(|s: &mut State, open| s.menu.playlist_submenu_open = open),
    );
    menu = menu.separator();
    let downloaded = s.downloads.is_downloaded(&track.id);
    let download_active = s.downloads.active(&track.id).map(|active| &active.state);
    match (downloaded, download_active) {
        (true, _) => {
            let id = track.id.clone();
            menu = menu.item(MenuItem::new("Remove download").key("track-remove-download").on_select(
                move |s: &mut State| {
                    s.close_track_menu();
                    s.remove_download(&id);
                },
            ));
        }
        (false, Some(ActiveDownloadState::Failed(_))) => {
            let download_track = track.clone();
            menu = menu.item(MenuItem::new("Retry download").key("track-download").on_select(move |s: &mut State| {
                s.close_track_menu();
                s.download_track(&download_track);
            }));
        }
        (false, Some(_)) => {
            let id = track.id.clone();
            menu = menu.item(MenuItem::new("Cancel download").key("track-remove-download").on_select(
                move |s: &mut State| {
                    s.close_track_menu();
                    s.remove_download(&id);
                },
            ));
        }
        (false, None) => {
            let download_track = track.clone();
            menu = menu.item(MenuItem::new("Download").key("track-download").on_select(move |s: &mut State| {
                s.close_track_menu();
                s.download_track(&download_track);
            }));
        }
    }

    let has_remove = matches!(&origin, TrackOrigin::Queue { .. })
        || matches!(&origin, TrackOrigin::Collection { kind: CollectionKind::Playlist, owned: true, .. });
    if has_remove {
        menu = menu.separator();
        match &origin {
            TrackOrigin::Queue { index } => {
                let index = *index;
                menu = menu.item(MenuItem::new("Remove from queue").key("track-remove-queue").on_select(
                    move |s: &mut State| {
                        s.close_track_menu();
                        s.remove_from_queue(index);
                    },
                ));
            }
            TrackOrigin::Collection { id, index, kind: CollectionKind::Playlist, owned: true } => {
                let (id, index) = (id.clone(), *index);
                let remove_track = track.clone();
                menu = menu.item(MenuItem::new("Remove from playlist").key("track-remove-playlist").on_select(
                    move |s: &mut State| {
                        s.close_track_menu();
                        s.remove_from_playlist(&id, index, &remove_track);
                    },
                ));
            }
            _ => {}
        }
    }

    let artist_id = track.artist_links.iter().find_map(|artist| artist.id.clone());
    let album_id = track.album_id.clone();
    if artist_id.is_some() || album_id.is_some() {
        menu = menu.separator();
        if let Some(id) = artist_id {
            menu = menu.item(MenuItem::new("Go to artist").key("track-go-artist").on_select(move |s: &mut State| {
                s.close_track_menu();
                s.open_artist(&id);
            }));
        }
        if let Some(id) = album_id {
            menu = menu.item(MenuItem::new("Go to album").key("track-go-album").on_select(move |s: &mut State| {
                s.close_track_menu();
                s.open_album(&id);
            }));
        }
    }

    menu = menu.separator();
    let link_id = track.id.clone();
    menu =
        menu.item(MenuItem::new("Copy link").key("track-copy-link").on_select_tx(move |s: &mut State, tx: &mut Tx| {
            s.close_track_menu();
            tx.copy(format!("https://music.youtube.com/watch?v={link_id}"));
            s.show_toast("Link copied");
        }));

    let _ = menu.build(k, layer);
}

fn playlist_submenu(s: &State, track: &Track) -> Vec<MenuEntry> {
    let mut entries = Vec::new();
    if s.account.signed_in {
        for collection in s.collections.saved.iter() {
            if collection.kind != CollectionKind::Playlist || collection.id == "LM" {
                continue;
            }
            let id = collection.id.clone();
            let title = collection.title.clone();
            let item_track = track.clone();
            entries.push(MenuEntry::item(
                MenuItem::new(title.as_str()).key(format!("track-add-playlist-{}", collection.id)).on_select(
                    move |s: &mut State| {
                        s.close_track_menu();
                        s.add_to_playlist(&id, &title, &item_track);
                    },
                ),
            ));
        }
    }
    if !entries.is_empty() {
        entries.push(MenuEntry::Separator);
    }
    let new_track = track.clone();
    entries.push(MenuEntry::item(MenuItem::new("New playlist…").key("track-new-playlist").on_select_tx(
        move |s: &mut State, tx: &mut Tx| {
            s.close_track_menu();
            s.open_new_playlist_dialog(Some(new_track.clone()));
            tx.focus_when_shown("playlist-dialog-input", true);
        },
    )));
    entries
}

fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(dialog) = &s.library.dialog else { return };
    match dialog {
        PlaylistDialog::New { name, track } => {
            let field = TextInput::new(name)
                .label("Playlist name")
                .placeholder("New playlist")
                .width(None)
                .on_edit(dialog_edit)
                .on_submit(|s: &mut State, _: &mut Tx| s.confirm_dialog())
                .build(k)
                .key("playlist-dialog-input");
            let actions = dialog_actions(k, "Create");
            let mut panel = Dialog::new("playlist-new", "New playlist")
                .width(420.0)
                .fit()
                .body_padded(true)
                .open(true)
                .on_close(|s: &mut State| s.close_dialog())
                .child(field)
                .child(actions);
            if let Some(track) = track {
                panel = panel.description(format!("Adds “{}” to the new playlist.", track.title));
            }
            panel.build(k, layer);
        }
        PlaylistDialog::Rename { name, .. } => {
            let field = TextInput::new(name)
                .label("Playlist name")
                .width(None)
                .on_edit(dialog_edit)
                .on_submit(|s: &mut State, _: &mut Tx| s.confirm_dialog())
                .build(k)
                .key("playlist-dialog-input");
            let actions = dialog_actions(k, "Save");
            Dialog::new("playlist-rename", "Rename playlist")
                .width(420.0)
                .fit()
                .body_padded(true)
                .open(true)
                .on_close(|s: &mut State| s.close_dialog())
                .child(field)
                .child(actions)
                .build(k, layer);
        }
        PlaylistDialog::Delete { title, .. } => {
            let actions = row_actions(k, "Delete", ButtonVariant::Danger);
            Dialog::alert("playlist-delete", "Delete playlist?")
                .description(format!("“{title}” will be deleted. This cannot be undone."))
                .width(420.0)
                .fit()
                .body_padded(true)
                .open(true)
                .on_close(|s: &mut State| s.close_dialog())
                .child(actions)
                .build(k, layer);
        }
    }
}

fn dialog_edit(s: &mut State) -> &mut rune::TextEdit {
    s.library.dialog.as_mut().and_then(PlaylistDialog::text_mut).expect("playlist dialog has a text field")
}

fn dialog_actions(k: &Kit, confirm: &'static str) -> El {
    row_actions(k, confirm, ButtonVariant::Neutral)
}

fn row_actions(k: &Kit, confirm: &'static str, variant: ButtonVariant) -> El {
    rune::row()
        .w_full()
        .gap(8.0)
        .justify_end()
        .child(Button::new("Cancel").variant(ButtonVariant::Ghost).on_press(|s: &mut State| s.close_dialog()).build(k))
        .child(Button::new(confirm).variant(variant).on_press(|s: &mut State| s.confirm_dialog()).build(k))
}

fn toast(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(toast) = &s.library.toast else { return };
    let mut el = Toast::new("ytm-toast", toast.message.clone());
    if let Some(detail) = &toast.detail {
        el = el.description(detail.clone());
    }
    if toast.error {
        el = el.role("alert");
    }
    let el = el.on_close(|s: &mut State| s.dismiss_toast()).build(k);
    layer.push(ToastRegion::new().toast(el).build(k));
}
