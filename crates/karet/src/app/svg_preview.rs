//! The SVG preview: an SVG tab's buffer, drawn as a picture beside or in place of its
//! source.
//!
//! Like the Markdown preview it is view-local state on the source tab, toggled by the
//! same two commands. Its picture is the buffer as it is being edited, saved or not,
//! drawn at the size of its pane, so a resize draws it again instead of stretching it.
//!
//! Drawing can take long enough to feel, so it runs off the UI thread. A frame records
//! the size it has room for ([`SvgPreviewState::wanted`]); at its end, any preview whose
//! picture no longer matches starts a draw ([`App::request_svg_rasters`]); and the
//! frame after the draw finishes shows it ([`App::collect_svg_rasters`]). Until then
//! the previous picture stays up, so typing never blanks the pane. One draw runs per
//! preview at a time, always of the newest text.
//!
//! The picture is painted as the Markdown preview paints images: on a Kitty terminal
//! through unicode placeholders, so it sits under popups and shows in every pane, and
//! as halfblocks elsewhere.

use std::cell::Cell;
use std::sync::Once;
use std::sync::mpsc;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use karet_fileview::image;
use karet_fileview::image::GraphicsProtocol;
use karet_fileview::svg;
use karet_text::TextSnapshot;
use ratatui::layout::Rect;

use crate::app::App;
use crate::pending::Pending;
use crate::tab::SvgJob;
use crate::tab::SvgKey;
use crate::tab::SvgPaint;
use crate::tab::SvgPreviewState;
use crate::tab::SvgRaster;
use crate::tab::TabKind;

/// The most pixels a picture is drawn at. A pane with more is filled by scaling: past
/// this, each keystroke would cost more to transmit than the detail is worth.
/// `docs/file-formats.md` tells the user.
const MAX_PIXELS: f64 = 4_000_000.0;

/// The most cells a side a picture spans: Kitty's placeholders address no more.
const MAX_CELLS: u16 = 297;

/// The page a picture is drawn on. SVG has no background of its own, and most
/// documents assume the white one a browser gives them.
const PAGE: [u8; 4] = [255; 4];

/// The first Kitty image id handed out: the upper half of the 24 bits a placeholder
/// carries, clear of the ids the Markdown preview's images count up from 1.
const FIRST_ID: u32 = 0x0080_0000;

/// How often a running draw is looked in on, before and after it has taken long
/// enough to show its loading placeholder.
const POLL: (Duration, Duration) = (Duration::from_millis(30), Duration::from_millis(100));

/// The stack a draw runs on: the parser and the renderer both recurse into nested
/// elements, up to the parser's own limit of 1024.
const STACK: usize = 64 * 1024 * 1024;

/// What the preview shows when the renderer gives no reason of its own.
const RENDERER_FAILED: &str = "the renderer failed";

/// The Kitty images the terminal holds for SVG previews.
#[derive(Debug, Default)]
pub(crate) struct SvgRasters {
    /// How many ids have been handed out.
    issued: u32,
    /// The ids transmitted and not deleted since.
    sent: Vec<u32>,
}

impl SvgRasters {
    fn next_id(&mut self) -> u32 {
        let id = FIRST_ID + self.issued % FIRST_ID;
        self.issued = self.issued.wrapping_add(1);
        id
    }

    /// The escapes deleting every image still held, for when the editor exits.
    pub(super) fn teardown(&self) -> String {
        self.sent
            .iter()
            .map(|&id| image::kitty_delete_image(id))
            .collect()
    }
}

impl App {
    /// Toggle the active SVG tab's preview: open or close it, or, with `full_pane`,
    /// move it between filling the pane and sharing it with the source (opening it
    /// full if it is closed). Returns `false`, doing nothing, on any other tab.
    pub(super) fn toggle_svg_preview(&mut self, full_pane: bool) -> bool {
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| tab.is_svg()) else {
            return false;
        };
        match tab.svg_preview.as_mut() {
            Some(preview) if full_pane => preview.full_pane = !preview.full_pane,
            Some(_) => tab.svg_preview = None,
            None => {
                tab.svg_preview = Some(SvgPreviewState {
                    full_pane,
                    ..SvgPreviewState::default()
                });
            },
        }
        self.keyboard.focus_editor();
        true
    }

    /// Start a draw for each preview the frame just painted whose picture is not of
    /// its current text at its current size, unless one is already running for it.
    pub(crate) fn request_svg_rasters(&mut self) {
        let kitty = self.caps.graphics == GraphicsProtocol::Kitty && self.caps.placeholders;
        // A halfblock cell is two square pixels, one above the other.
        let cell_px = if kitty { self.caps.cell_px } else { (1, 2) };
        let rasters = &mut self.svg_rasters;
        // Spelled out rather than `all_tabs_mut`, which would borrow the whole app.
        let stored = self.stored.values_mut().flat_map(|pane| &mut pane.tabs);
        for tab in self.tabs.iter_mut().chain(stored) {
            let (TabKind::Code { buffer, .. }, Some(preview)) =
                (&tab.kind, tab.svg_preview.as_mut())
            else {
                continue;
            };
            let Some(cells) = preview.wanted.take() else {
                continue;
            };
            let key = SvgKey {
                version: buffer.version(),
                cells,
                cell_px,
                kitty,
            };
            if preview.job.is_some() || preview.drawn == Some(key) {
                continue;
            }
            start(preview, buffer.text_snapshot(), key, rasters);
        }
    }

    /// Take every finished draw, replacing the picture or the error it supersedes.
    pub(crate) fn collect_svg_rasters(&mut self) {
        for preview in self
            .all_tabs_mut()
            .filter_map(|tab| tab.svg_preview.as_mut())
        {
            let Some(job) = &preview.job else {
                continue;
            };
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err(RENDERER_FAILED.to_owned()),
            };
            finish(preview, result);
        }
    }

    /// The Kitty escapes the frame just drawn needs after it: each new picture sent
    /// and placed, and each one no preview shows any more deleted.
    pub(super) fn svg_raster_output(&mut self) -> String {
        let mut output = String::new();
        let mut shown = Vec::new();
        for tab in self.all_tabs_mut() {
            if let Some(SvgRaster {
                paint: SvgPaint::Placeholder { id, payload },
                ..
            }) = tab
                .svg_preview
                .as_mut()
                .and_then(|preview| preview.shown.as_mut())
            {
                output.push_str(&payload.take().unwrap_or_default());
                shown.push(*id);
            }
        }
        for id in std::mem::replace(&mut self.svg_rasters.sent, shown) {
            if !self.svg_rasters.sent.contains(&id) {
                output.push_str(&image::kitty_delete_image(id));
            }
        }
        output
    }

    /// When to look in on the draws still running; `None` when there are none.
    pub(super) fn svg_raster_wake(&self) -> Option<Duration> {
        self.all_tabs()
            .filter_map(|tab| tab.svg_preview.as_ref()?.job.as_ref())
            .map(|job| if job.since.visible() { POLL.1 } else { POLL.0 })
            .min()
    }
}

/// Start drawing `text` for `key` on a thread of its own.
fn start(preview: &mut SvgPreviewState, text: TextSnapshot, key: SvgKey, rasters: &mut SvgRasters) {
    let id = key.kitty.then(|| rasters.next_id());
    let (results, result) = mpsc::channel();
    preview.job = Some(SvgJob {
        key,
        since: Pending::start(),
        result,
    });
    let started = std::thread::Builder::new()
        .name("karet-svg-preview".to_owned())
        .stack_size(STACK)
        .spawn(move || {
            let drawn = contain_renderer_panics(|| raster(text.as_str(), key, id))
                .unwrap_or_else(|| Err(RENDERER_FAILED.to_owned()));
            // The preview may have closed meanwhile; then nobody wants the picture.
            let _ = results.send(drawn);
        });
    if let Err(error) = started {
        finish(preview, Err(error.to_string()));
    }
}

thread_local! {
    /// Set only while [`contain_renderer_panics`] runs a draw on this thread: a panic
    /// here is logged rather than handed to the host's hook.
    static CONTAINED: Cell<bool> = const { Cell::new(false) };
}

/// Run `draw`, returning `None` when it panics, without the panic reaching the host's
/// panic hook.
///
/// The renderer panics on some valid documents. Catching that is not enough: the
/// process-wide hook runs before unwinding starts, and the one `ratatui::init` installs
/// restores the terminal, which would leave the editor running on a reset screen. The
/// hook installed here wraps whatever hook is current, so a panic on any other thread
/// still reaches it unchanged.
fn contain_renderer_panics<T>(draw: impl FnOnce() -> T) -> Option<T> {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(wrap_panic_hook);
    let mark = |contained: bool| {
        // Unavailable only while the thread is being torn down, when no draw runs.
        let _ = CONTAINED.try_with(|slot| slot.set(contained));
    };
    mark(true);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw)).ok();
    mark(false);
    result
}

/// Wrap the current panic hook so a panic inside [`contain_renderer_panics`] is logged
/// instead of passed on.
fn wrap_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if CONTAINED.try_with(Cell::get).unwrap_or(false) {
            tracing::error!(%info, "svg preview: the renderer panicked");
        } else {
            previous(info);
        }
    }));
}

/// End `preview`'s running draw with `result`. A failed one leaves the last good
/// picture up beside its error.
fn finish(preview: &mut SvgPreviewState, result: Result<SvgRaster, String>) {
    preview.drawn = preview.job.take().map(|job| job.key);
    match result {
        Ok(raster) => {
            preview.shown = Some(raster);
            preview.error = None;
        },
        Err(error) => preview.error = Some(error),
    }
}

/// Draw `source` as large as fits the cells of `key` with its proportions kept, and,
/// given a Kitty image `id`, build the escapes that send and place it.
fn raster(source: &str, key: SvgKey, id: Option<u32>) -> Result<SvgRaster, String> {
    let svg = svg::parse(source).map_err(|error| error.to_string())?;
    let (cell_w, cell_h) = (key.cell_px.0.max(1), key.cell_px.1.max(1));
    let cells = fit_cells(svg.size(), key.cells, (cell_w, cell_h));
    let width = f64::from(cells.0) * f64::from(cell_w);
    let height = f64::from(cells.1) * f64::from(cell_h);
    let scale = (MAX_PIXELS / (width * height)).sqrt().min(1.0);
    let side = |pixels: f64| ((pixels * scale) as u32).max(1);
    let picture = svg
        .rasterize(side(width), side(height), PAGE)
        .map_err(|error| error.to_string())?;
    let paint = match id {
        Some(id) => SvgPaint::Placeholder {
            id,
            payload: Some(format!(
                "{}{}",
                picture.kitty_transmit(id, true),
                image::kitty_place(id, 1, cells.0, cells.1)
            )),
        },
        None => SvgPaint::Pixels(picture),
    };
    Ok(SvgRaster { cells, paint })
}

/// The largest box of cells, each `cell_px` pixels, inside `room` that keeps the
/// proportions of a `size` picture.
fn fit_cells(size: (f32, f32), room: (u16, u16), cell_px: (u32, u32)) -> (u16, u16) {
    let columns = f64::from(size.0) / f64::from(cell_px.0);
    let rows = f64::from(size.1) / f64::from(cell_px.1);
    let room = (room.0.min(MAX_CELLS), room.1.min(MAX_CELLS));
    let scale = (f64::from(room.0) / columns).min(f64::from(room.1) / rows);
    let side = |cells: f64, most: u16| ((cells * scale).round() as u16).clamp(1, most.max(1));
    (side(columns, room.0), side(rows, room.1))
}

/// Where a `cells` picture sits in `area`: centred, and clipped to it while a picture
/// of the area's new size is still being drawn.
pub(crate) fn centered(cells: (u16, u16), area: Rect) -> Rect {
    let (width, height) = (cells.0.min(area.width), cells.1.min(area.height));
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

#[cfg(test)]
impl App {
    /// Wait for every running draw and take its result, as the event loop would once
    /// it finished.
    pub(crate) fn settle_svg_rasters(&mut self) {
        for preview in self
            .all_tabs_mut()
            .filter_map(|tab| tab.svg_preview.as_mut())
        {
            if let Some(job) = &preview.job {
                let result = job
                    .result
                    .recv()
                    .unwrap_or_else(|_| Err(RENDERER_FAILED.to_owned()));
                finish(preview, result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renderer_panic_never_reaches_the_host_panic_hook() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;
        use std::sync::atomic::Ordering;

        // The hook is process-wide. It counts only this test's panics, so another test
        // panicking meanwhile is passed through.
        const CONTAINED_PANIC: &str = "svg-preview-contained-panic";
        const OTHER_PANIC: &str = "svg-preview-other-thread-panic";
        let contained_seen = Arc::new(AtomicUsize::new(0));
        let other_seen = Arc::new(AtomicUsize::new(0));
        let original: Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync> =
            Arc::from(std::panic::take_hook());
        {
            let (original, contained_seen, other_seen) =
                (original.clone(), contained_seen.clone(), other_seen.clone());
            std::panic::set_hook(Box::new(move |info| {
                match info.payload().downcast_ref::<&str>() {
                    Some(&CONTAINED_PANIC) => contained_seen.fetch_add(1, Ordering::SeqCst),
                    Some(&OTHER_PANIC) => other_seen.fetch_add(1, Ordering::SeqCst),
                    _ => {
                        original(info);
                        0
                    },
                };
            }));
        }
        wrap_panic_hook();

        let drawn: Option<()> = contain_renderer_panics(|| std::panic::panic_any(CONTAINED_PANIC));
        let elsewhere = std::thread::spawn(|| std::panic::panic_any(OTHER_PANIC)).join();

        // Restore before asserting, so a failure here leaves the next test a sane hook.
        let _ = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| original(info)));

        assert!(drawn.is_none(), "a panicked draw gives no picture");
        let hook_runs = contained_seen.load(Ordering::SeqCst);
        assert_eq!(hook_runs, 0, "the host hook ran");
        assert!(elsewhere.is_err());
        let passed_on = other_seen.load(Ordering::SeqCst);
        assert_eq!(
            passed_on, 1,
            "another thread's panic must reach the host hook"
        );
        // The marker is cleared on the way out: this thread's later panics are not hidden.
        assert!(!CONTAINED.with(Cell::get));
    }

    #[test]
    fn a_picture_fits_the_room_in_its_own_proportions() {
        // Square pictures on cells twice as tall as wide take twice the columns.
        assert_eq!(fit_cells((10.0, 10.0), (40, 40), (1, 2)), (40, 20));
        assert_eq!(fit_cells((10.0, 10.0), (40, 10), (8, 16)), (20, 10));
        // The real cell size counts, not an assumed one.
        assert_eq!(fit_cells((10.0, 10.0), (40, 40), (10, 10)), (40, 40));
        // However thin, a picture keeps a cell, and the most a placeholder reaches.
        assert_eq!(fit_cells((1000.0, 1.0), (40, 40), (1, 2)), (40, 1));
        assert_eq!(fit_cells((10.0, 10.0), (900, 900), (10, 10)), (297, 297));
    }

    #[test]
    fn a_picture_wider_than_its_room_is_clipped_to_it() {
        let area = Rect::new(10, 5, 20, 10);
        assert_eq!(centered((10, 4), area), Rect::new(15, 8, 10, 4));
        assert_eq!(centered((90, 90), area), area);
    }

    #[test]
    fn a_huge_pane_is_drawn_at_the_pixel_cap() {
        let key = SvgKey {
            version: 0,
            cells: (297, 297),
            cell_px: (20, 20),
            kitty: true,
        };
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
        let drawn = raster(source, key, Some(FIRST_ID)).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(drawn.cells, (297, 297));
        let SvgPaint::Placeholder {
            payload: Some(payload),
            ..
        } = drawn.paint
        else {
            panic!("not drawn for Kitty");
        };
        assert!(
            payload.contains(",s=2000,v=2000,"),
            "5940 px a side, capped"
        );
    }

    #[test]
    fn ids_stay_in_the_upper_half_of_a_placeholders_24_bits() {
        let mut rasters = SvgRasters {
            issued: FIRST_ID - 1,
            sent: Vec::new(),
        };
        assert_eq!(rasters.next_id(), 0x00ff_ffff);
        assert_eq!(rasters.next_id(), FIRST_ID);
    }
}
