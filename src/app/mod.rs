pub(crate) mod fetch;
pub(crate) mod notifications;
pub(crate) mod palette;
pub(crate) mod preferences;
pub(crate) mod settings;
mod startup;
mod wiring;
pub use startup::run;

use crate::AppWindow;
use crate::download::engine::{BackendState, HistoryEntry};
use std::sync::{Arc, Mutex, atomic::AtomicBool};

/// The handles the window's handlers and fetch jobs share.
#[derive(Clone)]
pub(crate) struct Handles {
    pub ui: crate::ui::runtime::Weak<AppWindow>,
    /// The fetched media and cursor of the current extraction.
    pub backend: Arc<Mutex<BackendState>>,
    pub history: Arc<Mutex<Vec<HistoryEntry>>>,
    /// The history search text and whether only saved entries are shown.
    pub history_filter: Arc<Mutex<(String, bool)>>,
    /// Set to stop the running fetch or download.
    pub cancel: Arc<AtomicBool>,
}
