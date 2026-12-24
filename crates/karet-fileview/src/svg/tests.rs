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
    let source = document(r##"<rect width="10" height="10" fill="#ff0000" fill-opacity="0.5"/>"##);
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
