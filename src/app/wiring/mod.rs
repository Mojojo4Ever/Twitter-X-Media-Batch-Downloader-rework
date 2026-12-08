//! The window's handlers, grouped by feature.
//!
//! `run()` creates the window and the state the handlers share, then calls
//! these. Each function registers the handlers for one feature.
mod appearance;
mod downloads;
mod extraction;
mod general;
mod history;
mod restore;

pub(in crate::app) use appearance::appearance;
pub(in crate::app) use downloads::downloads;
pub(in crate::app) use extraction::extraction;
pub(in crate::app) use general::general;
pub(in crate::app) use history::history;
pub(in crate::app) use restore::apply_saved_settings;

use crate::AppWindow;
use crate::download::engine::{BackendState, HistoryEntry};
use std::sync::{Arc, Mutex, atomic::AtomicBool};

/// Handles the window's handlers share. Wiring functions destructure it by
/// reference and clone what each handler keeps.
pub(in crate::app) struct Shared {
    pub ui: crate::ui::runtime::Weak<AppWindow>,
    /// The fetched media and cursor of the current extraction.
    pub backend: Arc<Mutex<BackendState>>,
    pub history: Arc<Mutex<Vec<HistoryEntry>>>,
    /// The history search text and whether only saved entries are shown.
    pub history_filter: Arc<Mutex<(String, bool)>>,
    /// Set to stop the running fetch or download.
    pub cancel: Arc<AtomicBool>,
}
