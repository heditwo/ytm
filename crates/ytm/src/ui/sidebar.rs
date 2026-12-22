use rune::tok::{Theme, type_};
use rune::{Color, El, GrowthSpec, Icon, ScrollSpec, col, el, icon, row, text};
use ytm_core::Collection;

use super::{downloads, icons, theme, track};
use crate::app::{Page, State};

const WIDTH: f32 = 224.0;
const NAV_HEIGHT: f32 = 40.0;
const SAVED_ROW_HEIGHT: f32 = 44.0;

static LIBRARY: Icon = Icon {
    name: "library",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" d="M4 4.5h3v15H4zM9.5 4.5h3v15h-3zM15 5.2l2.9-.8 3.8 14.5-2.9.8z"/>"#,
};

static EXPLORE: Icon = Icon {
    name: "explore",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path fill="currentColor" d="m15.6 8.4-2.1 5.1-5.1 2.1 2.1-5.1z"/>"#,
};

pub(super) fn sidebar(s: &State, t: &Theme) -> El {
    col()
        .key("sidebar")
        .w(WIDTH)
        .h_full()
        .min_h(0.0)
        .ml(12.0)
        .mb(12.0)
        .fill(t.card)
        .radius(12.0)
        .py(12.0)
        .child(nav(s, t))
        .child(divider(t))
        .child(text("Playlists").font(type_::SECTION).color(t.text_secondary).px(16.0).pt(4.0).pb(6.0))
        .child(playlists(s, t))
        .child(
            row().key("sidebar-footer-divider").w_full().px(12.0).py(8.0).child(el().w_full().h(1.0).fill(t.separator)),
        )
        .child(col().key("sidebar-footer").w_full().px(8.0).child(nav_item(
            s,
            t,
            Page::Settings,
            "settings",
            "Settings",
            &icons::SETTINGS,
        )))
}

fn nav(s: &State, t: &Theme) -> El {
    let home = nav_item(s, t, Page::Home, "home", "Home", &icons::HOME);
    let explore = nav_item(s, t, Page::Explore, "explore", "Explore", &EXPLORE);
    let recent = nav_item(s, t, Page::Recent, "recent", "Recently played", &icons::RECENT);
    let liked = nav_item(s, t, Page::Liked, "liked", "Liked songs", &icons::HEART);
    let library = nav_item(s, t, Page::Library, "library", "Library", &LIBRARY);
    let downloads = nav_item(s, t, Page::Downloads, "downloads", "Downloads", &downloads::DOWNLOAD);
    col()
        .key("sidebar-nav")
        .w_full()
        .px(8.0)
        .gap(2.0)
        .child(home)
        .child(explore)
        .child(recent)
        .child(liked)
        .child(library)
        .child(downloads)
}

fn nav_item(s: &State, t: &Theme, page: Page, key: &'static str, label: &'static str, glyph: &'static Icon) -> El {
    let active = !s.browse.has_query()
        && (s.nav.page.same(&page) || (matches!(&page, Page::Explore) && matches!(&s.nav.page, Page::Genre { .. })));
    let ink = if active { t.text } else { t.text_secondary };
    row()
        .key(format!("nav-{key}"))
        .role("button")
        .label(label)
        .w_full()
        .h(NAV_HEIGHT)
        .px(10.0)
        .gap(12.0)
        .items_center()
        .radius(8.0)
        .fill(if active { t.control_off } else { Color::TRANSPARENT })
        .hover(t.hover)
        .on_press(move |s: &mut State| s.navigate(page.clone()))
        .child(icon(glyph, 18.0).color(ink))
        .child(text(label).font(type_::BODY).color(ink).truncate())
}

fn divider(t: &Theme) -> El {
    row().key("sidebar-divider").w_full().px(12.0).py(8.0).child(el().w_full().h(1.0).fill(t.separator))
}

fn playlists(s: &State, t: &Theme) -> El {
    if !s.account.signed_in {
        return hint(t, "Sign in to see your playlists");
    }
    if s.collections.saved.is_empty() {
        return hint(t, "No saved playlists yet");
    }
    let rows = col()
        .key("saved-list")
        .w_full()
        .px(8.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.collections.saved.len(),
            SAVED_ROW_HEIGHT,
            |s: &State, i| format!("saved/{i}/{}", s.collections.saved[i].id).into(),
            |s: &State, i| {
                let collection = &s.collections.saved[i];
                let active = !s.browse.has_query()
                    && match &s.nav.page {
                        Page::Collection(open) => open.id == collection.id,
                        Page::Album(id) | Page::Artist(id) => *id == collection.id,
                        _ => false,
                    };
                let el = saved_row(s, &theme(), collection, active);
                let collection = collection.clone();
                el.on_press(move |s: &mut State| s.open_collection(collection.clone()))
            },
        )
        .on_visible_rows(|s: &mut State, rows| {
            s.saved_visible(rows);
            false
        });
    col().key("saved-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)
}

fn hint(t: &Theme, message: &str) -> El {
    col()
        .key("saved-empty")
        .grow(1.0)
        .px(16.0)
        .py(4.0)
        .child(text(message).font(type_::LABEL).color(t.text_secondary).wrap())
}

fn saved_row(s: &State, t: &Theme, collection: &Collection, active: bool) -> El {
    row()
        .w_full()
        .h(SAVED_ROW_HEIGHT)
        .px(10.0)
        .gap(10.0)
        .items_center()
        .radius(8.0)
        .role("button")
        .label(collection.title.as_str())
        .fill(if active { t.control_off } else { Color::TRANSPARENT })
        .hover(t.hover)
        .child(track::cover_url(s, t, collection.cover.as_deref(), &collection.id, 34.0))
        .child(
            col().grow(1.0).shrink().min_w(0.0).child(
                text(collection.title.as_str())
                    .font(type_::BODY)
                    .color(if active { t.text } else { t.text_secondary })
                    .truncate(),
            ),
        )
}
