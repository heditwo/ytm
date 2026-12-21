//! 24-unit SVG glyphs, drawn in the element's colour.

use rune::Icon;

pub(super) static PLAY: Icon = Icon {
    name: "play",
    view: 24.0,
    body: r#"<path d="M8 5.5v13a1 1 0 0 0 1.5.86l10.6-6.5a1 1 0 0 0 0-1.72L9.5 4.64A1 1 0 0 0 8 5.5z"/>"#,
};

pub(super) static PAUSE: Icon = Icon {
    name: "pause",
    view: 24.0,
    body: r#"<rect x="6" y="5" width="4" height="14" rx="1"/><rect x="14" y="5" width="4" height="14" rx="1"/>"#,
};

pub(super) static NEXT: Icon = Icon {
    name: "next",
    view: 24.0,
    body: r#"<path d="M5 6.5v11a1 1 0 0 0 1.55.83L14.5 13v4.5a1 1 0 0 0 2 0v-11a1 1 0 0 0-2 0V11L6.55 5.67A1 1 0 0 0 5 6.5z"/>"#,
};

pub(super) static PREVIOUS: Icon = Icon {
    name: "previous",
    view: 24.0,
    body: r#"<path d="M19 6.5v11a1 1 0 0 1-1.55.83L9.5 13v4.5a1 1 0 0 1-2 0v-11a1 1 0 0 1 2 0V11l7.95-5.33A1 1 0 0 1 19 6.5z"/>"#,
};

pub(super) static SEARCH: Icon = Icon {
    name: "search",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="M10.5 17a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM15.5 15.5 20 20"/>"#,
};
