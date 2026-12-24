//! SVG rasterization: SVG source text in, an [`Image`] at any pixel size out.
//!
//! [`parse`] reads the source into an [`Svg`], whose [`rasterize`](Svg::rasterize)
//! draws it at whatever size the caller wants to show it, so it stays sharp there
//! rather than being resampled from one native size.
//!
//! A document is drawn from its own text and nothing else. What it refers to outside
//! itself (an `<image>` naming a file or a URL) is neither read nor fetched and is
//! left out of the picture; an image embedded as a `data:` URL is drawn. Scripts and
//! animation do not run. Text is set in the fonts installed on this machine, which
//! are read once, when the first document with text needs them.
//!
//! Both steps can take a while for a large document, so an interactive caller runs
//! them off its UI thread.

use std::sync::LazyLock;

use resvg::tiny_skia::Color;
use resvg::tiny_skia::Pixmap;
use resvg::tiny_skia::Transform;
use resvg::usvg;

use crate::image::Image;

/// The most pixels [`Svg::rasterize`] draws, and the most the images embedded in one
/// document may decode to in total: 4096 × 4096.
pub const MAX_PIXELS: u32 = 4096 * 4096;

/// The installed fonts, read when a document's text first needs one.
static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(usvg::FontdbResolver::system);

/// Errors parsing or rasterizing an SVG document.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SvgError {
    /// The source is not an SVG document, or not a well-formed one; the message says
    /// where.
    #[error("{0}")]
    Parse(String),
    /// The images embedded in the document decode to more than [`MAX_PIXELS`].
    #[error("the embedded images are too large")]
    EmbeddedTooLarge,
    /// The size asked for is zero, or more than [`MAX_PIXELS`].
    #[error("cannot draw at {0}×{1} pixels")]
    Size(u32, u32),
}

/// A parsed SVG document, ready to be drawn at any size.
#[derive(Clone, Debug)]
pub struct Svg {
    tree: usvg::Tree,
}

/// Parse SVG source text.
///
/// # Errors
/// Returns [`SvgError::Parse`] if `source` is not a well-formed SVG document, and
/// [`SvgError::EmbeddedTooLarge`] if the images embedded in it are too large to decode.
pub fn parse(source: &str) -> Result<Svg, SvgError> {
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            // The default opens the path it is given.
            resolve_string: Box::new(|_, _, _| None),
        },
        font: &*FONTS,
    };
    let tree = usvg::Tree::from_str(source, &usvg::Options::default(), &resolvers)
        .map_err(|error| SvgError::Parse(error.to_string()))?;
    if embedded_pixels(tree.root()) > f64::from(MAX_PIXELS) {
        return Err(SvgError::EmbeddedTooLarge);
    }
    Ok(Svg { tree })
}

/// The pixels every raster image drawn under `group` decodes to, counting one drawn
/// twice twice, as it is decoded for each.
fn embedded_pixels(group: &usvg::Group) -> f64 {
    let mut total = 0.0;
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => total += embedded_pixels(group),
            usvg::Node::Image(image) if !matches!(image.kind(), usvg::ImageKind::SVG(_)) => {
                total += f64::from(image.size().width()) * f64::from(image.size().height());
            },
            _ => {},
        }
        // Clip paths, masks, patterns, filter images and nested SVG documents.
        node.subroots(|root| total += embedded_pixels(root));
    }
    total
}

impl Svg {
    /// The document's own `(width, height)`, in CSS pixels: always positive.
    #[must_use]
    pub fn size(&self) -> (f32, f32) {
        let size = self.tree.size();
        (size.width(), size.height())
    }

    /// Draw the document into a `width`×`height` pixel image filled with the RGBA
    /// colour `background`, as large as fits with its proportions kept, centred.
    ///
    /// # Errors
    /// Returns [`SvgError::Size`] if either side is zero or the image would exceed
    /// [`MAX_PIXELS`].
    pub fn rasterize(
        &self,
        width: u32,
        height: u32,
        background: [u8; 4],
    ) -> Result<Image, SvgError> {
        let size_error = || SvgError::Size(width, height);
        if u64::from(width) * u64::from(height) > u64::from(MAX_PIXELS) {
            return Err(size_error());
        }
        let mut pixmap = Pixmap::new(width, height).ok_or_else(size_error)?;
        let [r, g, b, a] = background;
        pixmap.fill(Color::from_rgba8(r, g, b, a));
        let (own_width, own_height) = self.size();
        let (across, down) = (width as f32, height as f32);
        let scale = (across / own_width).min(down / own_height);
        let transform = Transform::from_scale(scale, scale).post_translate(
            (across - own_width * scale) / 2.0,
            (down - own_height * scale) / 2.0,
        );
        resvg::render(&self.tree, transform, &mut pixmap.as_mut());
        let rgba = pixmap
            .pixels()
            .iter()
            .flat_map(|pixel| {
                let color = pixel.demultiply();
                [color.red(), color.green(), color.blue(), color.alpha()]
            })
            .collect();
        Ok(Image::from_rgba(rgba, width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [u8; 4] = [255; 4];

    /// `body` inside a 10×10 SVG document.
    fn document(body: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{body}</svg>"#
        )
    }

    /// The pixel at `(x, y)` of `source` drawn at `width`×`height`, or `None` when it
    /// does not parse or draw.
    fn drawn(source: &str, (width, height): (u32, u32), (x, y): (u32, u32)) -> Option<[u8; 4]> {
        let image = parse(source).ok()?.rasterize(width, height, WHITE).ok()?;
        assert_eq!((image.width(), image.height()), (width, height));
        let at = (y * width + x) as usize * 4;
        image.rgba().get(at..at + 4)?.try_into().ok()
    }

    #[test]
    fn a_document_is_drawn_at_the_size_asked_for() {
        // The left half red, the right half blue: crisp at any size.
        let source = document(
            r##"<rect width="5" height="10" fill="#ff0000"/><rect x="5" width="5" height="10" fill="#0000ff"/>"##,
        );
        for side in [10, 40, 1000] {
            let left = drawn(&source, (side, side), (side / 2 - 1, side / 2));
            let right = drawn(&source, (side, side), (side / 2, side / 2));
            assert_eq!(left, Some([255, 0, 0, 255]), "{side}");
            assert_eq!(right, Some([0, 0, 255, 255]), "{side}");
        }
    }

    #[test]
    fn proportions_are_kept_and_the_rest_is_background() {
        let source = document(r##"<rect width="10" height="10" fill="#00ff00"/>"##);
        let size = (40, 20);
        assert_eq!(drawn(&source, size, (2, 10)), Some(WHITE));
        assert_eq!(drawn(&source, size, (37, 10)), Some(WHITE));
        assert_eq!(drawn(&source, size, (12, 10)), Some([0, 255, 0, 255]));
        assert_eq!(drawn(&source, size, (27, 10)), Some([0, 255, 0, 255]));
    }

    #[test]
    fn a_transparent_background_keeps_straight_alpha() {
        let source =
            document(r##"<rect width="10" height="10" fill="#ff0000" fill-opacity="0.5"/>"##);
        let pixel = parse(&source)
            .and_then(|svg| svg.rasterize(1, 1, [0; 4]))
            .map(|image| image.rgba().to_vec())
            .unwrap_or_default();
        assert_eq!(pixel.first(), Some(&255), "{pixel:?}");
        assert!(
            (127..=128).contains(pixel.get(3).unwrap_or(&0)),
            "{pixel:?}"
        );
    }

    #[test]
    fn the_size_is_the_documents_own() {
        let size = |source: &str| parse(source).map(|svg| svg.size()).ok();
        assert_eq!(size(&document("")), Some((10.0, 10.0)));
        assert_eq!(
            size(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 12"/>"#),
            Some((24.0, 12.0))
        );
    }

    #[test]
    fn what_is_not_svg_is_an_error_saying_why() {
        for source in ["", "plain text", "<svg", "<html/>", "<svg></g></svg>"] {
            let message = parse(source).err().map(|error| error.to_string());
            assert!(
                message.is_some_and(|message| !message.is_empty()),
                "{source}"
            );
        }
    }

    #[test]
    fn an_unusable_size_is_refused_before_anything_is_allocated() {
        let svg = parse(&document(""));
        for (width, height) in [(0, 10), (10, 0), (4097, 4096), (u32::MAX, u32::MAX)] {
            let drawn = svg
                .as_ref()
                .map(|svg| svg.rasterize(width, height, WHITE).err());
            assert!(matches!(drawn, Ok(Some(SvgError::Size(..)))));
        }
    }

    /// A PNG header claiming `width`×`height` pixels, base64-encoded, with no pixels.
    fn png_header(width: u32, height: u32) -> String {
        use base64::Engine as _;

        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn a_referenced_file_is_never_read() {
        // A real picture beside the reference that names it, by every spelling.
        let dir = std::env::temp_dir().join(format!("karet-svg-refs-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("red.svg");
        let red = document(r##"<rect width="10" height="10" fill="#ff0000"/>"##);
        assert!(std::fs::write(&path, &red).is_ok());
        let path = path.display().to_string();
        for href in [path.clone(), format!("file://{path}")] {
            for attribute in ["href", "xlink:href"] {
                let source = document(&format!(
                    r#"<image {attribute}="{href}" width="10" height="10"/>"#
                ));
                assert_eq!(drawn(&source, (10, 10), (5, 5)), Some(WHITE), "{source}");
            }
        }
        // Nor through a filter, nor from a document nested in this one.
        let filtered = document(&format!(
            r#"<filter id="f"><feImage href="{path}"/></filter><rect width="10" height="10" filter="url(#f)"/>"#
        ));
        assert_ne!(
            drawn(&filtered, (10, 10), (5, 5)),
            Some([255, 0, 0, 255]),
            "{filtered}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_embedded_image_is_drawn_unless_it_would_decode_too_large() {
        use base64::Engine as _;

        let nested = document(r##"<rect width="10" height="10" fill="#ff0000"/>"##);
        let nested = base64::engine::general_purpose::STANDARD.encode(nested);
        let source = document(&format!(
            r#"<image href="data:image/svg+xml;base64,{nested}" width="10" height="10"/>"#
        ));
        assert_eq!(
            drawn(&source, (10, 10), (5, 5)),
            Some([255, 0, 0, 255]),
            "a data: URL is part of the document"
        );

        let embed = |data: &str| {
            format!(r#"<image href="data:image/png;base64,{data}" width="10" height="10"/>"#)
        };
        let huge = embed(&png_header(60_000, 60_000));
        assert!(matches!(
            parse(&document(&huge)),
            Err(SvgError::EmbeddedTooLarge)
        ));
        // Hidden in a pattern, or in many copies, it still counts.
        let pattern = document(&format!(
            r#"<pattern id="p" width="1" height="1">{huge}</pattern><rect width="10" height="10" fill="url(#p)"/>"#
        ));
        assert!(matches!(parse(&pattern), Err(SvgError::EmbeddedTooLarge)));
        let large = embed(&png_header(4096, 4096));
        assert!(parse(&document(&large)).is_ok());
        assert!(matches!(
            parse(&document(&large.repeat(2))),
            Err(SvgError::EmbeddedTooLarge)
        ));
    }

    #[test]
    fn text_parses_whatever_fonts_are_installed() {
        assert!(drawn(&document(r#"<text y="8">hi</text>"#), (10, 10), (0, 0)).is_some());
    }
}
