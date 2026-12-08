//! Shows fetch and download progress in the window.
use crate::AppWindow;
use crate::download::progress::{Event, Progress};
use crate::ui::models::{patch_ui_rows, refresh_ui_model, to_ui_model};
use crate::ui::runtime::{Model, Weak};

/// A reporter that applies each event to the window on its event loop, in
/// the order the events were reported.
pub(crate) fn to_window(ui: Weak<AppWindow>) -> Progress {
    let window = ui.clone();
    let events = ui.event_loop();
    Progress::new(
        move |event| {
            let ui = ui.clone();
            let _ = events.invoke(move || {
                if let Some(app) = ui.upgrade() {
                    apply(&app, event);
                }
            });
        },
        window,
    )
}

fn apply(app: &AppWindow, event: Event) {
    match event {
        Event::Status { text, progress } => {
            app.set_status(text);
            if let Some(progress) = progress {
                app.set_progress(progress.clamp(0.0, 100.0));
            }
        }
        Event::Detail(detail) => app.set_progress_detail(detail),
        Event::Progress(progress) => app.set_progress(progress),
        Event::Rows(media) => refresh_ui_model(app, &media),
        Event::ChangedRows(media) => patch_ui_rows(app, &media),
        Event::FetchedPage {
            generation,
            media,
            media_count,
            has_more,
        } => {
            // A page from an earlier or finished fetch is not shown.
            if !app.get_is_busy() || app.get_extraction_generation() != generation {
                return;
            }
            if let Some(media) = media {
                app.set_media_items(to_ui_model(&media));
                app.set_media_count(media_count);
                app.set_has_more(has_more);
            } else if !app.get_library().job.is_empty() {
                app.update_library(|data| {
                    if let Some(job) = data.queue.iter_mut().find(|job| job.key == data.job) {
                        job.media_count = media_count;
                    }
                });
            } else {
                let rows = app.get_batch_fetch_items();
                for index in 0..rows.row_count() {
                    if let Some(mut row) = rows.row_data(index)
                        && row.status == "Fetching"
                    {
                        row.media_count = media_count;
                        rows.set_row_data(index, row);
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::candidates::MediaCandidate;

    fn page(generation: i32, media_count: i32) -> Event {
        Event::FetchedPage {
            generation,
            media: Some(vec![MediaCandidate::default(); media_count as usize]),
            media_count,
            has_more: true,
        }
    }

    #[test]
    fn pages_show_only_for_the_running_fetch() {
        let app = AppWindow::new().unwrap();
        app.set_extraction_generation(2);
        apply(&app, page(2, 3));
        assert_eq!(app.get_media_count(), 0, "shown while no fetch was running");
        app.set_is_busy(true);
        apply(&app, page(1, 5));
        assert_eq!(
            app.get_media_count(),
            0,
            "a page from an earlier fetch was shown"
        );
        apply(&app, page(2, 3));
        assert_eq!(app.get_media_count(), 3);
        assert!(app.get_has_more());
    }

    #[test]
    fn status_without_progress_keeps_the_bar() {
        let app = AppWindow::new().unwrap();
        apply(
            &app,
            Event::Status {
                text: "Downloading media…".into(),
                progress: Some(140.0),
            },
        );
        assert_eq!(app.get_progress(), 100.0, "progress is clamped");
        apply(
            &app,
            Event::Status {
                text: "Retrying file 1 · attempt 2 of 3…".into(),
                progress: None,
            },
        );
        assert_eq!(app.get_status(), "Retrying file 1 · attempt 2 of 3…");
        assert_eq!(app.get_progress(), 100.0);
    }
}
