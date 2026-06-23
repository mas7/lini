//! `Pane` — tab strip + active editor surface for `lini-workbench`.
//!
//! A `Pane` owns a sequence of [`TabItem`]s (one per open file), renders them as a
//! horizontal tab strip via [`tab_bar`], and mounts the active [`EditorView`] below.
//! Actions [`NextTab`], [`PrevTab`], and [`CloseActiveTab`] are dispatched from the
//! `"Pane"` key context and bound by [`pane_keymap`].

// Private: `actions!`-generated unit structs must not enter the public surface
// (they carry no docs the macro can emit). The public types are re-exported below.
mod tab_bar;
mod view;

pub use view::{bind_command as bind_pane_command, pane_keymap, Pane};
