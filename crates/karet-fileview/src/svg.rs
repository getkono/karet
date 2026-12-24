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
//! A document that would bring down the process rather than fail is refused: one whose
//! shapes, at the size asked for, reach so far that the renderer's arithmetic overflows,
//! one that needs more memory than any real picture does, and one whose elements nest,
//! or refer to each other, more than [`MAX_DEPTH`] deep. The renderer aborts on all
//! three, which no caller could catch, as the parser does on an endless CSS selector,
//! which counts towards that depth.
//!
//! Both steps can take a while for a large document, so an interactive caller runs
//! them off its UI thread. They recurse into the document, and so does dropping an
//! [`Svg`]: a caller that takes any document does all three on a thread with a stack of
//! [`STACK_SIZE`].

mod depth;

use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use resvg::tiny_skia::Color;
use resvg::tiny_skia::IntRect;
use resvg::tiny_skia::Pixmap;
use resvg::tiny_skia::Rect;
use resvg::tiny_skia::Transform;
use resvg::usvg;
use resvg::usvg::filtra_types::Primitive;
use resvg::usvg::tiny_skia_path::PathVerb;

use crate::image::Image;

/// The most pixels [`Svg::rasterize`] draws, and the most the images embedded in one
/// document may decode to in total: 4096 × 4096.
pub const MAX_PIXELS: u32 = 4096 * 4096;

/// The most pixels the intermediate pictures of one drawing may hold at once: 1 GiB of
/// them. Every group with its own opacity, clip, mask or filter is drawn on a layer the
/// size of the picture, and layers nest.
const MAX_LAYER_PIXELS: f64 = 16.0 * MAX_PIXELS as f64;

/// How many pixels from the picture's corner a curve may reach. tiny-skia clips a curve
/// in 32-bit floats and walks it in 16.16 fixed point; from about 2^20 pixels the error
/// can put a span outside the row it is written to, which panics, and panics again as
/// the row is dropped.
const MAX_CURVE_REACH: f32 = 131_072.0;

/// How many pixels away straight lines may reach. They are clipped exactly, and fail
/// only once their bounds overflow 32 bits, from about 2^29 pixels.
const MAX_LINE_REACH: f32 = 16_777_216.0;

/// The most levels deep a document may be. A level is an element inside another, or a
/// step to an element that another is drawn with: its pattern, clip path, mask, filter,
/// marker or `use` target. The levels of an SVG image embedded in it add to its own, and
/// so do some for a style sheet with a CSS selector of 32 parts or more: one for every 32.
pub const MAX_DEPTH: u32 = 4096;

/// The stack a thread needs to parse, draw and drop any document up to [`MAX_DEPTH`]
/// levels deep, in bytes. The costliest level found, a pattern filled with another, takes
/// under 7 KiB in a build without optimization, and 3 KiB in one with it.
pub const STACK_SIZE: usize = 64 * 1024 * 1024;

/// What an embedded SVG image counts for on top of its own levels: parsing starts afresh
/// for it, which takes as much stack as a few levels do.
const EMBEDDED_LEVELS: u32 = 4;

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
    /// The document is more than [`MAX_DEPTH`] levels deep.
    #[error("elements nest or refer to each other too deeply, or a CSS selector is too long")]
    TooDeep,
    /// The size asked for is zero, or more than [`MAX_PIXELS`].
    #[error("cannot draw at {0}×{1} pixels")]
    Size(u32, u32),
    /// At the size asked for, a shape reaches further than can be drawn reliably.
    #[error("a shape reaches too far outside the picture to be drawn")]
    TooFar,
    /// A pattern tile is larger than [`MAX_PIXELS`] at the size asked for, or the
    /// layers, masks and filters nested in the document need too much memory.
    #[error("the patterns, layers or filters need too much memory to be drawn")]
    TooMuchMemory,
}

/// A parsed SVG document, ready to be drawn at any size.
#[derive(Clone, Debug)]
pub struct Svg {
    tree: usvg::Tree,
}

/// Parse SVG source text.
///
/// The parser itself panics on a few documents whose filter regions or paint servers
/// have degenerate sizes. That unwinds, so a caller that must survive any input can
/// catch it.
///
/// # Errors
/// Returns [`SvgError::Parse`] if `source` is not a well-formed SVG document,
/// [`SvgError::TooDeep`] if it is more than [`MAX_DEPTH`] levels deep, and
/// [`SvgError::EmbeddedTooLarge`] if the images embedded in it are too large to decode.
pub fn parse(source: &str) -> Result<Svg, SvgError> {
    // What is not XML has no depth, and the parser says what is wrong with it.
    let own_depth = depth::measure(source).unwrap_or_default();
    if own_depth > MAX_DEPTH {
        return Err(SvgError::TooDeep);
    }
    // An embedded document is parsed while the one around it is. Where in that one it
    // stands is not known here, so it counts as standing at the deepest point.
    let depth_so_far = AtomicU32::new(own_depth);
    let too_deep = AtomicBool::new(false);
    let default_resolver = usvg::ImageHrefResolver::default_data_resolver();
    let resolve_data =
        |mime: &str, data: Arc<Vec<u8>>, options: &usvg::Options, resolvers: &usvg::Resolvers| {
            if !matches!(mime, "image/svg+xml" | "text/plain") {
                return default_resolver(mime, data, options, resolvers);
            }
            // Compressed SVG is not supported; left to the parser, it would be read unmeasured
            // where another crate turns that feature of it on.
            if data.starts_with(&[0x1f, 0x8b]) {
                return None;
            }
            let levels = std::str::from_utf8(&data).ok().and_then(depth::measure);
            let Some(levels) = levels else {
                return default_resolver(mime, data, options, resolvers);
            };
            let outside = depth_so_far.load(Ordering::Relaxed);
            let depth = outside
                .saturating_add(levels)
                .saturating_add(EMBEDDED_LEVELS);
            if depth > MAX_DEPTH {
                too_deep.store(true, Ordering::Relaxed);
                return None;
            }
            depth_so_far.store(depth, Ordering::Relaxed);
            let image = default_resolver(mime, data, options, resolvers);
            depth_so_far.store(outside, Ordering::Relaxed);
            image
        };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(resolve_data),
            // The default opens the path it is given.
            resolve_string: Box::new(|_, _, _| None),
        },
        font: &*FONTS,
    };
    let tree = usvg::Tree::from_str(source, &usvg::Options::default(), &resolvers)
        .map_err(|error| SvgError::Parse(error.to_string()))?;
    if too_deep.load(Ordering::Relaxed) {
        return Err(SvgError::TooDeep);
    }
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
        each_subroot(node, &mut |root| total += embedded_pixels(root));
    }
    total
}

/// Call `visit` with everything `node` draws from elsewhere in the tree: clip paths,
/// masks, patterns, filter images, flattened text and nested SVG documents.
fn each_subroot(node: &usvg::Node, visit: &mut dyn FnMut(&usvg::Group)) {
    node.subroots(&mut *visit);
    // That follows a clip path or a mask to the one applied to it, and stops there.
    if let usvg::Node::Group(group) = node {
        let nested = group.clip_path().and_then(usvg::ClipPath::clip_path);
        let deeper = nested.and_then(usvg::ClipPath::clip_path);
        for clip in std::iter::successors(deeper, |clip| clip.clip_path()) {
            visit(clip.root());
        }
        let nested = group.mask().and_then(usvg::Mask::mask);
        let deeper = nested.and_then(usvg::Mask::mask);
        for mask in std::iter::successors(deeper, |mask| mask.mask()) {
            visit(mask.root());
        }
    }
}

/// What a part of the document is drawn on: the picture, a layer or a pattern tile.
///
/// [`Canvas::draw`] walks the tree as resvg does, with the same transforms, but instead
/// of drawing adds up the pixels held at once.
#[derive(Clone, Copy)]
struct Canvas {
    width: u32,
    height: u32,
    /// What a filter's region is clipped to.
    filter_bounds: IntRect,
    /// Whether this is placed to the pixel where resvg places it, so that what misses it
    /// here is not drawn there either.
    exact: bool,
}

impl Canvas {
    /// A canvas whose filters may work on two more of it to every side, as resvg has it.
    fn new(width: u32, height: u32) -> Result<Self, SvgError> {
        let before = |side: u32| i32::try_from(side).unwrap_or(i32::MAX).saturating_mul(-2);
        let filter_bounds = IntRect::from_xywh(
            before(width),
            before(height),
            width.saturating_mul(5),
            height.saturating_mul(5),
        )
        .ok_or(SvgError::TooFar)?;
        Ok(Self {
            width,
            height,
            filter_bounds,
            exact: true,
        })
    }

    /// The same canvas, for content that resvg does not place on it to the pixel.
    fn inexact(self) -> Self {
        Self {
            exact: false,
            ..self
        }
    }

    fn pixels(&self) -> f64 {
        f64::from(self.width) * f64::from(self.height)
    }

    /// The most pixels held at once while drawing the children of `group`, beyond this
    /// canvas itself.
    fn draw(&self, group: &usvg::Group, transform: Transform) -> Result<f64, SvgError> {
        let mut most = 0.0_f64;
        for node in group.children() {
            let pixels = match node {
                usvg::Node::Group(group) => self.draw_group(group, transform)?,
                usvg::Node::Path(path) => self.draw_path(path, transform)?,
                usvg::Node::Text(text) => self.draw_group(text.flattened(), transform)?,
                usvg::Node::Image(image) => self.draw_image(image, transform)?,
            };
            most = most.max(pixels);
        }
        if most > MAX_LAYER_PIXELS {
            return Err(SvgError::TooMuchMemory);
        }
        Ok(most)
    }

    fn draw_group(&self, group: &usvg::Group, transform: Transform) -> Result<f64, SvgError> {
        let transform = transform.pre_concat(group.transform());
        if !group.should_isolate() {
            return self.draw(group, transform);
        }
        let layer = if !group.filters().is_empty() {
            self.filter_layer(group, transform)?
        } else if self.exact {
            self.plain_layer(group, transform)?
        } else {
            Some((*self, transform))
        };
        // A group with no area, or none in reach, is not drawn.
        let Some((layer, transform)) = layer else {
            return Ok(0.0);
        };
        let mut most = layer.draw(group, transform)?;
        for filter in group.filters() {
            // An image for each primitive, and what a primitive needs on the way.
            let images = layer.pixels() * (filter.nodes().len() + 4) as f64;
            most = most.max(images);
            let (sx, sy) = transform.get_scale();
            for node in filter.nodes() {
                if let Primitive::Image(root) = &node.primitive {
                    // Drawn on a part of the layer that only the filter works out.
                    let drawn = (layer.inexact()).draw(root, Transform::from_scale(sx, sy))?;
                    most = most.max(images + drawn);
                }
            }
        }
        // A clip path or a mask is drawn while the one it applies to is held. The groups
        // in a clip path are drawn on canvases of its own size, not on layers.
        let mut held = 0.0;
        for clip in std::iter::successors(group.clip_path(), |clip| clip.clip_path()) {
            held += layer.pixels();
            let transform = transform.pre_concat(clip.transform());
            let drawn = layer.inexact().draw(clip.root(), transform)?;
            most = most.max(held + drawn);
        }
        held = 0.0;
        for mask in std::iter::successors(group.mask(), |mask| mask.mask()) {
            // The rectangle the mask is confined to is filled like any shape.
            if reach(mask.rect().to_rect(), transform) > MAX_LINE_REACH {
                return Err(SvgError::TooFar);
            }
            held += 2.0 * layer.pixels();
            most = most.max(held + layer.draw(mask.root(), transform)?);
        }
        Ok(layer.pixels() + most)
    }

    /// The layer a `group` without filters is drawn on, as large as what it holds and two
    /// pixels more to every side, and the transform of its content there; `None` where
    /// that misses the canvas.
    ///
    /// Any filter inside is placed from the layer's corner, so this repeats the
    /// renderer's own arithmetic, down to what an `f32` rounds away.
    fn plain_layer(
        &self,
        group: &usvg::Group,
        transform: Transform,
    ) -> Result<Option<(Self, Transform)>, SvgError> {
        let place = || {
            let holds = group.layer_bounding_box()?.transform(transform)?;
            let whole = IntRect::from_xywh(
                (holds.x().floor() as i32).checked_sub(2)?,
                (holds.y().floor() as i32).checked_sub(2)?,
                (holds.width().ceil() as u32).checked_add(4)?,
                (holds.height().ceil() as u32).checked_add(4)?,
            )?;
            let placed = whole.intersect(&IntRect::from_xywh(0, 0, self.width, self.height)?)?;
            // The renderer takes the bounds through floats here as well, which moves edges
            // past 2^24.
            let within = Self {
                filter_bounds: self.filter_bounds.to_rect().round_out()?,
                ..*self
            };
            Some((within, placed, (holds.x(), holds.y())))
        };
        place()
            .map(|(within, placed, start)| within.layer_at(placed, start, transform))
            .transpose()
    }

    /// The layer covering `placed` of this canvas, for content that starts at `(x, y)`.
    fn layer_at(
        &self,
        placed: IntRect,
        (x, y): (f32, f32),
        transform: Transform,
    ) -> Result<(Self, Transform), SvgError> {
        let bounds = self.filter_bounds;
        let filter_bounds = (bounds.x().checked_sub(placed.x()))
            .zip(bounds.y().checked_sub(placed.y()))
            .and_then(|(x, y)| IntRect::from_xywh(x, y, bounds.width(), bounds.height()))
            .ok_or(SvgError::TooFar)?;
        let layer = Self {
            width: placed.width(),
            height: placed.height(),
            filter_bounds,
            exact: self.exact,
        };
        let shift = Transform::from_translate(
            -(x - (x - placed.x() as f32)),
            -(y - (y - placed.y() as f32)),
        );
        Ok((layer, shift.pre_concat(transform)))
    }

    /// The layer a filtered `group` is drawn on, as large as its filters' region, and
    /// the transform of its content there. Filters work along the axes, so whatever
    /// rotates or skews the group is left for when the layer is drawn.
    ///
    /// The renderer turns the region and its bounds into `i32`s before it clips one to the
    /// other, cutting off what does not fit. Either one past that range is refused, and
    /// the rest is clipped as the renderer clips it. On an inexact canvas, where the
    /// renderer may find the two anywhere, they are taken to overlap as far as they can.
    fn filter_layer(
        &self,
        group: &usvg::Group,
        transform: Transform,
    ) -> Result<Option<(Self, Transform)>, SvgError> {
        let across = transform.sx.hypot(transform.ky);
        let down = transform.kx.hypot(transform.sy);
        let Some(upright) = Transform::from_row(
            transform.sx / across,
            transform.ky / across,
            transform.kx / down,
            transform.sy / down,
            0.0,
            0.0,
        )
        .invert() else {
            return Ok(None);
        };
        let transform = upright.pre_concat(transform);
        let region = (group.layer_bounding_box()).and_then(|region| region.transform(transform));
        let bounds = self.filter_bounds.to_rect().transform(upright);
        let (Some(region), Some(bounds)) = (region, bounds) else {
            return Ok(None);
        };
        if !(fits_i32(region.to_rect()) && fits_i32(bounds)) {
            return Err(SvgError::TooFar);
        }
        // Clipped in whole pixels: a region less than one past its bounds misses them as
        // floats, but is drawn.
        let whole = IntRect::from_xywh(
            region.x().floor() as i32,
            region.y().floor() as i32,
            region.width().ceil() as u32,
            region.height().ceil() as u32,
        );
        let (Some(whole), Some(bounds)) = (whole, bounds.round_out()) else {
            return Ok(None);
        };
        let placed = if self.exact {
            whole.intersect(&bounds)
        } else {
            let placed = IntRect::from_xywh(
                whole.x().clamp(bounds.left(), bounds.right() - 1),
                whole.y().clamp(bounds.top(), bounds.bottom() - 1),
                whole.width().min(bounds.width()),
                whole.height().min(bounds.height()),
            );
            Some(placed.ok_or(SvgError::TooFar)?)
        };
        let within = Self {
            filter_bounds: bounds,
            ..*self
        };
        placed
            .map(|placed| within.layer_at(placed, (region.x(), region.y()), transform))
            .transpose()
    }

    fn draw_path(&self, path: &usvg::Path, transform: Transform) -> Result<f64, SvgError> {
        if !path.is_visible() {
            return Ok(0.0);
        }
        let (across, down) = transform.get_scale();
        // The furthest a stroke reaches from its path: a mitre, or a square cap's corner.
        let stroke = path.stroke().map_or(0.0, |stroke| {
            let corner = match stroke.linejoin() {
                usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => stroke.miterlimit().get(),
                usvg::LineJoin::Round | usvg::LineJoin::Bevel => 1.0,
            };
            stroke.width().get() / 2.0 * corner.max(std::f32::consts::SQRT_2) * across.hypot(down)
        });
        let curved = (path.data().verbs().iter())
            .any(|verb| matches!(verb, PathVerb::Quad | PathVerb::Cubic));
        let reach = reach(path.data().bounds(), transform) + stroke;
        let most = if curved {
            MAX_CURVE_REACH
        } else {
            MAX_LINE_REACH
        };
        // The outline of a stroke may curve where its path does not.
        if !(reach <= most && stroke <= MAX_CURVE_REACH) {
            return Err(SvgError::TooFar);
        }
        let paints = [
            path.fill().map(usvg::Fill::paint),
            path.stroke().map(usvg::Stroke::paint),
        ];
        let mut most = 0.0_f64;
        for paint in paints.into_iter().flatten() {
            if let usvg::Paint::Pattern(pattern) = paint {
                most = most.max(self.draw_tile(pattern, transform)?);
            }
        }
        Ok(most)
    }

    /// A pattern's tile is drawn whole, however little of it shows.
    fn draw_tile(&self, pattern: &usvg::Pattern, transform: Transform) -> Result<f64, SvgError> {
        let (sx, sy) = transform.pre_concat(pattern.transform()).get_scale();
        let rect = pattern.rect();
        let (width, height) = ((rect.width() * sx).round(), (rect.height() * sy).round());
        if width == 0.0 || height == 0.0 {
            return Ok(0.0);
        }
        let pixels = f64::from(width) * f64::from(height);
        if pixels.is_nan() || pixels > f64::from(MAX_PIXELS) {
            return Err(SvgError::TooMuchMemory);
        }
        let tile = Self {
            width: width as u32,
            height: height as u32,
            ..*self
        };
        let scale = Transform::from_scale(width / rect.width(), height / rect.height());
        Ok(tile.pixels() + tile.draw(pattern.root(), scale)?)
    }

    fn draw_image(&self, image: &usvg::Image, transform: Transform) -> Result<f64, SvgError> {
        if !image.is_visible() {
            return Ok(0.0);
        }
        if let usvg::ImageKind::SVG(tree) = image.kind() {
            let nested = Self {
                exact: self.exact,
                ..Self::new(self.width, self.height)?
            };
            return Ok(nested.pixels() + nested.draw(tree.root(), transform)?);
        }
        let (width, height) = (image.size().width(), image.size().height());
        let within = Rect::from_xywh(0.0, 0.0, width, height)
            .is_some_and(|bounds| reach(bounds, transform) <= MAX_LINE_REACH);
        if !within {
            return Err(SvgError::TooFar);
        }
        Ok(f64::from(width) * f64::from(height))
    }
}

/// Whether every edge of `rect` is within the range of an `i32`.
fn fits_i32(rect: Rect) -> bool {
    // 2^31, which `i32::MAX` itself rounds up to as an `f32`.
    let end = -(i32::MIN as f32);
    rect.left() >= -end && rect.top() >= -end && rect.right() < end && rect.bottom() < end
}

/// The furthest from the origin, along either axis, that `bounds` reaches once
/// transformed; infinite where it is no number.
fn reach(bounds: Rect, transform: Transform) -> f32 {
    let along = |x: f32, y: f32, origin: f32| (x + y + origin).abs();
    let mut most = 0.0_f32;
    for x in [bounds.left(), bounds.right()] {
        for y in [bounds.top(), bounds.bottom()] {
            let at = [
                along(x * transform.sx, y * transform.kx, transform.tx),
                along(x * transform.ky, y * transform.sy, transform.ty),
            ];
            for distance in at {
                most = most.max(if distance.is_nan() {
                    f32::INFINITY
                } else {
                    distance
                });
            }
        }
    }
    most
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
    /// [`MAX_PIXELS`], and [`SvgError::TooFar`] or [`SvgError::TooMuchMemory`] if the
    /// document cannot safely be drawn at that size.
    pub fn rasterize(
        &self,
        width: u32,
        height: u32,
        background: [u8; 4],
    ) -> Result<Image, SvgError> {
        let size_error = || SvgError::Size(width, height);
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > u64::from(MAX_PIXELS) {
            return Err(size_error());
        }
        let (own_width, own_height) = self.size();
        let (across, down) = (width as f32, height as f32);
        let scale = (across / own_width).min(down / own_height);
        let transform = Transform::from_scale(scale, scale).post_translate(
            (across - own_width * scale) / 2.0,
            (down - own_height * scale) / 2.0,
        );
        Canvas::new(width, height)?.draw(self.tree.root(), transform)?;
        let mut pixmap = Pixmap::new(width, height).ok_or_else(size_error)?;
        let [r, g, b, a] = background;
        pixmap.fill(Color::from_rgba8(r, g, b, a));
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

    /// An `<image>` embedding the SVG document `source` as a `data:` URL.
    fn nested_image(source: &str) -> String {
        use base64::Engine as _;

        let data = base64::engine::general_purpose::STANDARD.encode(source);
        format!(r#"<image href="data:image/svg+xml;base64,{data}" width="10" height="10"/>"#)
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
        // Nor from a document nested in this one, whose own shapes are drawn.
        let nested = document(&format!(
            r##"<rect width="10" height="10" fill="#00ff00"/><image href="{path}" width="5" height="10"/>"##
        ));
        let nested = nested_image(&nested);
        assert_eq!(
            drawn(&document(&nested), (10, 10), (2, 5)),
            Some([0, 255, 0, 255])
        );
        // Nor through a filter.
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
        let nested = document(r##"<rect width="10" height="10" fill="#ff0000"/>"##);
        let source = document(&nested_image(&nested));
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
        // Nor does a chain of masks hide it, however long.
        for length in 1..=5 {
            let mut masks = format!(r#"<mask id="m0">{huge}</mask>"#);
            for link in 1..length {
                let previous = link - 1;
                masks.push_str(&format!(
                    r##"<mask id="m{link}" mask="url(#m{previous})"><rect width="10" height="10" fill="#fff"/></mask>"##
                ));
            }
            let last = length - 1;
            let masked = document(&format!(
                r#"{masks}<rect width="10" height="10" mask="url(#m{last})"/>"#
            ));
            assert!(
                matches!(parse(&masked), Err(SvgError::EmbeddedTooLarge)),
                "{length} masks"
            );
        }
        let large = embed(&png_header(4096, 4096));
        assert!(parse(&document(&large)).is_ok());
        assert!(matches!(
            parse(&document(&large.repeat(2))),
            Err(SvgError::EmbeddedTooLarge)
        ));
    }

    /// The error drawing `source` at `side` pixels square gives, if any.
    fn refusal(source: &str, side: u32) -> Option<SvgError> {
        parse(source)
            .and_then(|svg| svg.rasterize(side, side, WHITE))
            .err()
    }

    /// Each of these aborted the process, or could, before it was refused.
    #[test]
    fn a_shape_reaching_too_far_is_refused() {
        let far = [
            r#"<path d="M10 10 C 20 20 40 20 50 10 S 80 0 2000e5 10 A 5 6 30 1 0 20 20 z"/>"#,
            r#"<path d="M10 10 L 100000 10 A 1000000 6 30 1 0 20 20 z" stroke="red"/>"#,
            r#"<path d="M0 0 L 5e8 5 0 10 z"/>"#,
            r#"<path d="M0 0 L 10 5 0 10 z" stroke="red" stroke-width="1e7"/>"#,
            r#"<g transform="scale(1e6)"><circle r="1"/></g>"#,
            r#"<clipPath id="c"><circle r="1e7"/></clipPath><rect width="9" height="9" clip-path="url(#c)"/>"#,
            r#"<mask id="m"><circle r="1e7" fill="red"/></mask><rect width="9" height="9" mask="url(#m)"/>"#,
            r#"<mask id="m" maskUnits="userSpaceOnUse" x="-1e8" y="-1e8" width="2e8" height="2e8"><rect width="9" height="9" fill="red"/></mask><rect width="9" height="9" mask="url(#m)"/>"#,
            r#"<clipPath id="d"><rect width="9" height="9"/></clipPath><clipPath id="c"><rect width="9" height="9"/><circle cx="2e7" r="1e6" clip-path="url(#d)"/></clipPath><rect width="9" height="9" clip-path="url(#c)"/>"#,
            r#"<pattern id="p" width="1" height="1"><circle r="1e7"/></pattern><rect width="9" height="9" fill="url(#p)"/>"#,
        ];
        for body in far {
            let source = document(body);
            assert!(
                matches!(refusal(&source, 500), Some(SvgError::TooFar)),
                "{body}"
            );
            let nested = document(&nested_image(&source));
            assert!(
                matches!(refusal(&nested, 500), Some(SvgError::TooFar)),
                "nested: {body}"
            );
        }
    }

    /// The renderer cuts a filter's region off at the ends of `i32`, which can bring one
    /// it would miss back within its bounds: this one then asked for 59 TB and aborted.
    #[test]
    fn a_filter_region_past_the_renderers_integers_is_refused() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><filter id="f" filterUnits="userSpaceOnUse" x="6180" y="1.259e+05" width="1.537e+05" height="0.008283"><feOffset dx="1"/></filter><g transform="rotate(38.4)"><rect x="-78.07" width="0.407" height="0.01885" filter="url(#f)" transform="matrix(0.0046 -30.2 -0.000682 4.44 1083 -10.67)"/></g></svg>"##;
        assert!(matches!(refusal(source, 1000), Some(SvgError::TooFar)));
        let nested = document(&nested_image(source));
        assert!(matches!(refusal(&nested, 1000), Some(SvgError::TooFar)));
    }

    /// Turned by 45°, the bounds of a filter end at 4242.64 pixels, which the renderer
    /// rounds out to 4243: a region from 4242.8 is still drawn, and its shape with it.
    #[test]
    fn a_filter_region_is_clipped_to_whole_pixels() {
        let filtered = |x: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><filter id="f" filterUnits="userSpaceOnUse" x="{x}" y="0" width="100" height="100"><feOffset dx="1"/></filter><g transform="rotate(45)" filter="url(#f)"><path d="M10 10 C 20 20 40 20 50 10 S 80 0 2000e5 10 A 5 6 30 1 0 20 20 z"/></g></svg>"##
            )
        };
        assert!(matches!(
            refusal(&filtered("4242.8"), 1000),
            Some(SvgError::TooFar)
        ));
        // One that starts past the last of those pixels is not drawn at all.
        assert!(refusal(&filtered("4243.2"), 1000).is_none());
    }

    /// Either one alone past the range is enough: the region, with its bounds upright and
    /// small, or the bounds, with a skew so flat that undoing it stretches them past it.
    #[test]
    fn a_filter_region_or_its_bounds_past_the_renderers_integers_is_refused() {
        let filtered = |x: &str, transform: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><filter id="f" filterUnits="userSpaceOnUse" x="{x}" y="0" width="1000" height="10"><feOffset dx="1"/></filter><g transform="{transform}" filter="url(#f)"><rect width="10" height="10"/></g></svg>"##
            )
        };
        let refused = |x, transform| refusal(&filtered(x, transform), 1000);
        assert!(refused("0", "matrix(1 0 0 1 0 0)").is_none());
        assert!(matches!(
            refused("3e9", "matrix(1 0 0 1 0 0)"),
            Some(SvgError::TooFar)
        ));
        assert!(refused("0", "matrix(1 0 1 1e-3 0 0)").is_none());
        assert!(matches!(
            refused("0", "matrix(1 0 1 1e-6 0 0)"),
            Some(SvgError::TooFar)
        ));
    }

    /// A 1000×1000 document whose filter's region, turned by 45°, starts at `x`, its
    /// bounds ending at about 4243, with `body` drawn after the definitions. The filtered
    /// group `#g` holds a pattern whose tile would take 4 TB.
    fn near_miss(x: &str, body: &str) -> String {
        let group = r##"<g id="g" transform="rotate(45)" filter="url(#f)"><rect x="4000" width="1000" height="100" fill="url(#p)"/></g>"##;
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><filter id="f" filterUnits="userSpaceOnUse" x="{x}" y="0" width="100" height="100"><feOffset dx="1"/></filter><pattern id="p" patternUnits="userSpaceOnUse" width="1000000" height="1000000"><rect width="5" height="5"/></pattern>{}</svg>"##,
            body.replace("{group}", group)
        )
    }

    /// The renderer rounds the region and its bounds from the corner of the layer they
    /// are on, so one that misses them on the picture was still drawn in here, asking for
    /// 4 TB.
    #[test]
    fn a_filter_region_is_clipped_from_the_corner_of_its_layer() {
        let layer = r#"<g opacity="0.5"><rect x="5" y="5" width="50" height="50"/>{group}</g>"#;
        assert!(refusal(&near_miss("4243.2", "{group}"), 1000).is_none());
        assert!(matches!(
            refusal(&near_miss("4243.2", layer), 1000),
            Some(SvgError::TooMuchMemory)
        ));
        // Two pixels on it misses them there too, and nothing in it is drawn.
        assert!(refusal(&near_miss("4245.2", layer), 1000).is_none());
    }

    /// Undoing the flat skew puts the bounds past 2^24, where the renderer rounds them to
    /// what an `f32` holds at every layer, filtered or not. That brought the region back
    /// within them, asking for 4 TB.
    #[test]
    fn filter_bounds_are_rounded_at_a_layer_without_filters() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><filter id="o" filterUnits="userSpaceOnUse" x="-30" y="-30" width="200" height="200"><feOffset dx="1"/></filter><filter id="f" filterUnits="userSpaceOnUse" x="41990637.5" y="-30.436" width="50" height="50"><feOffset dx="1"/></filter><pattern id="p" patternUnits="userSpaceOnUse" width="1000000" height="1000000"><rect width="5" height="5"/></pattern><g transform="matrix(1 0 1 4.763e-6 0 0)" filter="url(#o)"><rect x="26.08" y="21.16" width="31.89" height="3.86"/><g opacity="0.5"><rect x="-18.26" y="5.53" width="2.82" height="15.48"/><g transform="translate(4.452 -5.130)" filter="url(#f)"><rect x="4000" width="50" height="50" fill="url(#p)"/></g></g></g></svg>"##;
        assert!(matches!(refusal(source, 100), Some(SvgError::TooFar)));
    }

    #[test]
    fn a_shape_reaching_past_the_picture_is_still_drawn() {
        // A backdrop far larger than the page, and a circle through its middle.
        let source = document(
            r##"<rect x="-99999" y="-99999" width="199999" height="199999" fill="#ff0000"/><circle cx="1000" cy="5" r="995" fill="#0000ff"/>"##,
        );
        assert_eq!(
            drawn(&source, (500, 500), (100, 250)),
            Some([255, 0, 0, 255])
        );
        assert_eq!(
            drawn(&source, (500, 500), (400, 250)),
            Some([0, 0, 255, 255])
        );
    }

    #[test]
    fn an_oversized_pattern_tile_is_refused() {
        // `patternUnits` omitted, so the tile is 512 times the rectangle each way.
        let pattern = |attributes: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><pattern id="grid" width="512" height="512"{attributes}><rect width="512" height="512" fill="#ff0000"/></pattern><rect width="512" height="512" fill="url(#grid)"/></svg>"##
            )
        };
        let omitted = pattern("");
        assert!(matches!(
            refusal(&omitted, 1000),
            Some(SvgError::TooMuchMemory)
        ));
        let given = pattern(r#" patternUnits="userSpaceOnUse""#);
        assert_eq!(
            drawn(&given, (1000, 1000), (500, 500)),
            Some([255, 0, 0, 255])
        );
        // On a stroke as on a fill, and inside another pattern.
        let stroked = omitted.replace(r##"fill="url(#grid)""##, r##"stroke="url(#grid)""##);
        assert!(matches!(
            refusal(&stroked, 1000),
            Some(SvgError::TooMuchMemory)
        ));
    }

    #[test]
    fn layers_are_drawn_until_they_need_too_much_memory() {
        let nested = |attributes: &str, depth: usize| {
            document(&format!(
                r##"<mask id="m"><rect width="10" height="10" fill="#fff"/></mask><clipPath id="c"><rect width="10" height="10"/></clipPath><filter id="f"><feGaussianBlur stdDeviation="1"/></filter>{}<rect width="10" height="10" fill="#ff0000"/>{}"##,
                format!("<g {attributes}>").repeat(depth),
                "</g>".repeat(depth)
            ))
        };
        for attributes in [
            r#"opacity="0.99""#,
            r##"mask="url(#m)""##,
            r##"clip-path="url(#c)""##,
            r##"filter="url(#f)""##,
        ] {
            assert!(
                refusal(&nested(attributes, 4), 500).is_none(),
                "{attributes}"
            );
            // The same document, at a size where its layers are too much.
            assert!(
                matches!(
                    refusal(&nested(attributes, 40), 4096),
                    Some(SvgError::TooMuchMemory)
                ),
                "{attributes}"
            );
        }
    }

    /// `length` patterns, each filled with the one before it and the first one red, and a
    /// square filled with the last: every link is two levels.
    fn pattern_chain(length: usize) -> String {
        let mut body = String::new();
        let mut fill = "red".to_owned();
        for link in 0..length {
            body.push_str(&format!(
                r#"<pattern id="p{link}" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="{fill}"/></pattern>"#
            ));
            fill = format!("url(#p{link})");
        }
        document(&format!(
            r#"{body}<rect width="10" height="10" fill="{fill}"/>"#
        ))
    }

    /// What `draw` returns, run on the stack callers are told to provide.
    fn on_the_documented_stack<T: Send + 'static>(
        draw: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        std::thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn(draw)
            .ok()?
            .join()
            .ok()
    }

    #[test]
    fn a_reference_chain_is_drawn_up_to_the_limit_and_refused_past_it() {
        let deepest = pattern_chain(MAX_DEPTH as usize / 2 - 2);
        assert!(depth::measure(&deepest).is_some_and(|depth| depth > MAX_DEPTH - 4));
        let pixel = on_the_documented_stack(move || drawn(&deepest, (10, 10), (5, 5)));
        assert_eq!(pixel, Some(Some([255, 0, 0, 255])));

        // The second overflowed a 64 MiB stack when it was not refused.
        for length in [MAX_DEPTH as usize / 2, 20_000] {
            let chain = pattern_chain(length);
            assert!(matches!(parse(&chain), Err(SvgError::TooDeep)), "{length}");
        }
    }

    /// Each is a style sheet the parser applies to class `c` in a way easily misread.
    #[test]
    fn a_reference_in_a_style_sheet_counts_however_it_is_written() {
        for sheet in [
            ".c{fill:%}",
            // Only the text of a style sheet is part of it.
            ".c<!-- .z -->{fill:%}",
            ".c<a> .z</a>{fill:%}",
            // A selector ends at a slash.
            ".c/ .z{fill:%}",
            // An `@` without a name is skipped alone.
            "@ .c, .y;.z{fill:%}",
            // What looks like the second rule is a string in the first.
            ".c{x:f(');y:'}.z{';w:f(');fill:%}",
            // The statement ends in its string, and the next string holds a brace.
            "@import ';.c,.y[y='{x:f('');y:z}.z{fill:%}",
        ] {
            let styled = |length: usize| {
                let mut body = String::new();
                let mut fill = "red".to_owned();
                for link in 0..length {
                    let sheet = sheet.replace(".c", &format!(".c{link}"));
                    body.push_str(&format!(
                        r#"<style>{}</style><pattern id="p{link}" width="10" height="10" patternUnits="userSpaceOnUse"><rect class="c{link}" width="10" height="10"/></pattern>"#,
                        sheet.replace('%', &fill)
                    ));
                    fill = format!("url(#p{link})");
                }
                document(&format!(
                    r#"{body}<rect width="10" height="10" fill="{fill}"/>"#
                ))
            };
            let red = Some([255, 0, 0, 255]);
            assert_eq!(drawn(&styled(3), (10, 10), (5, 5)), red, "{sheet}");
            let chain = depth::measure(&styled(300));
            assert!(
                chain.is_some_and(|depth| depth >= 600),
                "{chain:?}: {sheet}"
            );
        }
    }

    #[test]
    fn a_long_selector_is_matched_up_to_the_limit_and_refused_past_it() {
        // Each part matches one more of the elements before the last.
        let parts = |count: usize| {
            document(&format!(
                r#"<style>{}.z{{fill:red}}</style>{}<rect class="z" width="10" height="10"/>"#,
                "*+".repeat(count),
                "<g/>".repeat(count)
            ))
        };
        let comments = |count: usize| {
            document(&format!(
                r#"<style>rect&gt;{} g,.z{{fill:red}}</style><rect class="z" width="10" height="10"/>"#,
                " /**/".repeat(count)
            ))
        };
        let limit = MAX_DEPTH as usize - 8;
        for longest in [parts(limit * 32), comments(limit * 32 / 17)] {
            assert!(depth::measure(&longest).is_some_and(|depth| depth > MAX_DEPTH - 16));
            let pixel = on_the_documented_stack(move || drawn(&longest, (10, 10), (5, 5)));
            assert_eq!(pixel, Some(Some([255, 0, 0, 255])));
        }
        // Both overflowed the documented stack when they were not refused, the second in
        // a build without optimization.
        for endless in [parts(400_000), comments(30_000)] {
            assert!(matches!(parse(&endless), Err(SvgError::TooDeep)));
        }
    }

    #[test]
    fn a_compressed_embedded_document_is_left_out() {
        // A red square, through gzip.
        const RED: &str = "H4sIAAAAAAAA/3XMTQqAIBBA4asMc4Bmql2ol0lTwX7Qwen4Uft2Dz54pvUI916OZjGJXAuRqg46D2eNNDEztR4RNHtJFkdGSCHHJF87U8MqPwhbLsViDR7JmXfjHg9oN1ZuAAAA";
        let image =
            format!(r#"<image href="data:image/svg+xml;base64,{RED}" width="10" height="10"/>"#);
        let below = r##"<rect width="10" height="10" fill="#00ff00"/>"##;
        for image in [image.replace("image/svg+xml", "text/plain"), image] {
            let pixel = drawn(&document(&format!("{below}{image}")), (10, 10), (5, 5));
            assert_eq!(pixel, Some([0, 255, 0, 255]));
        }
    }

    #[test]
    fn an_embedded_documents_depth_adds_to_the_one_around_it() {
        let around = |image: &str, chain: &str| chain.replace("</svg>", &format!("{image}</svg>"));
        let half = pattern_chain(MAX_DEPTH as usize / 4);
        let long = pattern_chain(MAX_DEPTH as usize / 2);
        // Side by side, the images are drawn one after the other.
        let image = nested_image(&half);
        let beside = document(&image.repeat(3));
        let parsed = on_the_documented_stack(move || parse(&beside).map(drop));
        assert!(matches!(parsed, Some(Ok(()))), "{parsed:?}");

        let filter = document(&format!(
            r#"<filter id="f">{}</filter><rect width="9" height="9" filter="url(#f)"/>"#,
            nested_image(&long).replace("<image", "<feImage")
        ));
        let untyped = nested_image(&long).replace("image/svg+xml", "text/plain");
        for source in [
            around(&image, &half),
            document(&nested_image(&around(&image, &half))),
            document(&nested_image(&long)),
            document(&untyped),
            filter,
        ] {
            let parsed = on_the_documented_stack(move || parse(&source).map(drop));
            assert!(matches!(parsed, Some(Err(SvgError::TooDeep))), "{parsed:?}");
        }
    }

    #[test]
    fn text_parses_whatever_fonts_are_installed() {
        assert!(drawn(&document(r#"<text y="8">hi</text>"#), (10, 10), (0, 0)).is_some());
    }

    /// An `feImage` is drawn a fraction of a pixel from where the check has it, enough
    /// for a group just off its edge there to be drawn: this one asked for 4 TB.
    #[test]
    fn a_group_just_off_a_filters_image_is_checked() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><pattern id="p" patternUnits="userSpaceOnUse" width="1000000" height="1000000"><rect width="5" height="5"/></pattern><defs><g id="g"><g opacity="0.5"><rect x="-20.2" y="10" width="18.2" height="9" fill="url(#p)"/></g><rect x="5" y="5" width="60" height="60"/></g></defs><filter id="f" filterUnits="userSpaceOnUse" primitiveUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"><feImage href="#g" x="0.3" y="0" width="90" height="90"/></filter><rect width="50" height="50" filter="url(#f)"/></svg>"##;
        assert!(matches!(
            refusal(source, 100),
            Some(SvgError::TooMuchMemory)
        ));
    }

    /// An `feImage` moved 1000 pixels to the left shows a filtered group that the check,
    /// which does not know of the move, has far past the bounds of its filter. Each of
    /// these asked for 4 TB: the group by itself, on a layer, and in a nested document.
    #[test]
    fn a_filtered_group_in_a_filters_image_is_checked_wherever_it_is() {
        let definitions = r##"<pattern id="p" patternUnits="userSpaceOnUse" width="1000000" height="1000000"><rect width="5" height="5"/></pattern><filter id="i" filterUnits="userSpaceOnUse" x="1010" y="0" width="50" height="50"><feOffset dx="1"/></filter>"##;
        let group =
            r##"<g filter="url(#i)"><rect x="1010" width="50" height="50" fill="url(#p)"/></g>"##;
        let layer = format!(
            r##"<filter id="w" filterUnits="userSpaceOnUse" x="900" y="0" width="200" height="90"><feOffset dx="1"/></filter><g filter="url(#w)">{group}</g>"##
        );
        let nested = nested_image(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="2000" height="100">{definitions}{group}</svg>"#
        ))
        .replace(r#"width="10" height="10""#, r#"width="2000" height="100""#);
        for shown in [group, &layer, &nested] {
            let source = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{definitions}<defs><g id="g">{shown}<rect x="5" y="5" width="60" height="60"/></g></defs><filter id="f" filterUnits="userSpaceOnUse" primitiveUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"><feImage href="#g" x="-1000" y="0" width="2000" height="90"/></filter><rect width="50" height="50" filter="url(#f)"/></svg>"##
            );
            assert!(
                matches!(refusal(&source, 100), Some(SvgError::TooMuchMemory)),
                "{shown}"
            );
        }
    }
}
