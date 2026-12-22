use ytm_core::Collection;

use super::{LibraryTab, State};

const MAX_BACK: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Page {
    Home,
    Explore,
    Genre { id: String, title: String },
    Recent,
    Liked,
    Library,
    Downloads,
    Collection(Collection),
    Artist(String),
    Album(String),
    Settings,
}

impl Page {
    pub(crate) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Home, Self::Home)
            | (Self::Explore, Self::Explore)
            | (Self::Recent, Self::Recent)
            | (Self::Liked, Self::Liked)
            | (Self::Library, Self::Library)
            | (Self::Downloads, Self::Downloads)
            | (Self::Settings, Self::Settings) => true,
            (Self::Genre { id: a, .. }, Self::Genre { id: b, .. }) => a == b,
            (Self::Collection(a), Self::Collection(b)) => a.id == b.id,
            (Self::Artist(a), Self::Artist(b)) | (Self::Album(a), Self::Album(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Nav {
    pub(crate) page: Page,
    back: Vec<Page>,
}

impl Default for Nav {
    fn default() -> Self {
        Self { page: Page::Home, back: Vec::new() }
    }
}

impl Nav {
    pub(crate) fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    /// Switches to `page`, remembering the previous one unless it is already shown.
    pub(crate) fn navigate(&mut self, page: Page) -> bool {
        if self.page.same(&page) {
            return false;
        }
        let previous = std::mem::replace(&mut self.page, page);
        self.back.push(previous);
        if self.back.len() > MAX_BACK {
            self.back.remove(0);
        }
        true
    }

    pub(crate) fn back(&mut self) -> Option<Page> {
        let page = self.back.pop()?;
        self.page = page.clone();
        Some(page)
    }
}

impl State {
    pub(super) fn enter_current_page(&mut self) {
        match self.nav.page.clone() {
            Page::Home => {
                self.ensure_home();
                self.ensure_saved();
            }
            Page::Explore => self.ensure_explore(),
            Page::Genre { id, .. } => self.ensure_genre(&id),
            Page::Recent => self.ensure_library(LibraryTab::Recent),
            Page::Liked => self.ensure_library(LibraryTab::Liked),
            Page::Library => self.ensure_user_library(),
            Page::Downloads => self.ensure_downloads(),
            Page::Collection(collection) => self.ensure_collection(&collection),
            Page::Artist(id) => self.ensure_artist(&id),
            Page::Album(id) => self.ensure_album(&id),
            Page::Settings => self.enter_settings_page(),
        }
    }

    pub(crate) fn navigate(&mut self, page: Page) {
        if self.browse.has_query() {
            self.browse.clear_query();
            self.reset_search();
        }
        self.nav.navigate(page);
        let tab = match self.nav.page {
            Page::Recent => Some(LibraryTab::Recent),
            Page::Liked => Some(LibraryTab::Liked),
            _ => None,
        };
        self.browse.select_tab(tab);
        self.enter_current_page();
    }

    pub(crate) fn can_go_back(&self) -> bool {
        self.nav.can_go_back() || self.browse.has_query()
    }

    /// Clears search first, so Back leaves a search before walking the page history.
    pub(crate) fn go_back(&mut self) -> bool {
        if self.browse.has_query() {
            self.browse.clear_query();
            self.enter_current_page();
            return true;
        }
        if self.nav.back().is_none() {
            return false;
        }
        let tab = match self.nav.page {
            Page::Recent => Some(LibraryTab::Recent),
            Page::Liked => Some(LibraryTab::Liked),
            _ => None,
        };
        self.browse.select_tab(tab);
        self.enter_current_page();
        true
    }

    pub(crate) fn clear_search(&mut self) {
        if !self.browse.has_query() {
            return;
        }
        self.browse.clear_query();
        self.reset_search();
        self.enter_current_page();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ytm_core::CollectionKind;

    fn collection(id: &str) -> Collection {
        Collection {
            id: id.into(),
            kind: CollectionKind::Playlist,
            title: format!("Playlist {id}"),
            subtitle: String::new(),
            cover: None,
        }
    }

    #[test]
    fn starts_on_home_with_an_empty_back_stack() {
        let nav = Nav::default();
        assert_eq!(nav.page, Page::Home);
        assert!(!nav.can_go_back());
    }

    #[test]
    fn back_returns_through_pages_in_reverse_order() {
        let mut nav = Nav::default();
        assert!(nav.navigate(Page::Collection(collection("a"))));
        assert!(nav.navigate(Page::Recent));
        assert!(nav.navigate(Page::Liked));
        assert_eq!(nav.back(), Some(Page::Recent));
        assert_eq!(nav.back(), Some(Page::Collection(collection("a"))));
        assert_eq!(nav.back(), Some(Page::Home));
        assert_eq!(nav.back(), None);
        assert!(!nav.can_go_back());
    }

    #[test]
    fn navigating_to_the_current_page_does_not_push_duplicates() {
        let mut nav = Nav::default();
        assert!(!nav.navigate(Page::Home));
        assert!(nav.navigate(Page::Collection(collection("a"))));
        assert!(!nav.navigate(Page::Collection(collection("a"))));
        assert_eq!(nav.back(), Some(Page::Home));
        assert!(!nav.can_go_back());
    }

    #[test]
    fn back_stack_is_bounded() {
        let mut nav = Nav::default();
        for i in 0..(MAX_BACK + 10) {
            nav.navigate(Page::Collection(collection(&i.to_string())));
        }
        let mut steps = 0;
        while nav.back().is_some() {
            steps += 1;
        }
        assert_eq!(steps, MAX_BACK);
    }
}
