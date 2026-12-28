//! The box an image tab reserves on a Kitty terminal keeps the image's proportions.

use karet_fileview::image::GraphicsProtocol;
use karet_fileview::image::Image;
use ratatui::layout::Rect;

use crate::app::tests::support::app;
use crate::app::tests::support::frame;
use crate::tab::Tab;
use crate::tab::TabKind;

/// The pane's content area and the box reserved in it for a `width` by `height`
/// pixel image.
fn reserved(width: u32, height: u32) -> (Rect, Rect) {
    let mut app = app();
    app.caps.graphics = GraphicsProtocol::Kitty;
    app.tabs.push(Tab::new(
        "picture.png".to_owned(),
        TabKind::Image {
            path: "picture.png".into(),
            image: Image::from_rgba(Vec::new(), width, height),
        },
    ));
    app.active = app.tabs.len() - 1;
    let _ = frame(&mut app, 120, 40);
    let pane = app
        .last_frame
        .focused_frame()
        .map(|frame| frame.content_rect)
        .unwrap_or_default();
    (pane, app.last_frame.image_area().unwrap_or_default())
}

/// Whether `fit` sits in the middle of `pane`, give or take the odd cell.
fn centred(pane: Rect, fit: Rect) -> bool {
    let left = fit.x - pane.x;
    let right = pane.right() - fit.right();
    let above = fit.y - pane.y;
    let below = pane.bottom() - fit.bottom();
    left.abs_diff(right) <= 1 && above.abs_diff(below) <= 1
}

#[test]
fn a_wide_image_spans_the_pane_and_keeps_its_height_in_proportion() {
    let (pane, fit) = reserved(80, 10);
    assert_eq!(fit.width, pane.width);
    // A cell is twice as tall as it is wide, so 8:1 pixels are 16:1 cells.
    assert_eq!(fit.height, (f64::from(pane.width) / 16.0).round() as u16);
    assert!(fit.height < pane.height);
    assert!(centred(pane, fit), "{fit:?} in {pane:?}");
}

#[test]
fn a_tall_image_fills_the_height_and_keeps_its_width_in_proportion() {
    let (pane, fit) = reserved(10, 40);
    assert_eq!(fit.height, pane.height);
    // 1:4 pixels are 2:4 cells.
    assert_eq!(fit.width, (f64::from(pane.height) / 2.0).round() as u16);
    assert!(fit.width < pane.width);
    assert!(centred(pane, fit), "{fit:?} in {pane:?}");
}
