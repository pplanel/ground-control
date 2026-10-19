//! How Ground Control looks: theme, gradients, the wordmark, and the
//! widgets that draw what the app hands them.
//!
//! Widgets here receive view models, plain values that already say what to
//! show, and only draw them. They never see the app's state or a backend,
//! and they don't count, sort or decide; the app's presenters do. Colors go
//! through the [`theme::Theme`] tokens, so no widget hard-codes one.
//!
//! The look follows Crush's charmtone theme. [`gradient`] blends colors in
//! CIELAB the way lipgloss does, and [`logo`] draws the GROUND/CONTROL
//! wordmark, and any project's, in the half-block letterforms Crush uses.
//! [`picture`] draws pictures, such as projects' logos, in the terminal's
//! graphics or in half blocks.

mod badges;
pub mod buttons;
pub mod cards;
pub mod command_bar;
pub mod feed;
pub mod fields;
pub mod form;
pub mod gradient;
pub mod header;
pub mod help;
pub mod hints;
pub mod hosts;
pub mod icons;
pub mod intro;
pub mod items;
pub mod logo;
pub mod markdown;
pub mod marker;
pub mod members;
pub mod motion;
pub mod navigator;
pub mod needs;
pub mod overlay;
pub mod pairs;
pub mod picture;
pub mod projects;
pub mod prose;
pub mod reader;
pub mod rooms;
pub mod section;
pub mod state;
pub mod switcher;
pub mod table;
pub mod tabs;
pub mod text;
pub mod theme;
pub mod verbatim;
pub mod wildmenu;

pub use theme::Theme;
