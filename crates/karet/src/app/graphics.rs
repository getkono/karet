//! Kitty image output and graphical caret state.

use std::io;
use std::io::Write;
use std::time::Duration;
use std::time::Instant;

use base64::Engine as _;
use karet_editor::resolve_folds;
use karet_fileview::image;
use karet_fileview::image::GraphicsProtocol;
#[cfg(any(feature = "images", feature = "pdf"))]
use karet_session::ViewId;
#[cfg(any(feature = "images", feature = "pdf"))]
use ratatui::layout::Rect;

use crate::app::App;
use crate::app::GRAPHICS_CARET_BLINK_INTERVAL;
use crate::keymap::Focus;
use crate::tab::TabKind;

/// The Kitty id of the image or PDF page an image tab shows: outside the 24 bits the
/// markdown preview's images use, so deleting one never deletes the other.
#[cfg(any(feature = "images", feature = "pdf"))]
const TAB_IMAGE_ID: u32 = 0x4b41_5202;

/// The image or PDF page an image tab has on the terminal, and where. It is sent
/// again whenever any of this changes.
#[cfg(any(feature = "images", feature = "pdf"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ShownImage {
    /// The view the image belongs to: stable, so a focus switch is seen as a change.
    view: ViewId,
    /// The document page shown, since paging leaves the view unchanged; `0` for an image.
    page: usize,
    /// The cells the image is scaled into.
    area: Rect,
    /// The main content area around it. A terminal resize clears the screen, and the
    /// image with it, even when the image's own box lands on the same cells; this
    /// changes with every such resize.
    main_rect: Rect,
}

/// Stable Kitty image id used only for the graphical editor caret.
const CARET_IMAGE_ID: u32 = 0x4b41_5201;
const CARET_IMAGE_WIDTH: u16 = 32;
const CARET_IMAGE_HEIGHT: u16 = 64;
const CARET_BAR_WIDTH: u16 = 3;

/// One Kitty graphical caret placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct GraphicsCaret {
    /// Cursor cell column, 0-based.
    pub(super) x: u16,
    /// Cursor cell row, 0-based.
    pub(super) y: u16,
}

impl GraphicsCaret {
    /// Build the escape sequences that delete any previous caret placement and draw
    /// an RGBA bar scaled into this cell, its payload chunked to the Kitty limit.
    fn escape(self) -> String {
        let payload = base64::engine::general_purpose::STANDARD.encode(caret_rgba());
        let keys = format!(
            "a=T,i={CARET_IMAGE_ID},f=32,s={CARET_IMAGE_WIDTH},v={CARET_IMAGE_HEIGHT},c=1,r=1,z=1,C=1,q=2"
        );
        format!(
            "{}\x1b[{};{}H{}",
            delete_graphics_caret(),
            self.y + 1,
            self.x + 1,
            image::kitty_chunked(&payload, &keys, ",q=2")
        )
    }
}

/// Delete the graphical editor caret image, leaving unrelated Kitty images alone.
fn delete_graphics_caret() -> String {
    image::kitty_delete_image(CARET_IMAGE_ID)
}

fn caret_rgba() -> Vec<u8> {
    let px = usize::from(CARET_IMAGE_WIDTH) * usize::from(CARET_IMAGE_HEIGHT);
    let mut rgba = Vec::with_capacity(px * 4);
    for _y in 0..CARET_IMAGE_HEIGHT {
        for x in 0..CARET_IMAGE_WIDTH {
            if x < CARET_BAR_WIDTH {
                rgba.extend_from_slice(&[235, 239, 245, 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    rgba
}

impl App {
    /// Tell the markdown preview how to paint images this frame: as Kitty unicode
    /// placeholders when the terminal draws them, on the cell size the terminal
    /// reports now (a font or zoom change re-sizes every image).
    pub(super) fn sync_preview_graphics(&mut self) {
        if let Ok(size) = crossterm::terminal::window_size()
            && size.width > 0
            && size.height > 0
            && size.columns > 0
            && size.rows > 0
        {
            self.caps.cell_px = (
                u32::from(size.width) / u32::from(size.columns),
                u32::from(size.height) / u32::from(size.rows),
            );
        }
        let kitty = self.caps.graphics == GraphicsProtocol::Kitty && self.caps.placeholders;
        self.preview_images.configure(kitty, self.caps.cell_px);
    }

    /// Delete every image the preview transmitted, before the editor exits.
    pub(super) fn release_preview_graphics(&self) {
        let output = self.preview_images.teardown();
        #[cfg(feature = "svg")]
        let output = output + &self.svg_rasters.teardown();
        if !output.is_empty() {
            let mut stdout = io::stdout();
            let _ = write!(stdout, "{output}");
            let _ = stdout.flush();
        }
    }

    /// Transmit or clear the active tab's Kitty image after a frame is drawn.
    pub(super) fn flush_graphics(&mut self) {
        if self.caps.graphics != GraphicsProtocol::Kitty {
            return;
        }
        let mut stdout = io::stdout();
        // The preview's images: transmitted once, placed per cell box, deleted when
        // their pixels are dropped. Their placeholder cells were drawn with the frame.
        let preview = self.preview_images.take_output();
        #[cfg(feature = "svg")]
        let preview = preview + &self.svg_raster_output();
        if !preview.is_empty() {
            let _ = write!(stdout, "{preview}");
            let _ = stdout.flush();
        }
        // Transmitting a rasterized image/PDF page needs a raster branch compiled in
        // (`images`/`pdf`); the graphical text caret below is independent of it.
        #[cfg(any(feature = "images", feature = "pdf"))]
        {
            let output = self.tab_image_output();
            if !output.is_empty() {
                let _ = write!(stdout, "{output}");
                let _ = stdout.flush();
            }
        }

        let caret = self.active_graphics_caret();
        match (caret, self.shown_graphics_caret) {
            (Some(next), shown) if shown != Some(next) => {
                let _ = write!(stdout, "{}", next.escape());
                let _ = stdout.flush();
                self.shown_graphics_caret = Some(next);
            },
            (None, Some(_)) => {
                let _ = write!(stdout, "{}", delete_graphics_caret());
                let _ = stdout.flush();
                self.shown_graphics_caret = None;
            },
            _ => {},
        }
    }

    /// The Kitty escapes that make the terminal show the image the frame just drawn
    /// reserved a box for: empty while that image is already in place, and a delete
    /// alone once no image is on screen.
    #[cfg(any(feature = "images", feature = "pdf"))]
    fn tab_image_output(&mut self) -> String {
        // The image, if any, belongs to the focused pane's active tab. Its pixels live
        // directly on an image tab, or in a document's page cache.
        let next = self.last_frame.image_area().and_then(|area| {
            let tab = self.tabs.get(self.active)?;
            let (page, image) = match &tab.kind {
                #[cfg(feature = "images")]
                TabKind::Image { image, .. } => (0, image),
                #[cfg(feature = "pdf")]
                TabKind::Document {
                    page,
                    rendered: Some((_, image)),
                    ..
                } => (*page, image),
                _ => return None,
            };
            let shown = ShownImage {
                view: tab.view,
                page,
                area,
                main_rect: self.last_frame.main_rect,
            };
            Some((shown, image))
        });
        let shown = next.as_ref().map(|(shown, _)| *shown);
        if shown == self.shown_image {
            return String::new();
        }
        let mut output = image::kitty_delete_image(TAB_IMAGE_ID);
        if let Some((ShownImage { area, .. }, image)) = next {
            output.push_str(&format!("\x1b[{};{}H", area.y + 1, area.x + 1));
            output.push_str(&image.kitty_escape_with_id(TAB_IMAGE_ID, area.width, area.height));
        }
        self.shown_image = shown;
        output
    }

    pub(super) fn active_graphics_caret(&self) -> Option<GraphicsCaret> {
        if !self.graphics_caret_visible(Instant::now()) {
            return None;
        }
        self.active_graphics_caret_position()
    }

    pub(super) fn active_graphics_caret_position(&self) -> Option<GraphicsCaret> {
        if !self.graphical_cursor_enabled() || self.keyboard.focus() != Focus::Editor {
            return None;
        }
        let tab = self.tabs.get(self.active)?;
        let TabKind::Code {
            buffer,
            folds,
            folded,
            ..
        } = &tab.kind
        else {
            return None;
        };
        let fold_lines = resolve_folds(folds, folded);
        let (x, y) =
            tab.editor
                .primary_caret_cell(self.last_frame.editor_rect(), buffer, &fold_lines)?;
        Some(GraphicsCaret { x, y })
    }

    pub(super) fn graphics_caret_visible(&self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.graphics_caret_blink_epoch);
        let phase = elapsed.as_millis() / GRAPHICS_CARET_BLINK_INTERVAL.as_millis();
        phase.is_multiple_of(2)
    }

    /// When graphics next need a frame that no input asks for: the graphical caret's
    /// blink, or an SVG preview being drawn off the UI thread.
    pub(super) fn graphics_caret_next_wake(&self, now: Instant) -> Option<Duration> {
        let caret = self.caret_blink_wake(now);
        #[cfg(feature = "svg")]
        let caret = caret.into_iter().chain(self.svg_raster_wake()).min();
        caret
    }

    fn caret_blink_wake(&self, now: Instant) -> Option<Duration> {
        self.active_graphics_caret_position()?;
        let elapsed = now.saturating_duration_since(self.graphics_caret_blink_epoch);
        let interval_ms = GRAPHICS_CARET_BLINK_INTERVAL.as_millis();
        let elapsed_ms = elapsed.as_millis();
        let remaining_ms = interval_ms - (elapsed_ms % interval_ms);
        Some(Duration::from_millis(remaining_ms as u64))
    }

    pub(super) fn reset_graphics_caret_blink(&mut self) {
        self.graphics_caret_blink_epoch = Instant::now();
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn graphics_caret_escape_uses_a_cell_scaled_image_and_specific_delete() {
        let esc = GraphicsCaret { x: 4, y: 2 }.escape();
        // The previous caret goes first, by its id alone and with replies silenced.
        assert!(esc.starts_with(&image::kitty_delete_image(CARET_IMAGE_ID)));
        assert!(esc.contains(&format!("a=d,d=I,i={CARET_IMAGE_ID},q=2")));
        assert!(esc.contains("\x1b[3;5H"));
        assert!(esc.contains("s=32"));
        assert!(esc.contains("v=64"));
        assert!(esc.contains("c=1"));
        assert!(esc.contains("r=1"));
        assert!(esc.contains("z=1"));
    }

    #[test]
    fn graphics_caret_transmit_is_chunked_within_the_kitty_payload_limit() {
        let delete = image::kitty_delete_image(CARET_IMAGE_ID);
        let esc = GraphicsCaret { x: 0, y: 0 }.escape();
        let transmit = esc
            .strip_prefix(&delete)
            .and_then(|rest| rest.strip_prefix("\x1b[1;1H"))
            .unwrap_or_default();
        let mut keys = Vec::new();
        let mut payload = String::new();
        for escape in transmit.split_terminator("\x1b\\") {
            let body = escape.strip_prefix("\x1b_G").unwrap_or_default();
            let (head, data) = body.split_once(';').unwrap_or_default();
            assert!(data.len() <= 4096, "a chunk carries {} bytes", data.len());
            keys.push(head);
            payload.push_str(data);
        }
        // 8192 RGBA bytes are 10924 base64 bytes: three chunks.
        assert_eq!(keys.len(), 3);
        assert_eq!(
            keys[0],
            format!("a=T,i={CARET_IMAGE_ID},f=32,s=32,v=64,c=1,r=1,z=1,C=1,q=2,m=1")
        );
        assert_eq!(keys[1], "m=1,q=2");
        assert_eq!(keys[2], "m=0,q=2");
        let rgba = base64::engine::general_purpose::STANDARD
            .decode(payload)
            .unwrap_or_default();
        assert_eq!(rgba, caret_rgba());
    }

    #[test]
    fn graphics_caret_image_is_a_visible_bar_with_transparent_fill() {
        let rgba = caret_rgba();
        assert_eq!(
            rgba.len(),
            usize::from(CARET_IMAGE_WIDTH) * usize::from(CARET_IMAGE_HEIGHT) * 4
        );
        assert_eq!(&rgba[..4], &[235, 239, 245, 255]);
        let transparent = usize::from(CARET_BAR_WIDTH) * 4;
        assert_eq!(&rgba[transparent..transparent + 4], &[0, 0, 0, 0]);
    }

    /// An app on a Kitty terminal showing one wide image tab, and that tab's output
    /// for its first frame.
    #[cfg(feature = "images")]
    fn app_showing_image() -> (App, String) {
        let mut app = crate::app::tests::support::app();
        app.caps.graphics = GraphicsProtocol::Kitty;
        app.push_tab(image_tab("wide.png"));
        let first = output_at(&mut app, 100, 30);
        (app, first)
    }

    #[cfg(feature = "images")]
    fn image_tab(name: &str) -> crate::tab::Tab {
        crate::tab::Tab::new(
            name.to_owned(),
            TabKind::Image {
                path: name.into(),
                image: image::Image::from_rgba(vec![255; 40 * 10 * 4], 40, 10),
            },
        )
    }

    /// Draw a frame of the given size, then take what it needs sent to the terminal.
    #[cfg(any(feature = "images", feature = "pdf"))]
    fn output_at(app: &mut App, width: u16, height: u16) -> String {
        let _ = crate::app::tests::support::frame(app, width, height);
        app.tab_image_output()
    }

    /// Whether `output` deletes the old image, then draws one into the current box.
    #[cfg(feature = "images")]
    fn places_in_the_current_box(app: &App, output: &str) -> bool {
        let area = app.last_frame.image_area().unwrap_or_default();
        output.starts_with(&format!(
            "{}\x1b[{};{}H\x1b_G",
            image::kitty_delete_image(TAB_IMAGE_ID),
            area.y + 1,
            area.x + 1
        )) && output.contains(&format!(
            "i={TAB_IMAGE_ID},f=32,s=40,v=10,c={},r={},",
            area.width, area.height
        ))
    }

    #[cfg(feature = "images")]
    #[test]
    fn a_tab_image_is_sent_once_while_nothing_moves() {
        let (mut app, first) = app_showing_image();
        assert!(places_in_the_current_box(&app, &first));
        assert_eq!(output_at(&mut app, 100, 30), "");
    }

    #[cfg(feature = "images")]
    #[test]
    fn a_split_and_a_moved_divider_place_the_tab_image_again() {
        use crate::command::Command;

        let (mut app, _) = app_showing_image();
        let whole = app.last_frame.image_area();
        // The split focuses its new pane, so focus goes back to the image's.
        app.dispatch(Command::SplitRight);
        app.dispatch(Command::FocusNextPane);
        let output = output_at(&mut app, 100, 30);
        let halved = app.last_frame.image_area();
        assert_ne!(halved, whole);
        assert!(places_in_the_current_box(&app, &output));

        app.dispatch(Command::ResizePaneRight);
        let output = output_at(&mut app, 100, 30);
        assert_ne!(app.last_frame.image_area(), halved);
        assert!(places_in_the_current_box(&app, &output));
    }

    #[cfg(feature = "images")]
    #[test]
    fn a_resize_places_the_tab_image_again_even_in_an_unchanged_box() {
        let (mut app, _) = app_showing_image();
        // Centring rounds down, so these two heights put the box on the same rows. The
        // terminal erased the image between them all the same.
        let _ = output_at(&mut app, 100, 33);
        let before = app.last_frame.image_area();
        let output = output_at(&mut app, 100, 34);
        assert_eq!(app.last_frame.image_area(), before);
        assert!(places_in_the_current_box(&app, &output));
    }

    #[cfg(feature = "images")]
    #[test]
    fn another_image_in_the_same_box_replaces_the_first() {
        let (mut app, _) = app_showing_image();
        let before = app.last_frame.image_area();
        app.push_tab(image_tab("other.png"));
        let output = output_at(&mut app, 100, 30);
        assert_eq!(app.last_frame.image_area(), before);
        assert!(places_in_the_current_box(&app, &output));
    }

    #[cfg(feature = "images")]
    #[test]
    fn leaving_an_image_tab_deletes_the_image_once() {
        let (mut app, _) = app_showing_image();
        app.push_tab(crate::app::tests::support::text_tab("t.rs", "x"));
        assert_eq!(
            output_at(&mut app, 100, 30),
            image::kitty_delete_image(TAB_IMAGE_ID)
        );
        assert_eq!(output_at(&mut app, 100, 30), "");
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn a_turned_page_is_sent_though_its_box_is_the_same() -> Result<(), karet_pdf::PdfError> {
        const PDF: &[u8] = b"%PDF-1.4\n\
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
2 0 obj<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>endobj\n\
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>>endobj\n\
4 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>>endobj\n\
trailer<</Size 5/Root 1 0 R>>\n%%EOF";
        let doc = karet_pdf::Document::load(PDF.to_vec())?;
        let mut app = crate::app::tests::support::app();
        app.caps.graphics = GraphicsProtocol::Kitty;
        app.push_tab(crate::tab::Tab::new(
            "doc.pdf",
            TabKind::Document {
                path: "doc.pdf".into(),
                page_count: doc.page_count(),
                doc,
                page: 0,
                rendered: None,
                outline: Vec::new(),
            },
        ));
        assert!(!output_at(&mut app, 100, 30).is_empty());
        assert_eq!(output_at(&mut app, 100, 30), "");
        let before = app.last_frame.image_area();
        if let Some(TabKind::Document { page, .. }) =
            app.tabs.get_mut(app.active).map(|tab| &mut tab.kind)
        {
            *page = 1;
        }
        assert!(output_at(&mut app, 100, 30).contains(&format!("a=T,i={TAB_IMAGE_ID},")));
        assert_eq!(app.last_frame.image_area(), before);
        Ok(())
    }
}
