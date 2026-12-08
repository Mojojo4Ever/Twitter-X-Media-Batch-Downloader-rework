//! What a running fetch or download reports.
//!
//! The fetch and download code reports [`Event`]s through a [`Progress`]
//! instead of writing to the window. `ui::progress::to_window` turns them into
//! status text, progress bars and rows; tests record them with
//! [`Progress::recording`].
use crate::AppWindow;
use crate::media::candidates::MediaCandidate;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Event {
    /// The status line, and the progress bar when `progress` is set.
    Status { text: String, progress: Option<f32> },
    /// The line under the status: transfer sizes and speeds.
    Detail(String),
    /// The progress bar, from 0 to 100.
    Progress(f32),
    /// Every result, so each row is rebuilt.
    Rows(Vec<MediaCandidate>),
    /// Only media whose download status changed; other rows are kept as they
    /// are. Cheap on large result lists.
    ChangedRows(Vec<MediaCandidate>),
    /// A fetch page arrived. `media` is set when the results are shown on Home;
    /// otherwise only the count is shown, in Library or the batch queue.
    FetchedPage {
        generation: i32,
        media: Option<Vec<MediaCandidate>>,
        media_count: i32,
        has_more: bool,
    },
}

type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// Where a fetch or download reports. Cloning it shares the destination.
#[derive(Clone)]
pub(crate) struct Progress {
    sink: Sink,
    window: crate::ui::runtime::Weak<AppWindow>,
}

impl Progress {
    /// Reports to `sink`. `window` is only lent to services that show their
    /// own UI; see [`Progress::window`].
    pub(crate) fn new(
        sink: impl Fn(Event) + Send + Sync + 'static,
        window: crate::ui::runtime::Weak<AppWindow>,
    ) -> Self {
        Self {
            sink: Arc::new(sink),
            window,
        }
    }

    pub(crate) fn report(&self, event: Event) {
        (self.sink)(event);
    }

    /// Sets the status line and the progress bar.
    pub(crate) fn status(&self, text: impl Into<String>, progress: f32) {
        self.report(Event::Status {
            text: text.into(),
            progress: Some(progress),
        });
    }

    /// Sets the status line and leaves the progress bar as it is.
    pub(crate) fn message(&self, text: impl Into<String>) {
        self.report(Event::Status {
            text: text.into(),
            progress: None,
        });
    }

    pub(crate) fn detail(&self, text: impl Into<String>) {
        self.report(Event::Detail(text.into()));
    }

    /// The window, for services that show their own UI while a fetch or
    /// download runs: FFmpeg and ExifTool setup, fetch pacing, auth_token
    /// rotation and the account preview.
    pub(crate) fn window(&self) -> crate::ui::runtime::Weak<AppWindow> {
        self.window.clone()
    }

    /// A reporter that keeps every event, for tests.
    #[cfg(test)]
    pub(crate) fn recording() -> (Self, Arc<std::sync::Mutex<Vec<Event>>>) {
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = events.clone();
        (
            Self::new(
                move |event| kept.lock().unwrap().push(event),
                crate::ui::runtime::Weak::default(),
            ),
            events,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_events_keep_their_order_and_values() {
        let (progress, events) = Progress::recording();
        progress.status("Fetching page 1…", 0.0);
        progress.detail("1 MB of 2 MB");
        progress.message("Retrying file 1 · attempt 2 of 3…");
        progress.report(Event::Progress(100.0));
        assert_eq!(
            *events.lock().unwrap(),
            [
                Event::Status {
                    text: "Fetching page 1…".into(),
                    progress: Some(0.0)
                },
                Event::Detail("1 MB of 2 MB".into()),
                Event::Status {
                    text: "Retrying file 1 · attempt 2 of 3…".into(),
                    progress: None
                },
                Event::Progress(100.0),
            ]
        );
        assert!(progress.window().upgrade().is_none());
    }
}
