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

pub(super) static VOLUME_HIGH: Icon = Icon {
    name: "volume-high",
    view: 24.0,
    body: r#"<path d="M4 9.5h3.2L12 5.5a1 1 0 0 1 1.6.8v11.4a1 1 0 0 1-1.6.8L7.2 14.5H4a1 1 0 0 1-1-1v-3a1 1 0 0 1 1-1z"/><path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="M15.5 8.5a5 5 0 0 1 0 7M18.5 6a8.5 8.5 0 0 1 0 12"/>"#,
};

pub(super) static VOLUME_LOW: Icon = Icon {
    name: "volume-low",
    view: 24.0,
    body: r#"<path d="M4 9.5h3.2L12 5.5a1 1 0 0 1 1.6.8v11.4a1 1 0 0 1-1.6.8L7.2 14.5H4a1 1 0 0 1-1-1v-3a1 1 0 0 1 1-1z"/><path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="M15.5 8.5a5 5 0 0 1 0 7"/>"#,
};

pub(super) static VOLUME_MUTED: Icon = Icon {
    name: "volume-muted",
    view: 24.0,
    body: r#"<path d="M4 9.5h3.2L12 5.5a1 1 0 0 1 1.6.8v11.4a1 1 0 0 1-1.6.8L7.2 14.5H4a1 1 0 0 1-1-1v-3a1 1 0 0 1 1-1z"/><path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="m15.5 9.5 4.5 5M20 9.5l-4.5 5"/>"#,
};

pub(super) static SEARCH: Icon = Icon {
    name: "search",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="M10.5 17a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM15.5 15.5 20 20"/>"#,
};

pub(super) static CLOSE: Icon = Icon {
    name: "close",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="m6.5 6.5 11 11M17.5 6.5l-11 11"/>"#,
};

pub(super) static BACK: Icon = Icon {
    name: "back",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" d="M19 12H5M11 6l-6 6 6 6"/>"#,
};

pub(super) static HOME: Icon = Icon {
    name: "home",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" d="M4 10.5 12 4l8 6.5V19a1 1 0 0 1-1 1h-4.5v-5.5h-5V20H5a1 1 0 0 1-1-1z"/>"#,
};

pub(super) static RECENT: Icon = Icon {
    name: "recent",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M12 7v5l3.5 2M4.5 12a7.5 7.5 0 1 0 2.2-5.3M4 5v3.5h3.5"/>"#,
};

pub(super) static HEART: Icon = Icon {
    name: "heart",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" d="M12 20.3 4.7 13a4.8 4.8 0 0 1 0-6.8 4.8 4.8 0 0 1 6.8 0l.5.5.5-.5a4.8 4.8 0 0 1 6.8 0 4.8 4.8 0 0 1 0 6.8z"/>"#,
};

pub(super) static HEART_FILLED: Icon = Icon {
    name: "heart-filled",
    view: 24.0,
    body: r#"<path d="M12 20.3 4.7 13a4.8 4.8 0 0 1 0-6.8 4.8 4.8 0 0 1 6.8 0l.5.5.5-.5a4.8 4.8 0 0 1 6.8 0 4.8 4.8 0 0 1 0 6.8z"/>"#,
};

pub(super) static SHUFFLE: Icon = Icon {
    name: "shuffle",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M3 7h3.5c4.5 0 6.5 10 11 10H21M3 17h3.5c1.6 0 2.9-1.3 3.8-2.9M14.7 9.9C15.6 8.3 16.9 7 18.5 7H21M18 4l3 3-3 3M18 14l3 3-3 3"/>"#,
};

pub(super) static REPEAT: Icon = Icon {
    name: "repeat",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M4 11V9a3 3 0 0 1 3-3h10M17 3l3 3-3 3M20 13v2a3 3 0 0 1-3 3H7M7 21l-3-3 3-3"/>"#,
};

pub(super) static REPEAT_ONE: Icon = Icon {
    name: "repeat-one",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M4 11V9a3 3 0 0 1 3-3h10M17 3l3 3-3 3M20 13v2a3 3 0 0 1-3 3H7M7 21l-3-3 3-3M11.5 10.2l1.5-1.2v6"/>"#,
};

pub(super) static SETTINGS: Icon = Icon {
    name: "settings",
    view: 24.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
};
