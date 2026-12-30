//! Icons from Lucide 0.564.0 (ISC license), the same set and version the
//! Electron app uses, drawn with the current text color. Generated from
//! `lucide-react`; only the icons the app uses and a few spares. "github" is
//! that site's own mark (`GitHubIcon` in `Icons.tsx`).

use iced::advanced::layout::{self, Layout};
use iced::advanced::svg::{self, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Widget, image, renderer};
use iced::{Color, Element, Length, Rectangle, Size, mouse};

/// What is drawn for a name the list does not have.
const MISSING: &str = r#"<circle cx="12" cy="12" r="2"/>"#;

fn body(name: &str) -> &'static str {
    drawing(name).unwrap_or(MISSING)
}

/// Whether the list has an icon of this name: one it does not have shows as a dot.
#[cfg(test)]
pub fn known(name: &str) -> bool {
    drawing(name).is_some()
}

fn drawing(name: &str) -> Option<&'static str> {
    Some(match name {
        "square-plus" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M8 12h8"/><path d="M12 8v8"/>"#,
        "square-minus" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M8 12h8"/>"#,
        "square-dot" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><circle cx="12" cy="12" r="1"/>"#,
        "square-arrow-right" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M8 12h8"/><path d="m12 16 4-4-4-4"/>"#,
        "columns-2" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/>"#,
        "pilcrow" => r#"<path d="M13 4v16"/><path d="M17 4v16"/><path d="M19 4H9.5a4.5 4.5 0 0 0 0 9H13"/>"#,
        "rows-3" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M21 9H3"/><path d="M21 15H3"/>"#,
        "git-pull-request-draft" => r#"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M18 6V5"/><path d="M18 11v-1"/><line x1="6" x2="6" y1="9" y2="21"/>"#,
        "git-pull-request-closed" => r#"<circle cx="6" cy="6" r="3"/><path d="M6 9v12"/><path d="m21 3-6 6"/><path d="m21 9-6-6"/><path d="M18 11.5V15"/><circle cx="18" cy="18" r="3"/>"#,
        "git-compare" => r#"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M13 6h3a2 2 0 0 1 2 2v7"/><path d="M11 18H8a2 2 0 0 1-2-2V9"/>"#,
        "git-merge" => r#"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M6 21V9a9 9 0 0 0 9 9"/>"#,
        "circle-x" => r#"<circle cx="12" cy="12" r="10"/><path d="m15 9-6 6"/><path d="m9 9 6 6"/>"#,
        "command" => r#"<path d="M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3"/>"#,
        "trash-2" => r#"<path d="M10 11v6"/><path d="M14 11v6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#,
        "crop" => r#"<path d="M6 2v14a2 2 0 0 0 2 2h14"/><path d="M18 22V8a2 2 0 0 0-2-2H2"/>"#,
        "app-window" => r#"<rect x="2" y="4" width="20" height="16" rx="2"/><path d="M10 4v4"/><path d="M2 8h20"/><path d="M6 4v4"/>"#,
        "activity" => r#"<path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/>"#,
        "alarm-clock" => r#"<circle cx="12" cy="13" r="8"/><path d="M12 9v4l2 2"/><path d="M5 3 2 6"/><path d="m22 6-3-3"/><path d="M6.38 18.7 4 21"/><path d="M17.64 18.67 20 21"/>"#,
        "alarm-clock-off" => r#"<path d="M6.87 6.87a8 8 0 1 0 11.26 11.26"/><path d="M19.9 14.25a8 8 0 0 0-9.15-9.15"/><path d="m22 6-3-3"/><path d="M6.26 18.67 4 21"/><path d="m2 2 20 20"/><path d="M4 4 2 6"/>"#,
        "archive" => r#"<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"#,
        "archive-restore" => r#"<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h2"/><path d="M20 8v11a2 2 0 0 1-2 2h-2"/><path d="m9 15 3-3 3 3"/><path d="M12 12v9"/>"#,
        "arrow-left" => r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#,
        "arrow-right-left" => r#"<path d="m16 3 4 4-4 4"/><path d="M20 7H4"/><path d="m8 21-4-4 4-4"/><path d="M4 17h16"/>"#,
        "corner-left-up" => r#"<path d="M14 9 9 4 4 9"/><path d="M20 20h-7a4 4 0 0 1-4-4V4"/>"#,
        "arrow-right" => r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#,
        "arrow-up" => r#"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"#,
        "arrow-up-right" => r#"<path d="M7 7h10v10"/><path d="M7 17 17 7"/>"#,
        "bed" => r#"<path d="M2 4v16"/><path d="M2 8h18a2 2 0 0 1 2 2v10"/><path d="M2 17h20"/><path d="M6 8v9"/>"#,
        "bell" => r#"<path d="M10.268 21a2 2 0 0 0 3.464 0"/><path d="M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326"/>"#,
        "blocks" => r#"<path d="M10 22V7a1 1 0 0 0-1-1H4a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5a1 1 0 0 0-1-1H2"/><rect x="14" y="2" width="8" height="8" rx="1"/>"#,
        "bookmark" => r#"<path d="M17 3a2 2 0 0 1 2 2v15a1 1 0 0 1-1.496.868l-4.512-2.578a2 2 0 0 0-1.984 0l-4.512 2.578A1 1 0 0 1 5 20V5a2 2 0 0 1 2-2z"/>"#,
        "book-open" => r#"<path d="M12 7v14"/><path d="M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z"/>"#,
        "bot" => r#"<path d="M12 8V4H8"/><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2"/><path d="M20 14h2"/><path d="M15 13v2"/><path d="M9 13v2"/>"#,
        "brain" => r#"<path d="M12 18V5"/><path d="M15 13a4.17 4.17 0 0 1-3-4 4.17 4.17 0 0 1-3 4"/><path d="M17.598 6.5A3 3 0 1 0 12 5a3 3 0 1 0-5.598 1.5"/><path d="M17.997 5.125a4 4 0 0 1 2.526 5.77"/><path d="M18 18a4 4 0 0 0 2-7.464"/><path d="M19.967 17.483A4 4 0 1 1 12 18a4 4 0 1 1-7.967-.517"/><path d="M6 18a4 4 0 0 1-2-7.464"/><path d="M6.003 5.125a4 4 0 0 0-2.526 5.77"/>"#,
        "cable" => r#"<path d="M17 19a1 1 0 0 1-1-1v-2a2 2 0 0 1 2-2h2a2 2 0 0 1 2 2v2a1 1 0 0 1-1 1z"/><path d="M17 21v-2"/><path d="M19 14V6.5a1 1 0 0 0-7 0v11a1 1 0 0 1-7 0V10"/><path d="M21 21v-2"/><path d="M3 5V3"/><path d="M4 10a2 2 0 0 1-2-2V6a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2a2 2 0 0 1-2 2z"/><path d="M7 5V3"/>"#,
        "calendar-clock" => r#"<path d="M16 14v2.2l1.6 1"/><path d="M16 2v4"/><path d="M21 7.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h3.5"/><path d="M3 10h5"/><path d="M8 2v4"/><circle cx="16" cy="16" r="6"/>"#,
        "camera" => r#"<path d="M13.997 4a2 2 0 0 1 1.76 1.05l.486.9A2 2 0 0 0 18.003 7H20a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2h1.997a2 2 0 0 0 1.759-1.048l.489-.904A2 2 0 0 1 10.004 4z"/><circle cx="12" cy="13" r="3"/>"#,
        "check" => r#"<path d="M20 6 9 17l-5-5"/>"#,
        "check-check" => r#"<path d="M18 6 7 17l-5-5"/><path d="m22 10-7.5 7.5L13 16"/>"#,
        "chevron-down" => r#"<path d="m6 9 6 6 6-6"/>"#,
        "chevron-right" => r#"<path d="m9 18 6-6-6-6"/>"#,
        "chevron-up" => r#"<path d="m18 15-6-6-6 6"/>"#,
        "chevrons-up-down" => r#"<path d="m7 15 5 5 5-5"/><path d="m7 9 5-5 5 5"/>"#,
        "circle" => r#"<circle cx="12" cy="12" r="10"/>"#,
        "user" => r#"<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>"#,
        "circle-alert" => r#"<circle cx="12" cy="12" r="10"/><line x1="12" x2="12" y1="8" y2="12"/><line x1="12" x2="12.01" y1="16" y2="16"/>"#,
        "triangle-alert" => r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#,
        "circle-check" => r#"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"#,
        "circle-check-big" => r#"<path d="M21.801 10A10 10 0 1 1 17 3.335"/><path d="m9 11 3 3L22 4"/>"#,
        "circle-dashed" => r#"<path d="M10.1 2.182a10 10 0 0 1 3.8 0"/><path d="M13.9 21.818a10 10 0 0 1-3.8 0"/><path d="M17.609 3.721a10 10 0 0 1 2.69 2.7"/><path d="M2.182 13.9a10 10 0 0 1 0-3.8"/><path d="M20.279 17.609a10 10 0 0 1-2.7 2.69"/><path d="M21.818 10.1a10 10 0 0 1 0 3.8"/><path d="M3.721 6.391a10 10 0 0 1 2.7-2.69"/><path d="M6.391 20.279a10 10 0 0 1-2.69-2.7"/>"#,
        "circle-dot" => r#"<circle cx="12" cy="12" r="10"/><circle cx="12" cy="12" r="1"/>"#,
        "clock" => r#"<path d="M12 6v6l4 2"/><circle cx="12" cy="12" r="10"/>"#,
        "clock-fading" => r#"<path d="M12 2a10 10 0 0 1 7.38 16.75"/><path d="M12 6v6l4 2"/><path d="M2.5 8.875a10 10 0 0 0-.5 3"/><path d="M2.83 16a10 10 0 0 0 2.43 3.4"/><path d="M4.636 5.235a10 10 0 0 1 .891-.857"/><path d="M8.644 21.42a10 10 0 0 0 7.631-.38"/>"#,
        "code" => r#"<path d="m16 18 6-6-6-6"/><path d="m8 6-6 6 6 6"/>"#,
        "code-xml" => r#"<path d="m18 16 4-4-4-4"/><path d="m6 8-4 4 4 4"/><path d="m14.5 4-5 16"/>"#,
        "table-2" => r#"<path d="M9 3H5a2 2 0 0 0-2 2v4m6-6h10a2 2 0 0 1 2 2v4M9 3v18m0 0h10a2 2 0 0 0 2-2V9M9 21H5a2 2 0 0 1-2-2V9m0 0h18"/>"#,
        "at-sign" => r#"<circle cx="12" cy="12" r="4"/><path d="M16 8v5a3 3 0 0 0 6 0v-1a10 10 0 1 0-4 8"/>"#,
        "box" => r#"<path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/>"#,
        "copy" => r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#,
        "database" => r#"<ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5V19A9 3 0 0 0 21 19V5"/><path d="M3 12A9 3 0 0 0 21 12"/>"#,
        "download" => r#"<path d="M12 15V3"/><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m7 10 5 5 5-5"/>"#,
        "message-square-plus" => r#"<path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/><path d="M12 8v6"/><path d="M9 11h6"/>"#,
        "ellipsis" => r#"<circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/>"#,
        "ellipsis-vertical" => r#"<circle cx="12" cy="12" r="1"/><circle cx="12" cy="5" r="1"/><circle cx="12" cy="19" r="1"/>"#,
        "external-link" => r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#,
        "eye" => r#"<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>"#,
        "eye-off" => r#"<path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49"/><path d="M14.084 14.158a3 3 0 0 1-4.242-4.242"/><path d="M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143"/><path d="m2 2 20 20"/>"#,
        "file" => r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/>"#,
        "file-diff" => r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M9 10h6"/><path d="M12 13V7"/><path d="M9 17h6"/>"#,
        "file-plus-minus" => r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M9 10h6"/><path d="M12 13V7"/><path d="M9 17h6"/>"#,
        "file-search" => r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><circle cx="11.5" cy="14.5" r="2.5"/><path d="M13.3 16.3 15 18"/>"#,
        "file-text" => r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"#,
        "filter" => r#"<path d="M10 20a1 1 0 0 0 .553.895l2 1A1 1 0 0 0 14 21v-7a2 2 0 0 1 .517-1.341L21.74 4.67A1 1 0 0 0 21 3H3a1 1 0 0 0-.742 1.67l7.225 7.989A2 2 0 0 1 10 14z"/>"#,
        "folder" => r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#,
        "folder-closed" => r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/><path d="M2 10h20"/>"#,
        "folder-open" => r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#,
        "folder-plus" => r#"<path d="M12 10v6"/><path d="M9 13h6"/><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#,
        "gauge" => r#"<path d="m12 14 4-4"/><path d="M3.34 19a10 10 0 1 1 17.32 0"/>"#,
        "cloud-upload" => r#"<path d="M12 13v8"/><path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242"/><path d="m8 17 4-4 4 4"/>"#,
        "cloud-download" => r#"<path d="M12 13v8l-4-4"/><path d="m12 21 4-4"/><path d="M4.393 15.269A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.436 8.284"/>"#,
        "git-branch-plus" => r#"<path d="M6 3v12"/><path d="M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6z"/><path d="M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z"/><path d="M15 6a9 9 0 0 0-9 9"/><path d="M18 15v6"/><path d="M21 18h-6"/>"#,
        "git-branch" => r#"<path d="M15 6a9 9 0 0 0-9 9V3"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/>"#,
        "git-commit" => r#"<circle cx="12" cy="12" r="3"/><line x1="3" x2="9" y1="12" y2="12"/><line x1="15" x2="21" y1="12" y2="12"/>"#,
        "git-fork" => r#"<circle cx="12" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><circle cx="18" cy="6" r="3"/><path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9"/><path d="M12 12v3"/>"#,
        "git-pull-request" => r#"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M13 6h3a2 2 0 0 1 2 2v7"/><line x1="6" x2="6" y1="9" y2="21"/>"#,
        "radio-tower" => r#"<path d="M4.9 16.1C1 12.2 1 5.8 4.9 1.9"/><path d="M7.8 4.7a6.14 6.14 0 0 0-.8 7.5"/><circle cx="12" cy="9" r="2"/><path d="M16.2 4.8c2 2 2.26 5.11.8 7.47"/><path d="M19.1 1.9a9.96 9.96 0 0 1 0 14.1"/><path d="M9.5 18h5"/><path d="m8 22 4-11 4 11"/>"#,
        "unlink-2" => r#"<path d="M15 7h2a5 5 0 0 1 0 10h-2m-6 0H7A5 5 0 0 1 7 7h2"/>"#,
        // The Electron app's own (`ScreenRotationIcon.tsx`, `PreviewUnreachable.tsx`).
        "screen-rotation" => r#"<rect x="7.25" y="7.25" width="9.5" height="9.5" rx="1.4" transform="rotate(-45 12 12)"/><path d="M12.5 2a10 10 0 0 1 8.4 5.4"/><path d="M20.8 3.5v4h-4"/><path d="M11.5 22a10 10 0 0 1-8.4-5.4"/><path d="M3.2 20.5v-4h4"/>"#,
        "page-broken" => r#"<g transform="scale(.375)" stroke-width="2.5"><path stroke-linejoin="miter" d="M16 12H48V52H16Z"/><path d="M22 22H42M22 30H36M22 38H40"/><path d="M52 8 12 56"/></g>"#,
        // The lower corners of a page that can be pulled.
        "corner-left" => r#"<path d="M2 6 18 22"/><path d="M2 14 10 22"/>"#,
        "corner-right" => r#"<path d="M22 6 6 22"/><path d="M22 14 14 22"/>"#,
        "github" => r#"<path transform="scale(1.5)" fill="currentColor" stroke="none" fill-rule="evenodd" d="M8 0C3.58 0 0 3.58 0 8C0 11.54 2.29 14.53 5.47 15.59C5.87 15.66 6.02 15.42 6.02 15.21C6.02 15.02 6.01 14.39 6.01 13.72C4 14.09 3.48 13.23 3.32 12.78C3.23 12.55 2.84 11.84 2.5 11.65C2.22 11.5 1.82 11.13 2.49 11.12C3.12 11.11 3.57 11.7 3.72 11.94C4.44 13.15 5.59 12.81 6.05 12.6C6.12 12.08 6.33 11.73 6.56 11.53C4.78 11.33 2.92 10.64 2.92 7.58C2.92 6.71 3.23 5.99 3.74 5.43C3.66 5.23 3.38 4.41 3.82 3.31C3.82 3.31 4.49 3.1 6.02 4.13C6.66 3.95 7.34 3.86 8.02 3.86C8.7 3.86 9.38 3.95 10.02 4.13C11.55 3.09 12.22 3.31 12.22 3.31C12.66 4.41 12.38 5.23 12.3 5.43C12.81 5.99 13.12 6.7 13.12 7.58C13.12 10.65 11.25 11.33 9.47 11.53C9.76 11.78 10.01 12.26 10.01 13.01C10.01 14.08 10 14.94 10 15.21C10 15.42 10.15 15.67 10.55 15.59C13.71 14.53 16 11.53 16 8C16 3.58 12.42 0 8 0Z"/>"#,
        "lightbulb" => r#"<path d="M15 14c.2-1 .7-1.7 1.5-2.5 1-.9 1.5-2.2 1.5-3.5A6 6 0 0 0 6 8c0 1 .2 2.2 1.5 3.5.7.7 1.3 1.5 1.5 2.5"/><path d="M9 18h6"/><path d="M10 22h4"/>"#,
        "message-square-warning" => r#"<path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/><path d="M12 15h.01"/><path d="M12 7v4"/>"#,
        "octagon-alert" => r#"<path d="M12 16h.01"/><path d="M12 8v4"/><path d="M15.312 2a2 2 0 0 1 1.414.586l4.688 4.688A2 2 0 0 1 22 8.688v6.624a2 2 0 0 1-.586 1.414l-4.688 4.688a2 2 0 0 1-1.414.586H8.688a2 2 0 0 1-1.414-.586l-4.688-4.688A2 2 0 0 1 2 15.312V8.688a2 2 0 0 1 .586-1.414l4.688-4.688A2 2 0 0 1 8.688 2z"/>"#,
        "globe" => r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#,
        "hard-drive" => r#"<path d="M10 16h.01"/><path d="M2.212 11.577a2 2 0 0 0-.212.896V18a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-5.527a2 2 0 0 0-.212-.896L18.55 5.11A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><path d="M21.946 12.013H2.054"/><path d="M6 16h.01"/>"#,
        "history" => r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/>"#,
        "home" => r#"<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
        "image" => r#"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#,
        "info" => r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#,
        "key-round" => r#"<path d="M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4z"/><circle cx="16.5" cy="7.5" r=".5" fill="currentColor"/>"#,
        "keyboard" => r#"<path d="M10 8h.01"/><path d="M12 12h.01"/><path d="M14 8h.01"/><path d="M16 12h.01"/><path d="M18 8h.01"/><path d="M6 8h.01"/><path d="M7 16h10"/><path d="M8 12h.01"/><rect width="20" height="16" x="2" y="4" rx="2"/>"#,
        "layers" => r#"<path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z"/><path d="M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12"/><path d="M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17"/>"#,
        "layout-dashboard" => r#"<rect width="7" height="9" x="3" y="3" rx="1"/><rect width="7" height="5" x="14" y="3" rx="1"/><rect width="7" height="9" x="14" y="12" rx="1"/><rect width="7" height="5" x="3" y="16" rx="1"/>"#,
        "layout-grid" => r#"<rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/>"#,
        "leaf" => r#"<path d="M11 20A7 7 0 0 1 9.8 6.1C15.5 5 17 4.48 19 2c1 2 2 4.18 2 8 0 5.5-4.78 10-10 10Z"/><path d="M2 21c0-3 1.85-5.36 5.08-6C9.5 14.52 12 13 13 12"/>"#,
        "link" => r#"<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>"#,
        "list" => r#"<path d="M3 5h.01"/><path d="M3 12h.01"/><path d="M3 19h.01"/><path d="M8 5h13"/><path d="M8 12h13"/><path d="M8 19h13"/>"#,
        "list-checks" => r#"<path d="M13 5h8"/><path d="M13 12h8"/><path d="M13 19h8"/><path d="m3 17 2 2 4-4"/><path d="m3 7 2 2 4-4"/>"#,
        "loader-circle" => r#"<path d="M21 12a9 9 0 1 1-6.219-8.56"/>"#,
        "lock" => r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#,
        "lock-open" => r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 9.9-1"/>"#,
        "maximize" => r#"<path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/>"#,
        "message-square" => r#"<path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/>"#,
        "minus" => r#"<path d="M5 12h14"/>"#,
        "monitor" => r#"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"#,
        "monitor-smartphone" => r#"<path d="M18 8V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h8"/><path d="M10 19v-3.96 3.15"/><path d="M7 19h5"/><rect width="6" height="10" x="16" y="12" rx="2"/>"#,
        "moon" => r#"<path d="M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401"/>"#,
        "moon-star" => r#"<path d="M18 5h4"/><path d="M20 3v4"/><path d="M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401"/>"#,
        "notebook" => r#"<path d="M2 6h4"/><path d="M2 10h4"/><path d="M2 14h4"/><path d="M2 18h4"/><rect width="16" height="20" x="4" y="2" rx="2"/><path d="M16 2v20"/>"#,
        "package" => r#"<path d="M11 21.73a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73z"/><path d="M12 22V12"/><polyline points="3.29 7 12 12 20.71 7"/><path d="m7.5 4.27 9 5.15"/>"#,
        "paintbrush" => r#"<path d="m14.622 17.897-10.68-2.913"/><path d="M18.376 2.622a1 1 0 1 1 3.002 3.002L17.36 9.643a.5.5 0 0 0 0 .707l.944.944a2.41 2.41 0 0 1 0 3.408l-.944.944a.5.5 0 0 1-.707 0L8.354 7.348a.5.5 0 0 1 0-.707l.944-.944a2.41 2.41 0 0 1 3.408 0l.944.944a.5.5 0 0 0 .707 0z"/><path d="M9 8c-1.804 2.71-3.97 3.46-6.583 3.948a.507.507 0 0 0-.302.819l7.32 8.883a1 1 0 0 0 1.185.204C12.735 20.405 16 16.792 16 15"/>"#,
        "palette" => r#"<path d="M12 22a1 1 0 0 1 0-20 10 9 0 0 1 10 9 5 5 0 0 1-5 5h-2.25a1.75 1.75 0 0 0-1.4 2.8l.3.4a1.75 1.75 0 0 1-1.4 2.8z"/><circle cx="13.5" cy="6.5" r=".5" fill="currentColor"/><circle cx="17.5" cy="10.5" r=".5" fill="currentColor"/><circle cx="6.5" cy="12.5" r=".5" fill="currentColor"/><circle cx="8.5" cy="7.5" r=".5" fill="currentColor"/>"#,
        "panel-left" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/>"#,
        "panel-left-close" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="m16 15-3-3 3-3"/>"#,
        "panel-left-open" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="m14 9 3 3-3 3"/>"#,
        "panel-right" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M15 3v18"/>"#,
        "paperclip" => r#"<path d="m16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.379 8.551a6 6 0 1 0 8.485 8.485l8.379-8.551"/>"#,
        "pencil" => r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"#,
        "pin" => r#"<path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>"#,
        "play" => r#"<path d="M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z"/>"#,
        "plug" => r#"<path d="M12 22v-5"/><path d="M15 8V2"/><path d="M17 8a1 1 0 0 1 1 1v4a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1z"/><path d="M9 8V2"/>"#,
        "plug-zap" => r#"<path d="M6.3 20.3a2.4 2.4 0 0 0 3.4 0L12 18l-6-6-2.3 2.3a2.4 2.4 0 0 0 0 3.4Z"/><path d="m2 22 3-3"/><path d="M7.5 13.5 10 11"/><path d="M10.5 16.5 13 14"/><path d="m18 3-4 4h6l-4 4"/>"#,
        "plus" => r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#,
        "power" => r#"<path d="M12 2v10"/><path d="M18.4 6.6a9 9 0 1 1-12.77.04"/>"#,
        "refresh-cw" => r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#,
        "rocket" => r#"<path d="M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09z"/><path d="m12 15-3-3a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.35 22.35 0 0 1-4 2z"/><path d="M9 12H4s.55-3.03 2-4c1.62-1.08 5 0 5 0"/><path d="M12 15v5s3.03-.55 4-2c1.08-1.62 0-5 0-5"/>"#,
        "rotate-ccw" => r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#,
        "rotate-cw" => r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>"#,
        "scroll-text" => r#"<path d="M15 12h-5"/><path d="M15 8h-5"/><path d="M19 17V5a2 2 0 0 0-2-2H4"/><path d="M8 21h12a2 2 0 0 0 2-2v-1a1 1 0 0 0-1-1H11a1 1 0 0 0-1 1v1a2 2 0 1 1-4 0V5a2 2 0 1 0-4 0v2a1 1 0 0 0 1 1h3"/>"#,
        "search" => r#"<path d="m21 21-4.34-4.34"/><circle cx="11" cy="11" r="8"/>"#,
        "server" => r#"<rect width="20" height="8" x="2" y="2" rx="2" ry="2"/><rect width="20" height="8" x="2" y="14" rx="2" ry="2"/><line x1="6" x2="6.01" y1="6" y2="6"/><line x1="6" x2="6.01" y1="18" y2="18"/>"#,
        "settings" => r#"<path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/><circle cx="12" cy="12" r="3"/>"#,
        "settings-2" => r#"<path d="M14 17H5"/><path d="M19 7h-9"/><circle cx="17" cy="17" r="3"/><circle cx="7" cy="7" r="3"/>"#,
        "shield" => r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#,
        "sliders-horizontal" => r#"<path d="M10 5H3"/><path d="M12 19H3"/><path d="M14 3v4"/><path d="M16 17v4"/><path d="M21 12h-9"/><path d="M21 19h-5"/><path d="M21 5h-7"/><path d="M8 10v4"/><path d="M8 12H3"/>"#,
        "sparkles" => r#"<path d="M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z"/><path d="M20 2v4"/><path d="M22 4h-4"/><circle cx="4" cy="20" r="2"/>"#,
        "square" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/>"#,
        "square-check" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="m9 12 2 2 4-4"/>"#,
        "square-pen" => r#"<path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"/>"#,
        "star" => r#"<path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z"/>"#,
        "star-off" => r#"<path d="m10.344 4.688 1.181-2.393a.53.53 0 0 1 .95 0l2.31 4.679a2.12 2.12 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.237 3.152"/><path d="m17.945 17.945.43 2.505a.53.53 0 0 1-.771.56l-4.618-2.428a2.12 2.12 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.12 2.12 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a8 8 0 0 0 .4-.099"/><path d="m2 2 20 20"/>"#,
        "sun" => r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#,
        "sun-moon" => r#"<path d="M12 2v2"/><path d="M14.837 16.385a6 6 0 1 1-7.223-7.222c.624-.147.97.66.715 1.248a4 4 0 0 0 5.26 5.259c.589-.255 1.396.09 1.248.715"/><path d="M16 12a4 4 0 0 0-4-4"/><path d="m19 5-1.256 1.256"/><path d="M20 12h2"/>"#,
        "terminal" => r#"<path d="M12 19h8"/><path d="m4 17 6-6-6-6"/>"#,
        "trash" => r#"<path d="M10 11v6"/><path d="M14 11v6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#,
        "trending-down" => r#"<path d="M16 17h6v-6"/><path d="m22 17-8.5-8.5-5 5L2 7"/>"#,
        "trending-up" => r#"<path d="M16 7h6v6"/><path d="m22 7-8.5 8.5-5-5L2 17"/>"#,
        "undo-2" => r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"/>"#,
        "upload" => r#"<path d="M12 3v12"/><path d="m17 8-5-5-5 5"/><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/>"#,
        "workflow" => r#"<rect width="8" height="8" x="3" y="3" rx="2"/><path d="M7 11v4a2 2 0 0 0 2 2h4"/><rect width="8" height="8" x="13" y="13" rx="2"/>"#,
        "wrench" => r#"<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z"/>"#,
        "x" => r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#,
        "zap" => r#"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>"#,
        "list-filter" => r#"<path d="M2 5h20"/><path d="M6 12h12"/><path d="M9 19h6"/>"#,
        "square-split-horizontal" => r#"<path d="M8 19H5c-1 0-2-1-2-2V7c0-1 1-2 2-2h3"/><path d="M16 5h3c1 0 2 1 2 2v10c0 1-1 2-2 2h-3"/><path d="M12 4v16"/>"#,
        "square-split-vertical" => r#"<path d="M5 8V5c0-1 1-2 2-2h10c1 0 2 1 2 2v3"/><path d="M19 16v3c0 1-1 2-2 2H7c-1 0-2-1-2-2v-3"/><path d="M4 12h16"/>"#,
        "square-terminal" => r#"<path d="m7 11 2-2-2-2"/><path d="M11 13h4"/><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/>"#,
        "chart-column" => r#"<path d="M3 3v16a2 2 0 0 0 2 2h16"/><path d="M18 17V9"/><path d="M13 17V5"/><path d="M8 17v-3"/>"#,
        "arrow-down" => r#"<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>"#,
        "corner-down-left" => r#"<path d="M20 4v7a4 4 0 0 1-4 4H4"/><path d="m9 10-5 5 5 5"/>"#,
        "file-pen" => r#"<path d="M12.659 22H18a2 2 0 0 0 2-2V8a2.4 2.4 0 0 0-.706-1.706l-3.588-3.588A2.4 2.4 0 0 0 14 2H6a2 2 0 0 0-2 2v9.34"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="M10.378 12.622a1 1 0 0 1 3 3.003L8.36 20.637a2 2 0 0 1-.854.506l-2.867.837a.5.5 0 0 1-.62-.62l.836-2.869a2 2 0 0 1 .506-.853z"/>"#,
        "files" => r#"<path d="M15 2h-4a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h8a2 2 0 0 0 2-2V8"/><path d="M16.706 2.706A2.4 2.4 0 0 0 15 2v5a1 1 0 0 0 1 1h5a2.4 2.4 0 0 0-.706-1.706z"/><path d="M5 7a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h8a2 2 0 0 0 1.732-1"/>"#,
        "list-tree" => r#"<path d="M8 5h13"/><path d="M13 12h8"/><path d="M13 19h8"/><path d="M3 10a2 2 0 0 0 2 2h3"/><path d="M3 5v12a2 2 0 0 0 2 2h3"/>"#,
        "folder-tree" => r#"<path d="M20 10a1 1 0 0 0 1-1V6a1 1 0 0 0-1-1h-2.5a1 1 0 0 1-.8-.4l-.9-1.2A1 1 0 0 0 15 3h-2a1 1 0 0 0-1 1v5a1 1 0 0 0 1 1Z"/><path d="M20 21a1 1 0 0 0 1-1v-3a1 1 0 0 0-1-1h-2.9a1 1 0 0 1-.88-.55l-.42-.85a1 1 0 0 0-.92-.6H13a1 1 0 0 0-1 1v5a1 1 0 0 0 1 1Z"/><path d="M3 5a2 2 0 0 0 2 2h3"/><path d="M3 3v13a2 2 0 0 0 2 2h3"/>"#,
        "folder-git-2" => r#"<path d="M18 19a5 5 0 0 1-5-5v8"/><path d="M9 20H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H20a2 2 0 0 1 2 2v5"/><circle cx="13" cy="12" r="2"/><circle cx="20" cy="19" r="2"/>"#,
        "pin-off" => r#"<path d="M12 17v5"/><path d="M15 9.34V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H7.89"/><path d="m2 2 20 20"/><path d="M9 9v1.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h11"/>"#,
        "mail-open" => r#"<path d="M21.2 8.4c.5.38.8.97.8 1.6v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V10a2 2 0 0 1 .8-1.6l8-6a2 2 0 0 1 2.4 0l8 6Z"/><path d="m22 10-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 10"/>"#,
        "timer" => r#"<line x1="10" x2="14" y1="2" y2="2"/><line x1="12" x2="15" y1="14" y2="11"/><circle cx="12" cy="14" r="8"/>"#,
        "hash" => r#"<line x1="4" x2="20" y1="9" y2="9"/><line x1="4" x2="20" y1="15" y2="15"/><line x1="10" x2="8" y1="3" y2="21"/><line x1="16" x2="14" y1="3" y2="21"/>"#,
        "split" => r#"<path d="M16 3h5v5"/><path d="M8 3H3v5"/><path d="M12 22v-8.3a4 4 0 0 0-1.172-2.872L3 3"/><path d="m15 9 6-6"/>"#,
        "message-circle" => r#"<path d="M2.992 16.342a2 2 0 0 1 .094 1.167l-1.065 3.29a1 1 0 0 0 1.236 1.168l3.413-.998a2 2 0 0 1 1.099.092 10 10 0 1 0-4.777-4.719"/>"#,
        "circle-question-mark" => r#"<circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>"#,
        "book-marked" => r#"<path d="M10 2v8l3-3 3 3V2"/><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H19a1 1 0 0 1 1 1v18a1 1 0 0 1-1 1H6.5a1 1 0 0 1 0-5H20"/>"#,
        "file-code" => r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="M10 12.5 8 15l2 2.5"/><path d="m14 12.5 2 2.5-2 2.5"/>"#,
        "folder-search" => r#"<path d="M10.7 20H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H20a2 2 0 0 1 2 2v4.1"/><path d="m21 21-1.9-1.9"/><circle cx="17" cy="17" r="3"/>"#,
        "panel-bottom" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 15h18"/>"#,
        "arrow-down-to-line" => r#"<path d="M12 17V3"/><path d="m6 11 6 6 6-6"/><path d="M19 21H5"/>"#,
        "clock-3" => r#"<path d="M12 6v6h4"/><circle cx="12" cy="12" r="10"/>"#,
        "minimize-2" => r#"<path d="m14 10 7-7"/><path d="M20 10h-6V4"/><path d="m3 21 7-7"/><path d="M4 14h6v6"/>"#,
        "circle-stop" => r#"<circle cx="12" cy="12" r="10"/><rect x="9" y="9" width="6" height="6" rx="1"/>"#,
        "quote" => r#"<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/><path d="M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/>"#,
        "text-align-start" => r#"<path d="M21 5H3"/><path d="M15 12H3"/><path d="M17 19H3"/>"#,
        "layout-list" => r#"<rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/><path d="M14 4h7"/><path d="M14 9h7"/><path d="M14 15h7"/><path d="M14 20h7"/>"#,
        "square-menu" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 8h10"/><path d="M7 12h10"/><path d="M7 16h10"/>"#,
        "notebook-tabs" => r#"<path d="M2 6h4"/><path d="M2 10h4"/><path d="M2 14h4"/><path d="M2 18h4"/><rect width="16" height="20" x="4" y="2" rx="2"/><path d="M15 2v20"/><path d="M15 7h5"/><path d="M15 12h5"/><path d="M15 17h5"/>"#,
        "text-wrap" => r#"<path d="m16 16-3 3 3 3"/><path d="M3 12h14.5a1 1 0 0 1 0 7H13"/><path d="M3 19h6"/><path d="M3 5h18"/>"#,
        "git-commit-horizontal" => r#"<circle cx="12" cy="12" r="3"/><line x1="3" x2="9" y1="12" y2="12"/><line x1="15" x2="21" y1="12" y2="12"/>"#,
        "earth" => r#"<path d="M21.54 15H17a2 2 0 0 0-2 2v4.54"/><path d="M7 3.34V5a3 3 0 0 0 3 3a2 2 0 0 1 2 2c0 1.1.9 2 2 2a2 2 0 0 0 2-2c0-1.1.9-2 2-2h3.17"/><path d="M11 21.95V18a2 2 0 0 0-2-2a2 2 0 0 1-2-2v-1a2 2 0 0 0-2-2H2.05"/><circle cx="12" cy="12" r="10"/>"#,
        "git-pull-request-arrow" => r#"<circle cx="5" cy="6" r="3"/><path d="M5 9v12"/><circle cx="19" cy="18" r="3"/><path d="m15 9-3-3 3-3"/><path d="M12 6h5a2 2 0 0 1 2 2v7"/>"#,
        "maximize-2" => r#"<path d="M15 3h6v6"/><path d="m21 3-7 7"/><path d="m3 21 7-7"/><path d="M9 21H3v-6"/>"#,
        "shrink" => r#"<path d="m15 15 6 6m-6-6v4.8m0-4.8h4.8"/><path d="M9 19.8V15m0 0H4.2M9 15l-6 6"/><path d="M15 4.2V9m0 0h4.8M15 9l6-6"/><path d="M9 4.2V9m0 0H4.2M9 9 3 3"/>"#,
        "expand" => r#"<path d="m15 15 6 6"/><path d="m15 9 6-6"/><path d="M21 16v5h-5"/><path d="M21 8V3h-5"/><path d="M3 16v5h5"/><path d="m3 21 6-6"/><path d="M3 8V3h5"/><path d="M9 9 3 3"/>"#,
        "chevrons-down-up" => r#"<path d="m7 20 5-5 5 5"/><path d="m7 4 5 5 5-5"/>"#,
        "list-collapse" => r#"<path d="M10 5h11"/><path d="M10 12h11"/><path d="M10 19h11"/><path d="m3 10 3-3-3-3"/><path d="m3 20 3-3-3-3"/>"#,
        // Polaris's own Home mark (the Electron sidebar's), not a Lucide icon.
        "home-tiles" => r#"<rect x="3" y="3" width="10" height="8" rx="2"/><rect x="15" y="3" width="6" height="8" rx="2"/><rect x="3" y="13" width="6" height="8" rx="2"/><rect x="11" y="13" width="10" height="8" rx="2"/>"#,
        "chart-no-axes-column" => r#"<path d="M5 21v-6"/><path d="M12 21V3"/><path d="M19 21V9"/>"#,
        "panels-top-left" => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 9h18"/><path d="M9 21V9"/>"#,
        "link-2" => r#"<path d="M9 17H7A5 5 0 0 1 7 7h2"/><path d="M15 7h2a5 5 0 1 1 0 10h-2"/><line x1="8" x2="16" y1="12" y2="12"/>"#,
        "scan-search" => r#"<path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/><circle cx="12" cy="12" r="3"/><path d="m16 16-1.9-1.9"/>"#,
        "arrow-up-down" => r#"<path d="m21 16-4 4-4-4"/><path d="M17 20V4"/><path d="m3 8 4-4 4 4"/><path d="M7 4v16"/>"#,
        "funnel" => r#"<path d="M10 20a1 1 0 0 0 .553.895l2 1A1 1 0 0 0 14 21v-7a2 2 0 0 1 .517-1.341L21.74 4.67A1 1 0 0 0 21 3H3a1 1 0 0 0-.742 1.67l7.225 7.989A2 2 0 0 1 10 14z"/>"#,
        "circle-plus" => r#"<circle cx="12" cy="12" r="10"/><path d="M8 12h8"/><path d="M12 8v8"/>"#,
        "text-search" => r#"<path d="M21 5H3"/><path d="M10 12H3"/><path d="M10 19H3"/><circle cx="17" cy="15" r="3"/><path d="m21 19-1.9-1.9"/>"#,
        "snap-shot" => r#"<path d="M8 3H6a3 3 0 0 0-3 3v2M16 3h2a3 3 0 0 1 3 3v2M21 16v2a3 3 0 0 1-3 3h-2M8 21H6a3 3 0 0 1-3-3v-2"/><rect width="10" height="8" x="7" y="8" rx="2"/><circle cx="12" cy="12" r="1.5"/>"#,
        "user-round" => r#"<circle cx="12" cy="8" r="5"/><path d="M20 21a8 8 0 0 0-16 0"/>"#,
        "messages-square" => r#"<path d="M16 10a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 14.286V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2z"/><path d="M20 9a2 2 0 0 1 2 2v10.286a.71.71 0 0 1-1.212.502l-2.202-2.202A2 2 0 0 0 17.172 19H10a2 2 0 0 1-2-2v-1"/>"#,
        "redo-2" => r#"<path d="m15 14 5-5-5-5"/><path d="M20 9H9.5A5.5 5.5 0 0 0 4 14.5A5.5 5.5 0 0 0 9.5 20H13"/>"#,
        "flask-conical" => r#"<path d="M14 2v6a2 2 0 0 0 .245.96l5.51 10.08A2 2 0 0 1 18 22H6a2 2 0 0 1-1.755-2.96l5.51-10.08A2 2 0 0 0 10 8V2"/><path d="M6.453 15h11.094"/><path d="M8.5 2h7"/>"#,
        "bug" => r#"<path d="M12 20v-9"/><path d="M14 7a4 4 0 0 1 4 4v3a6 6 0 0 1-12 0v-3a4 4 0 0 1 4-4z"/><path d="M14.12 3.88 16 2"/><path d="M21 21a4 4 0 0 0-3.81-4"/><path d="M21 5a4 4 0 0 1-3.55 3.97"/><path d="M22 13h-4"/><path d="M3 21a4 4 0 0 1 3.81-4"/><path d="M3 5a4 4 0 0 0 3.55 3.97"/><path d="M6 13H2"/><path d="m8 2 1.88 1.88"/><path d="M9 7.13V6a3 3 0 1 1 6 0v1.13"/>"#,
        "hammer" => r#"<path d="m15 12-9.373 9.373a1 1 0 0 1-3.001-3L12 9"/><path d="m18 15 4-4"/><path d="m21.5 11.5-1.914-1.914A2 2 0 0 1 19 8.172v-.344a2 2 0 0 0-.586-1.414l-1.657-1.657A6 6 0 0 0 12.516 3H9l1.243 1.243A6 6 0 0 1 12 8.485V10l2 2h1.172a2 2 0 0 1 1.414.586L18.5 14.5"/>"#,
        "reply" => r#"<path d="M20 18v-2a4 4 0 0 0-4-4H4"/><path d="m9 17-5-5 5-5"/>"#,
        "copy-plus" => r#"<line x1="15" x2="15" y1="12" y2="18"/><line x1="12" x2="18" y1="15" y2="15"/><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#,
        "grip-vertical" => r#"<circle cx="9" cy="12" r="1"/><circle cx="9" cy="5" r="1"/><circle cx="9" cy="19" r="1"/><circle cx="15" cy="12" r="1"/><circle cx="15" cy="5" r="1"/><circle cx="15" cy="19" r="1"/>"#,
        "list-ordered" => r#"<path d="M11 5h10"/><path d="M11 12h10"/><path d="M11 19h10"/><path d="M4 4h1v5"/><path d="M4 9h2"/><path d="M6.5 20H3.4c0-1 2.6-1.925 2.6-3.5a1.5 1.5 0 0 0-2.6-1.02"/>"#,
        "list-todo" => r#"<path d="M13 5h8"/><path d="M13 12h8"/><path d="M13 19h8"/><path d="m3 17 2 2 4-4"/><rect x="3" y="4" width="6" height="6" rx="1"/>"#,
        "list-plus" => r#"<path d="M16 5H3"/><path d="M11 12H3"/><path d="M16 19H3"/><path d="M18 9v6"/><path d="M21 12h-6"/>"#,
        "corner-up-right" => r#"<path d="m15 14 5-5-5-5"/><path d="M4 20v-7a4 4 0 0 1 4-4h12"/>"#,
        "message-circle-question-mark" => r#"<path d="M2.992 16.342a2 2 0 0 1 .094 1.167l-1.065 3.29a1 1 0 0 0 1.236 1.168l3.413-.998a2 2 0 0 1 1.099.092 10 10 0 1 0-4.777-4.719"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>"#,
        "chevron-left" => r#"<path d="m15 18-6-6 6-6"/>"#,
        "pencil-ruler" => r#"<path d="M13 7 8.7 2.7a2.41 2.41 0 0 0-3.4 0L2.7 5.3a2.41 2.41 0 0 0 0 3.4L7 13"/><path d="m8 6 2-2"/><path d="m18 16 2-2"/><path d="m17 11 4.3 4.3c.94.94.94 2.46 0 3.4l-2.6 2.6c-.94.94-2.46.94-3.4 0L11 17"/><path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"#,
        "shield-question-mark" => r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="M9.1 9a3 3 0 0 1 5.82 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>"#,
        _ => return None,
    })
}

/// The Polaris mark: the green star, or its pale twin for dark artwork.
pub fn logo(size: f32, on_art: bool) -> Vector {
    let doc: &'static [u8] = if on_art { include_bytes!("../assets/logo-light.svg") } else { include_bytes!("../assets/logo.svg") };
    coloured(doc, size, Color::BLACK)
}

/// The ✦ beside "Polaris" at the top of the sidebar, as in the Electron app.
pub fn sparkle(size: f32, color: Color) -> Vector {
    mono(include_bytes!("../assets/sparkle.svg"), size, color)
}

/// An agent's own logo, as the Electron app draws it.
pub fn provider_logo<'a, M: 'a>(provider: &str, size: f32, t: crate::theme::Tokens) -> Element<'a, M> {
    let ink = t.foreground;
    match provider {
        "claude" => coloured(include_bytes!("../assets/providers/claude.svg"), size, ink).into(),
        "codex" | "openai" => mono(include_bytes!("../assets/providers/openai.svg"), size, ink).into(),
        "opencode" if t.dark => coloured(include_bytes!("../assets/providers/opencode-dark.svg"), size, ink).into(),
        "opencode" => coloured(include_bytes!("../assets/providers/opencode-light.svg"), size, ink).into(),
        "cursor" => mono(include_bytes!("../assets/providers/cursor.svg"), size, ink).into(),
        "grok" => mono(include_bytes!("../assets/models/grok.svg"), size, ink).into(),
        "pi" => mono(include_bytes!("../assets/providers/pi.svg"), size, ink).into(),
        "acp" => icon("plug", size, ink).into(),
        _ => Element::new(Bitmap { bytes: include_bytes!("../assets/providers/antigravity.png"), size }),
    }
}

/// A model maker's logo (`catalog::model_logo`, files from Lobe Icons: `assets/models/NOTICE.md`).
/// One-colour logos take the text colour.
pub fn model_logo<'a, M: 'a>(logo: &str, size: f32, t: crate::theme::Tokens) -> Option<Element<'a, M>> {
    let (doc, one_colour): (&'static [u8], bool) = match logo {
        "gemini" => (include_bytes!("../assets/models/gemini-color.svg"), false),
        "gemma" => (include_bytes!("../assets/models/gemma-color.svg"), false),
        "deepseek" => (include_bytes!("../assets/models/deepseek-color.svg"), false),
        "grok" => (include_bytes!("../assets/models/grok.svg"), true),
        "mistral" => (include_bytes!("../assets/models/mistral-color.svg"), false),
        "qwen" => (include_bytes!("../assets/models/qwen-color.svg"), false),
        "kimi" => (include_bytes!("../assets/models/kimi-color.svg"), false),
        "zhipu" => (include_bytes!("../assets/models/zhipu-color.svg"), false),
        "meta" => (include_bytes!("../assets/models/meta-color.svg"), false),
        "nvidia" => (include_bytes!("../assets/models/nvidia-color.svg"), false),
        "minimax" => (include_bytes!("../assets/models/minimax-color.svg"), false),
        "xiaomimimo" => (include_bytes!("../assets/models/xiaomimimo.svg"), true),
        "hunyuan" => (include_bytes!("../assets/models/hunyuan-color.svg"), false),
        "openrouter" => (include_bytes!("../assets/models/openrouter.svg"), true),
        "ollama" => (include_bytes!("../assets/models/ollama.svg"), true),
        "groq" => (include_bytes!("../assets/models/groq.svg"), true),
        "cohere" => (include_bytes!("../assets/models/cohere-color.svg"), false),
        "perplexity" => (include_bytes!("../assets/models/perplexity-color.svg"), false),
        _ => return None,
    };
    Some(if one_colour { mono(doc, size, t.foreground) } else { coloured(doc, size, t.foreground) }.into())
}

/// An editor's logo for "Open in" (`polaris_core::editors`), as the Electron app draws it
/// (`assets/editors/NOTICE.md`). One-colour logos take the text colour; a system whose file
/// manager has no logo here gets a folder in the quiet colour.
pub fn editor_logo<'a, M: 'a>(id: &str, size: f32, t: crate::theme::Tokens) -> Element<'a, M> {
    let ink = t.foreground;
    let (doc, one_colour): (&'static [u8], bool) = match id {
        "cursor" => (include_bytes!("../assets/providers/cursor.svg"), true),
        "trae" => (include_bytes!("../assets/editors/trae.svg"), true),
        "zed" => (include_bytes!("../assets/editors/zed.svg"), true),
        "kiro" => (include_bytes!("../assets/editors/kiro.svg"), false),
        "vscode" => (include_bytes!("../assets/editors/vscode.svg"), false),
        "vscode-insiders" => (include_bytes!("../assets/editors/vscode-insiders.svg"), false),
        "vscodium" => (include_bytes!("../assets/editors/vscodium.svg"), false),
        "idea" => (include_bytes!("../assets/editors/idea.svg"), false),
        "aqua" => (include_bytes!("../assets/editors/aqua.svg"), false),
        "clion" => (include_bytes!("../assets/editors/clion.svg"), false),
        "datagrip" => (include_bytes!("../assets/editors/datagrip.svg"), false),
        "dataspell" => (include_bytes!("../assets/editors/dataspell.svg"), false),
        "goland" => (include_bytes!("../assets/editors/goland.svg"), false),
        "phpstorm" => (include_bytes!("../assets/editors/phpstorm.svg"), false),
        "pycharm" => (include_bytes!("../assets/editors/pycharm.svg"), false),
        "rider" => (include_bytes!("../assets/editors/rider.svg"), false),
        "rubymine" => (include_bytes!("../assets/editors/rubymine.svg"), false),
        "rustrover" => (include_bytes!("../assets/editors/rustrover.svg"), false),
        "webstorm" => (include_bytes!("../assets/editors/webstorm.svg"), false),
        "antigravity" => return Element::new(Bitmap { bytes: include_bytes!("../assets/providers/antigravity.png"), size }),
        "file-manager" if cfg!(target_os = "macos") => (include_bytes!("../assets/editors/finder.svg"), false),
        "file-manager" if cfg!(windows) => (include_bytes!("../assets/editors/file-explorer.svg"), false),
        _ => return icon("folder-closed", size, t.muted_foreground).into(),
    };
    if one_colour { mono(doc, size, ink) } else { coloured(doc, size, ink) }.into()
}

/// An icon of `size` px tinted `color`.
pub fn icon(name: &str, size: f32, color: Color) -> Vector {
    Vector::one(handle(name, "none"), Some(color), size)
}

/// Drawings of one's own, laid over each other from the bottom up, each a whole SVG document in
/// `currentColor` and the colour that stands for.
pub fn drawn(layers: Vec<(String, Color)>, size: f32) -> Vector {
    Vector { layers: layers.into_iter().map(|(doc, ink)| (svg::Handle::from_memory(doc.into_bytes()), Some(ink))).collect(), whole: None, size }
}

/// Like `icon`, but filled inside too (a starred star).
pub fn icon_filled(name: &str, size: f32, color: Color) -> Vector {
    Vector::one(handle(name, "currentColor"), Some(color), size)
}

/// An icon that turns while `turning` (what is running right now).
pub fn spinner<'a, M: 'a>(name: &str, size: f32, color: Color, turning: bool) -> Element<'a, M> {
    crate::anim::spin(handle(name, "none"), size, color, turning)
}

fn handle(name: &str, fill: &str) -> svg::Handle {
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="{fill}" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        body(name)
    );
    svg::Handle::from_memory(doc.into_bytes())
}

// --------------------------------------------------------------- sharp pictures

/// The device pixels a box covers at scale `k`: its corner on a whole pixel and a whole number of
/// pixels each way, at least one. (x, y, width, height)
pub(crate) fn device_box(b: Rectangle, k: f32) -> (f32, f32, f32, f32) {
    ((b.x * k).round(), (b.y * k).round(), (b.width * k).round().max(1.0), (b.height * k).round().max(1.0))
}

/// How far under a whole pixel a picture's size is kept. iced rounds the size it rasterizes up,
/// so a size that came out as 16.000002 would be drawn 17 pixels wide.
const HAIR: f32 = 0.25;

/// Where a picture of `natural` size is drawn in `b` at scale `k`: as large as fits, in the
/// middle, on whole device pixels. `None` when either is empty.
pub(crate) fn fitted(b: Rectangle, natural: Size, k: f32) -> Option<Rectangle> {
    if !(natural.width > 0.0 && natural.height > 0.0 && b.width > 0.0 && b.height > 0.0 && k > 0.0) {
        return None;
    }
    let (x, y, bw, bh) = device_box(b, k);
    // The side that fills the box is the box's own; the other is rounded up, as the rasterizer
    // rounds it, so the picture it makes and the room it gets are the same pixels.
    let (w, h) = if natural.width * bh >= natural.height * bw {
        (bw, (bw * natural.height / natural.width).ceil().clamp(1.0, bh))
    } else {
        ((bh * natural.width / natural.height).ceil().clamp(1.0, bw), bh)
    };
    let (x, y) = (x + ((bw - w) / 2.0).floor(), y + ((bh - h) / 2.0).floor());
    Some(Rectangle { x: x / k, y: y / k, width: (w - HAIR) / k, height: (h - HAIR) / k })
}

/// `handle` drawn in one colour, or in its own. iced takes red, green and blue from the colour
/// and leaves out how strong it is: an icon at 60 % came out as strong as one at 100 %.
pub(crate) fn tinted(handle: &svg::Handle, tint: Option<Color>) -> svg::Svg {
    let mut picture = svg::Svg::new(handle.clone());
    picture.color = tint.map(|c| Color { a: 1.0, ..c });
    picture.opacity = tint.map_or(1.0, |c| c.a);
    picture
}

/// A vector picture, as sharp as the screen allows at any scale.
///
/// iced's own `svg` widget rasterizes a picture at its size rounded up and then picks single
/// pixels out of that wherever its room is another size: a 14 px icon on a 125 % screen, a logo
/// that is not square. Strokes come out uneven. This draws on whole device pixels in a room of
/// exactly the size that is rasterized, so no pixel is picked or doubled.
///
/// A picture with colours of its own is drawn colour by colour (`layers`), each as a tinted
/// picture: iced blends an untinted one as if its colours were not already multiplied by their
/// opacity, which darkens every soft edge until the picture looks cut out with scissors. One
/// that cannot be taken apart (a gradient, a mask) is rasterized here for the same reason
/// (`painted`) and drawn as an image.
pub struct Vector {
    /// Bottom first; `None` keeps the picture's own colours.
    layers: Vec<(svg::Handle, Option<Color>)>,
    /// The picture to rasterize here, in place of `layers`.
    whole: Option<&'static [u8]>,
    size: f32,
}

impl Vector {
    fn one(handle: svg::Handle, tint: Option<Color>, size: f32) -> Self {
        Self { layers: vec![(handle, tint)], whole: None, size }
    }
}

impl<M, T> Widget<M, T, iced::Renderer> for Vector {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn draw(&self, _: &Tree, renderer: &mut iced::Renderer, _: &T, _: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, viewport: &Rectangle) {
        self.paint(renderer, layout.bounds(), viewport);
    }
}

impl Vector {
    /// Draws it in `b`, for a widget that draws its icons itself.
    pub fn paint(&self, renderer: &mut iced::Renderer, b: Rectangle, viewport: &Rectangle) {
        if !b.intersects(viewport) {
            return;
        }
        let k = crate::bot::scale();
        if let Some(doc) = self.whole {
            let (x, y, px, _) = device_box(b, k);
            if let Some(handle) = painted(doc, px as u32) {
                stamp(renderer, handle, (x, y, px), k, viewport);
            }
            return;
        }
        for (handle, tint) in &self.layers {
            let natural = renderer.measure_svg(handle);
            let Some(room) = fitted(b, Size::new(natural.width as f32, natural.height as f32), k) else { continue };
            renderer.draw_svg(tinted(handle, *tint), room, room.expand(1.0));
        }
    }
}

impl<'a, M: 'a, T: 'a> From<Vector> for Element<'a, M, T, iced::Renderer> {
    fn from(v: Vector) -> Self {
        Element::new(v)
    }
}

/// A picture in one colour, `ink`.
pub fn mono(doc: &'static [u8], size: f32, ink: Color) -> Vector {
    Vector::one(svg::Handle::from_memory(doc), Some(ink), size)
}

/// A picture in its own colours; what it draws in `currentColor` takes `ink`. A flat picture is
/// drawn colour by colour, any other as it is.
pub fn coloured(doc: &'static [u8], size: f32, ink: Color) -> Vector {
    type Split = Option<std::sync::Arc<[(svg::Handle, Paint)]>>;
    static SPLIT: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<usize, Split>>> = std::sync::OnceLock::new();
    // Bundled pictures: where one lies in memory tells it from the others.
    let key = doc.as_ptr() as usize;
    let split = |doc: &'static [u8]| -> Split {
        let parts = layers(std::str::from_utf8(doc).ok()?)?;
        Some(parts.into_iter().map(|(part, paint)| (svg::Handle::from_memory(part.into_bytes()), paint)).collect())
    };
    let known = match SPLIT.get_or_init(Default::default).lock() {
        Ok(mut cache) => cache.entry(key).or_insert_with(|| split(doc)).clone(),
        Err(_) => split(doc),
    };
    match known {
        Some(parts) => Vector {
            layers: parts
                .iter()
                .map(|(handle, paint)| {
                    let tint = match paint {
                        Paint::Ink => ink,
                        Paint::Solid([r, g, b]) => Color::from_rgb8(*r, *g, *b),
                    };
                    (handle.clone(), Some(tint))
                })
                .collect(),
            whole: None,
            size,
        },
        None => Vector { layers: Vec::new(), whole: Some(doc), size },
    }
}

/// A picture that is not flat at `px` device pixels square.
fn painted(doc: &'static [u8], px: u32) -> Option<image::Handle> {
    type Sized = std::collections::HashMap<(usize, u32), Option<image::Handle>>;
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Sized>> = std::sync::OnceLock::new();
    // Bundled pictures: where one lies in memory tells it from the others.
    let key = (doc.as_ptr() as usize, px);
    let cache = CACHE.get_or_init(Default::default);
    if let Some(known) = cache.lock().ok()?.get(&key) {
        return known.clone();
    }
    let made = raster(doc, px).map(|rgba| image::Handle::from_rgba(px, px, rgba));
    let mut cache = cache.lock().ok()?;
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(key, made.clone());
    made
}

/// The pixels of a vector picture at `px` square, the picture as large as fits and in the
/// middle: four bytes each, the colours not multiplied by their opacity (what an image holds).
pub(crate) fn raster(doc: &[u8], px: u32) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(doc, &usvg::Options::default()).ok()?;
    let (wide, high, side) = (tree.size().width(), tree.size().height(), px as f32);
    let mut pixels = tiny_skia::Pixmap::new(px, px)?;
    let scale = (side / wide).min(side / high);
    let place = tiny_skia::Transform::from_scale(scale, scale).post_translate((side - wide * scale) / 2.0, (side - high * scale) / 2.0);
    resvg::render(&tree, place, &mut pixels.as_mut());
    let mut rgba = pixels.take();
    rgba.as_chunks_mut::<4>().0.iter_mut().for_each(straight);
    Some(rgba)
}

/// Gives a pixel its own colour back: the rasterizer keeps colours multiplied by their opacity.
pub(crate) fn straight(pixel: &mut [u8; 4]) {
    let opacity = u32::from(pixel[3]);
    if opacity > 0 && opacity < 255 {
        for colour in &mut pixel[..3] {
            *colour = ((u32::from(*colour) * 255 + opacity / 2) / opacity).min(255) as u8;
        }
    }
}

/// Draws a picture made for `px` device pixels square on exactly those, from (x, y) on.
fn stamp(renderer: &mut iced::Renderer, handle: image::Handle, (x, y, px): (f32, f32, f32), k: f32, viewport: &Rectangle) {
    let mut picture = image::Image::new(handle);
    picture.filter_method = image::FilterMethod::Nearest;
    picture.snap = true;
    image::Renderer::draw_image(renderer, picture, Rectangle { x: x / k, y: y / k, width: px / k, height: px / k }, *viewport);
}

/// What a shape is painted with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paint {
    /// `currentColor`: the colour of the text around it.
    Ink,
    Solid([u8; 3]),
}

impl Paint {
    fn of(named: &str) -> Option<Self> {
        let hex = |s: &str| u8::from_str_radix(s, 16).ok();
        match named {
            "currentColor" => Some(Self::Ink),
            "black" => Some(Self::Solid([0, 0, 0])),
            "white" => Some(Self::Solid([255, 255, 255])),
            "gold" => Some(Self::Solid([255, 215, 0])),
            s if s.len() == 7 && s.starts_with('#') => Some(Self::Solid([hex(&s[1..3])?, hex(&s[3..5])?, hex(&s[5..7])?])),
            s if s.len() == 4 && s.starts_with('#') => {
                let twice = |i: usize| hex(&s[i..=i]).map(|v| v * 17);
                Some(Self::Solid([twice(1)?, twice(2)?, twice(3)?]))
            }
            _ => None,
        }
    }
}

/// The value of attribute `name` in the tag `tag`.
fn attribute<'d>(tag: &'d str, name: &str) -> Option<&'d str> {
    let lead = format!(" {name}=\"");
    let from = tag.find(&lead)? + lead.len();
    Some(&tag[from..from + tag[from..].find('"')?])
}

/// A flat picture as one picture per run of shapes in one colour, bottom first: its root with
/// only those shapes in it. `None` for anything else (gradients, groups, see-through parts, a
/// shape filled in one colour and outlined in another, a colour name not known here), which is
/// then drawn whole.
fn layers(doc: &str) -> Option<Vec<(String, Paint)>> {
    const SHAPES: [&str; 7] = ["path", "circle", "ellipse", "rect", "polygon", "polyline", "line"];
    if ["url(", "opacity", "<style", "<!"].iter().any(|not_flat| doc.contains(not_flat)) {
        return None;
    }
    let start = doc.find("<svg")?;
    let root = &doc[start..start + doc[start..].find('>')? + 1];
    let inherited = |name: &str| attribute(root, name);
    let mut rest = &doc[start + root.len()..];
    let mut out: Vec<(String, Paint)> = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with("</svg") {
            break;
        }
        let end = rest.find('>')? + 1;
        let tag = &rest[..end];
        let name = tag[1..].split(|c: char| c.is_whitespace() || c == '>' || c == '/').next()?;
        // The whole element: a tag that closes itself, or a tag, what it holds and its end tag.
        let whole = if tag.ends_with("/>") {
            end
        } else {
            let close = format!("</{name}>");
            rest.find(&close)? + close.len()
        };
        let (element, after) = rest.split_at(whole);
        rest = after;
        if name == "title" || name == "desc" {
            continue;
        }
        if !SHAPES.contains(&name) {
            return None;
        }
        let paint = |own: Option<&str>, name: &str, default: &'static str| own.or_else(|| inherited(name)).unwrap_or(default).to_owned();
        let fill = paint(attribute(tag, "fill"), "fill", "black");
        let stroke = paint(attribute(tag, "stroke"), "stroke", "none");
        let colour = match (fill.as_str(), stroke.as_str()) {
            ("none", "none") => continue,
            (fill, "none") => Paint::of(fill)?,
            ("none", stroke) => Paint::of(stroke)?,
            (fill, stroke) if fill == stroke => Paint::of(fill)?,
            _ => return None,
        };
        match out.last_mut() {
            Some((part, last)) if *last == colour => part.push_str(element),
            _ => out.push((format!("{root}{element}"), colour)),
        }
    }
    for (part, _) in &mut out {
        part.push_str("</svg>");
    }
    (!out.is_empty()).then_some(out)
}

/// A stored picture, shrunk on the CPU to the device pixels it covers (as the bots are) and
/// drawn on them, so the GPU has nothing to filter.
struct Bitmap {
    bytes: &'static [u8],
    size: f32,
}

impl Bitmap {
    /// The picture at `px` device pixels square.
    fn at(&self, px: u32) -> Option<image::Handle> {
        type Sized = std::collections::HashMap<(usize, u32), image::Handle>;
        static CACHE: std::sync::OnceLock<std::sync::Mutex<Sized>> = std::sync::OnceLock::new();
        let key = (self.bytes.as_ptr() as usize, px);
        let cache = CACHE.get_or_init(Default::default);
        if let Some(known) = cache.lock().ok()?.get(&key) {
            return Some(known.clone());
        }
        let stored = ::image::load_from_memory(self.bytes).ok()?.into_rgba8();
        let sized = if px < stored.width() { crate::bot::shrink(stored, px) } else { stored };
        let handle = image::Handle::from_rgba(sized.width(), sized.height(), sized.into_raw());
        let mut cache = cache.lock().ok()?;
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(key, handle.clone());
        Some(handle)
    }
}

impl<M, T> Widget<M, T, iced::Renderer> for Bitmap {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn draw(&self, _: &Tree, renderer: &mut iced::Renderer, _: &T, _: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, viewport: &Rectangle) {
        let b = layout.bounds();
        if !b.intersects(viewport) {
            return;
        }
        let k = crate::bot::scale();
        let (x, y, px, _) = device_box(b, k);
        if let Some(handle) = self.at(px as u32) {
            stamp(renderer, handle, (x, y, px), k, viewport);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_as_strong_as_its_colour() {
        let handle = handle("star", "none");
        let faint = tinted(&handle, Some(Color { a: 0.4, ..Color::WHITE }));
        assert_eq!((faint.opacity, faint.color), (0.4, Some(Color::WHITE)));
        let own = tinted(&handle, None);
        assert_eq!((own.opacity, own.color), (1.0, None), "a picture in its own colours is as it is");
    }

    /// The pixels iced rasterizes a picture drawn in `room` at: its size times the scale, rounded up.
    fn rasterized(room: Rectangle, k: f32) -> (f32, f32) {
        ((room.width * k).ceil(), (room.height * k).ceil())
    }

    /// The pixels the picture is then shown on: iced rounds each corner to a whole pixel.
    fn shown(room: Rectangle, k: f32) -> (f32, f32) {
        (((room.x + room.width) * k).round() - (room.x * k).round(), ((room.y + room.height) * k).round() - (room.y * k).round())
    }

    #[test]
    fn a_picture_is_rasterized_at_the_pixels_it_is_shown_on() {
        for k in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            for tenths in 80..=480 {
                let size = tenths as f32 / 10.0;
                for at in [0.0, 0.3, 7.5, 123.45, 911.9] {
                    let b = Rectangle { x: at, y: at * 0.7 + 0.2, width: size, height: size };
                    for natural in [Size::new(24.0, 24.0), Size::new(256.0, 257.0), Size::new(32.0, 40.0), Size::new(40.0, 32.0)] {
                        let room = fitted(b, natural, k).unwrap();
                        assert_eq!(rasterized(room, k), shown(room, k), "{size} px at {at}, scale {k}, {natural:?}");
                        // On whole pixels, inside the box's own.
                        let (x, y, bw, bh) = device_box(b, k);
                        let (left, top) = (room.x * k, room.y * k);
                        assert!((left - left.round()).abs() < 1e-3 && (top - top.round()).abs() < 1e-3);
                        assert!(left.round() >= x && top.round() >= y);
                        let (w, h) = shown(room, k);
                        assert!(left.round() + w <= x + bw && top.round() + h <= y + bh);
                    }
                }
            }
        }
    }

    #[test]
    fn a_picture_keeps_its_shape_and_the_middle() {
        // Square in a square: all of it.
        let b = Rectangle { x: 10.0, y: 20.0, width: 16.0, height: 16.0 };
        assert_eq!(shown(fitted(b, Size::new(24.0, 24.0), 1.0).unwrap(), 1.0), (16.0, 16.0));
        // 32 × 40 in 16 px: 13 wide (12.8 rounded up), all 16 tall, one pixel in from the left.
        let room = fitted(b, Size::new(32.0, 40.0), 1.0).unwrap();
        assert_eq!(shown(room, 1.0), (13.0, 16.0));
        assert_eq!((room.x, room.y), (11.0, 20.0));
        // A 14 px icon on a 125 % screen covers 18 pixels, not 17.5.
        let b = Rectangle { x: 10.0, y: 20.0, width: 14.0, height: 14.0 };
        assert_eq!(shown(fitted(b, Size::new(24.0, 24.0), 1.25).unwrap(), 1.25), (18.0, 18.0));
        assert!(fitted(Rectangle { width: 0.0, ..b }, Size::new(24.0, 24.0), 1.0).is_none());
        assert!(fitted(b, Size::new(0.0, 24.0), 1.0).is_none());
    }

    fn doc(bytes: &'static [u8]) -> &'static str {
        std::str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn flat_logos_split_into_their_colours() {
        let paints = |bytes: &'static [u8]| layers(doc(bytes)).map(|l| l.into_iter().map(|(_, p)| p).collect::<Vec<_>>());
        assert_eq!(paints(include_bytes!("../assets/providers/claude.svg")), Some(vec![Paint::Solid([0xd9, 0x77, 0x57])]));
        assert_eq!(paints(include_bytes!("../assets/providers/opencode-dark.svg")), Some(vec![Paint::Solid([0x4b, 0x46, 0x46]), Paint::Solid([0xf1, 0xec, 0xec])]));
        // The star and its outline are one green; the eyes and the smile, an outline alone, one dark.
        assert_eq!(paints(include_bytes!("../assets/logo.svg")), Some(vec![Paint::Solid([0x0f, 0x8a, 0x64]), Paint::Solid([0x08, 0x27, 0x1d])]));
        assert_eq!(paints(include_bytes!("../assets/models/kimi-color.svg")).map(|p| p.contains(&Paint::Ink)), Some(true));
        assert_eq!(paints(include_bytes!("../assets/models/mistral-color.svg")).map(|p| p.len()), Some(5));
        // Shapes without a colour of their own take the root's.
        assert_eq!(paints(include_bytes!("../assets/models/grok.svg")), Some(vec![Paint::Ink]));
        for flat in [
            include_bytes!("../assets/models/cohere-color.svg").as_slice(),
            include_bytes!("../assets/models/deepseek-color.svg"),
            include_bytes!("../assets/models/hunyuan-color.svg"),
            include_bytes!("../assets/models/nvidia-color.svg"),
            include_bytes!("../assets/models/perplexity-color.svg"),
            include_bytes!("../assets/models/qwen-color.svg"),
            include_bytes!("../assets/models/zhipu-color.svg"),
            include_bytes!("../assets/providers/opencode-light.svg"),
            include_bytes!("../assets/logo-light.svg"),
        ] {
            assert!(layers(std::str::from_utf8(flat).unwrap()).is_some(), "{}", &std::str::from_utf8(flat).unwrap()[..80]);
        }
    }

    #[test]
    fn a_layer_is_the_root_with_its_own_shapes() {
        let parts = layers(doc(include_bytes!("../assets/providers/opencode-dark.svg"))).unwrap();
        assert_eq!(parts[0].0, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 40"><path fill="#4B4646" d="M24 32H8V16H24V32Z"/></svg>"##);
        assert!(parts[1].0.starts_with(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 40"><path fill="#F1ECEC""##) && parts[1].0.ends_with("</svg>"));
        // Lobe's files close each path with an end tag and carry a title: both are understood.
        let parts = layers(doc(include_bytes!("../assets/models/cohere-color.svg"))).unwrap();
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|(part, _)| part.matches("<path").count() == 1 && !part.contains("<title")));
    }

    #[test]
    fn pictures_that_are_not_flat_are_left_whole() {
        for whole in [
            include_bytes!("../assets/models/gemini-color.svg").as_slice(),
            include_bytes!("../assets/models/gemma-color.svg"),
            include_bytes!("../assets/models/meta-color.svg"),
            include_bytes!("../assets/models/minimax-color.svg"),
        ] {
            assert!(layers(std::str::from_utf8(whole).unwrap()).is_none());
        }
        assert!(layers(r##"<svg viewBox="0 0 4 4"><g><path fill="#fff" d="M0 0h4v4z"/></g></svg>"##).is_none(), "a group");
        assert!(layers(r##"<svg viewBox="0 0 4 4"><path fill="#fff" stroke="#000" d="M0 0h4v4z"/></svg>"##).is_none(), "two colours on one shape");
        assert!(layers(r##"<svg viewBox="0 0 4 4"><path fill="rebeccapurple" d="M0 0h4v4z"/></svg>"##).is_none(), "a name not known here");
        assert!(layers(r##"<svg viewBox="0 0 4 4"><path fill="#fff" fill-opacity=".5" d="M0 0h4v4z"/></svg>"##).is_none(), "see-through");
        assert!(layers(r##"<svg viewBox="0 0 4 4"></svg>"##).is_none(), "nothing to draw");
    }

    #[test]
    fn pictures_that_are_not_flat_are_painted_at_the_size_asked() {
        for whole in [
            include_bytes!("../assets/models/gemini-color.svg").as_slice(),
            include_bytes!("../assets/models/gemma-color.svg"),
            include_bytes!("../assets/models/meta-color.svg"),
            include_bytes!("../assets/models/minimax-color.svg"),
        ] {
            for px in [14, 16, 20, 35] {
                let rgba = raster(whole, px).unwrap();
                assert_eq!(rgba.len(), (px * px * 4) as usize);
                // A logo of thin lines has no pixel to itself at the small sizes.
                let drawn = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count() as u32;
                assert!(drawn > px * px / 4 && drawn < px * px, "{drawn} of {} pixels", px * px);
            }
        }
        assert!(raster(b"not a picture", 16).is_none());
        assert!(raster(include_bytes!("../assets/models/gemini-color.svg"), 0).is_none());
    }

    #[test]
    fn a_soft_edge_keeps_the_colour_of_its_shape() {
        // Half of a red pixel, as the rasterizer keeps it and as an image holds it.
        let mut edge = [64, 0, 0, 128];
        straight(&mut edge);
        assert_eq!(edge, [128, 0, 0, 128]);
        for same in [[10, 20, 30, 255], [0, 0, 0, 0]] {
            let mut pixel = same;
            straight(&mut pixel);
            assert_eq!(pixel, same);
        }
        // A red square, half of its left column covered: the column is as red as the rest.
        let doc = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4" viewBox="0 0 4 4"><path fill="#ff0000" d="M0.5 0h3.5v4h-3.5z"/></svg>"##;
        let rgba = raster(doc, 4).unwrap();
        assert_eq!(rgba[..4], [255, 0, 0, 128]);
        assert_eq!(rgba[4..8], [255, 0, 0, 255]);
    }

    #[test]
    fn colours_are_read_in_every_spelling_used() {
        assert_eq!(Paint::of("#0f8a64"), Some(Paint::Solid([0x0f, 0x8a, 0x64])));
        assert_eq!(Paint::of("#FA0"), Some(Paint::Solid([0xff, 0xaa, 0x00])));
        assert_eq!(Paint::of("gold"), Some(Paint::Solid([255, 215, 0])));
        assert_eq!(Paint::of("currentColor"), Some(Paint::Ink));
        assert_eq!(Paint::of("#12345"), None);
        assert_eq!(Paint::of("#ggg"), None);
    }

    #[test]
    fn the_stored_logo_comes_out_at_the_size_asked() {
        let logo = Bitmap { bytes: include_bytes!("../assets/providers/antigravity.png"), size: 16.0 };
        assert!(logo.at(20).is_some());
        assert!(logo.at(20).is_some(), "and again, from the cache");
    }
}
