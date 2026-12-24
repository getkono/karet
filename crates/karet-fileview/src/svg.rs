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
mod tests;
