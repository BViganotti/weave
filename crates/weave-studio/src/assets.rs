//! Embedded Studio assets. Everything is original and compiled into the binary;
//! there are no external fonts, scripts or styles.

/// Main workbench document.
pub const INDEX_HTML: &str = include_str!("../../../assets/index.html");
/// Original stylesheet.
pub const STYLE_CSS: &str = include_str!("../../../assets/style.css");
/// Original browser application.
pub const APP_JS: &str = include_str!("../../../assets/app.js");
/// Original SVG mark.
pub const FAVICON_SVG: &str = include_str!("../../../assets/favicon.svg");
