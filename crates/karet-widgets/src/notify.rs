//! A toast-stack overlay: renders active [`Notification`]s as small cards stacked
//! in a corner, newest nearest the corner.
//!
//! The application owns notification lifetime (see its notification center); this
//! widget is a pure renderer. Because ratatui's `Widget::render` can't hand back the
//! per-card geometry the app needs for click hit-testing, [`Toasts::layout`] is a
//! pure function that both the renderer and the app's mouse handler call — it maps a
//! render area to one [`ToastSlot`] per shown notification.
//!
//! Each card is a [`ToastCard`]: a notification and how many identical copies of
//! it the application folded into it. From two copies up the count is drawn in the
//! card's bottom border, so a repeated message never grows or moves its card.

use karet_core::Notification;
use karet_core::ThemeRole;
use karet_core::severity_role;
use karet_theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Block;
use ratatui::widgets::Clear;
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;

/// Which screen corner the stack grows from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Corner {
    /// Anchor bottom-right; stack upward (VS Code style).
    BottomRight,
    /// Anchor top-right; stack downward.
    TopRight,
}

/// The rendered position of one toast, returned by [`Toasts::layout`] so the
/// application can hit-test clicks (dismiss on the `×` or anywhere on the card).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ToastSlot {
    /// The full card rectangle (including its border).
    pub rect: Rect,
    /// The `(column, row)` of the `×` close glyph.
    pub close: (u16, u16),
    /// The notification this card shows.
    pub id: karet_core::NotificationId,
}

/// The `×` glyph used to close a toast (matches the editor's tab-close glyph).
const CLOSE_GLYPH: &str = "\u{00d7}";
/// The leading severity bullet.
const BULLET: &str = "\u{25cf}";
const MAX_WIDTH: u16 = 72;
const MIN_WIDTH: u16 = 16;
const MARGIN_X: u16 = 1;
const MARGIN_Y: u16 = 1;
const GAP: u16 = 1;
/// The most cards [`Toasts`] draws at once; extras are summarized by a `+N more`
/// line. A consumer that needs to know which of its cards are hidden behind that
/// line (e.g. to move a repeat of one into view) reads this cap rather than
/// keeping its own copy.
pub const MAX_ACTIVE: usize = 5;

/// The `×N` count's widest form; larger counts saturate to it.
const COUNT_CAP: usize = 999;
/// The columns a card reserves for its widest count label (` ×999+ `) plus the
/// border's two corners and the one `─` kept right of the label.
const COUNT_RESERVE: u16 = 10;
// The count never widens a card: even the narrowest card holds the widest label.
const _: () = assert!(MIN_WIDTH >= COUNT_RESERVE);

/// One card in the stack: a notification and how many identical occurrences of it
/// the card stands for.
#[derive(Clone, Copy, Debug)]
pub struct ToastCard<'a> {
    /// The notification the card shows.
    pub notification: &'a Notification,
    /// How many identical occurrences the card stands for; `1` draws no count.
    pub count: usize,
}

impl<'a> ToastCard<'a> {
    /// A card for a single occurrence of `notification`.
    #[must_use]
    pub fn single(notification: &'a Notification) -> Self {
        Self {
            notification,
            count: 1,
        }
    }
}

/// The `×N` label drawn in a card's bottom border, or `None` below two
/// occurrences. Counts past [`COUNT_CAP`] read `×999+`.
#[must_use]
fn count_label(count: usize) -> Option<String> {
    match count {
        0 | 1 => None,
        n if n > COUNT_CAP => Some(format!("{CLOSE_GLYPH}{COUNT_CAP}+")),
        n => Some(format!("{CLOSE_GLYPH}{n}")),
    }
}

/// A toast-stack overlay over a slice of cards (newest first).
pub struct Toasts<'a> {
    /// The cards to show, newest first.
    pub cards: &'a [ToastCard<'a>],
    /// The active theme (for severity colors).
    pub theme: &'a Theme,
    /// Which corner the stack grows from.
    pub corner: Corner,
}

impl Toasts<'_> {
    fn card_width(note: &Notification, area: Rect) -> u16 {
        let available = area.width.saturating_sub(MARGIN_X.saturating_mul(2));
        let title = note
            .title
            .lines()
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or_default()
            .saturating_add(6);
        let body = note
            .body
            .as_deref()
            .unwrap_or_default()
            .lines()
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or_default()
            .saturating_add(2);
        u16::try_from(title.max(body))
            .unwrap_or(u16::MAX)
            .clamp(MIN_WIDTH, MAX_WIDTH.min(available))
    }

    /// The card height in rows for `note` at the given card `width`.
    fn card_height(note: &Notification, width: u16) -> u16 {
        let inner_w = width.saturating_sub(2);
        let title_width = usize::from(inner_w.saturating_sub(4)).max(1);
        let title_lines = crate::text::wrap(&note.title, title_width).len().max(1);
        let body_lines = note
            .body
            .as_deref()
            .filter(|body| !body.is_empty())
            .map_or(0, |body| {
                crate::text::wrap(body, usize::from(inner_w).max(1)).len()
            });
        2_u16.saturating_add(
            u16::try_from(title_lines.saturating_add(body_lines)).unwrap_or(u16::MAX),
        )
    }

    /// Compute the on-screen slot for each shown notification. Pure: no clock, no
    /// theme lookup. Cards tile without overlap inside `area`, capped at
    /// `MAX_ACTIVE` and at whatever fits vertically.
    #[must_use]
    pub fn layout(&self, area: Rect) -> Vec<ToastSlot> {
        let mut slots = Vec::new();
        if area.width < MIN_WIDTH.saturating_add(MARGIN_X.saturating_mul(2)) || area.height < 3 {
            return slots;
        }
        match self.corner {
            Corner::BottomRight => {
                let mut bottom = area.bottom().saturating_sub(MARGIN_Y);
                for note in self.cards.iter().take(MAX_ACTIVE).map(|c| c.notification) {
                    let width = Self::card_width(note, area);
                    let x = area.right().saturating_sub(MARGIN_X).saturating_sub(width);
                    let desired = Self::card_height(note, width);
                    let available = bottom.saturating_sub(area.y);
                    let h = if slots.is_empty() {
                        desired.min(available)
                    } else {
                        desired
                    };
                    if h < 3 {
                        break;
                    }
                    if bottom < area.y.saturating_add(h) {
                        break;
                    }
                    let top = bottom - h;
                    slots.push(Self::slot(note, x, top, width, h));
                    if top <= area.y.saturating_add(GAP) {
                        break;
                    }
                    bottom = top - GAP;
                }
            },
            Corner::TopRight => {
                let mut top = area.y.saturating_add(MARGIN_Y);
                for note in self.cards.iter().take(MAX_ACTIVE).map(|c| c.notification) {
                    let width = Self::card_width(note, area);
                    let x = area.right().saturating_sub(MARGIN_X).saturating_sub(width);
                    let desired = Self::card_height(note, width);
                    let available = area.bottom().saturating_sub(top);
                    let h = if slots.is_empty() {
                        desired.min(available)
                    } else {
                        desired
                    };
                    if h < 3 {
                        break;
                    }
                    if top.saturating_add(h) > area.bottom() {
                        break;
                    }
                    slots.push(Self::slot(note, x, top, width, h));
                    top = top.saturating_add(h).saturating_add(GAP);
                }
            },
        }
        slots
    }

    fn slot(note: &Notification, x: u16, top: u16, width: u16, h: u16) -> ToastSlot {
        let rect = Rect {
            x,
            y: top,
            width,
            height: h,
        };
        // The `×` sits on the title row (inner top), in the last inner column.
        let close = (rect.x + width.saturating_sub(2), top + 1);
        ToastSlot {
            rect,
            close,
            id: note.id,
        }
    }
}

/// Truncate `s` to `max` display columns, appending `…` when it overflows.
fn fit(s: &str, max: usize) -> String {
    crate::text::fit_end(s, max)
}

fn with_ellipsis(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let mut text = fit(s, max.saturating_sub(1));
    if text.ends_with('…') {
        return text;
    }
    while text.width() >= max {
        text.pop();
    }
    text.push('…');
    text
}

impl Widget for Toasts<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let slots = self.layout(area);
        let bg = self.theme.role(ThemeRole::StatusBarBackground).to_ratatui();
        for (card, slot) in self.cards.iter().zip(slots.iter()) {
            let note = card.notification;
            let color = self.theme.role(severity_role(note.severity)).to_ratatui();
            let rect = slot.rect;
            Clear.render(rect, buf);
            let block = Block::bordered()
                .border_style(Style::default().fg(color))
                .style(Style::default().bg(bg));
            let inner = block.inner(rect);
            block.render(rect, buf);
            render_count(card.count, rect, color, bg, buf);
            if inner.width == 0 || inner.height == 0 {
                continue;
            }
            let inner_w = inner.width as usize;
            let title_width = inner_w.saturating_sub(4).max(1);
            let title_lines = crate::text::wrap(&note.title, title_width);
            let body_lines = note
                .body
                .as_deref()
                .filter(|body| !body.is_empty())
                .map_or_else(Vec::new, |body| crate::text::wrap(body, inner_w));
            let total_lines = title_lines.len().saturating_add(body_lines.len());
            let visible_lines = usize::from(inner.height).min(total_lines);
            let truncated = visible_lines < total_lines;

            // Title row: a severity bullet, the title, and a right-aligned `×`.
            let mut title = title_lines.first().cloned().unwrap_or_default();
            if truncated && visible_lines == 1 {
                title = with_ellipsis(&title, title_width);
            }
            let title_w = title.width() + BULLET.width() + 1;
            let pad = inner_w.saturating_sub(title_w + CLOSE_GLYPH.width()).max(1);
            let title_line = Line::from(vec![
                Span::styled(format!("{BULLET} "), Style::default().fg(color)),
                Span::styled(
                    title,
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" ".repeat(pad)),
                Span::styled(CLOSE_GLYPH.to_string(), Style::default().fg(color)),
            ]);
            buf.set_line(inner.x, inner.y, &title_line, inner.width);

            let mut row = 1_usize;
            for continuation in title_lines.iter().skip(1) {
                if row >= visible_lines {
                    break;
                }
                let final_visible = truncated && row + 1 == visible_lines;
                let text = if final_visible {
                    with_ellipsis(continuation, inner_w.saturating_sub(2))
                } else {
                    continuation.clone()
                };
                let line = Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        text,
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                ]);
                buf.set_line(
                    inner.x,
                    inner
                        .y
                        .saturating_add(u16::try_from(row).unwrap_or(u16::MAX)),
                    &line,
                    inner.width,
                );
                row += 1;
            }

            let dim = self.theme.role(ThemeRole::LineNumber).to_ratatui();
            for body in &body_lines {
                if row >= visible_lines {
                    break;
                }
                let final_visible = truncated && row + 1 == visible_lines;
                let text = if final_visible {
                    with_ellipsis(body, inner_w)
                } else {
                    body.clone()
                };
                buf.set_line(
                    inner.x,
                    inner
                        .y
                        .saturating_add(u16::try_from(row).unwrap_or(u16::MAX)),
                    &Line::styled(text, Style::default().fg(dim)),
                    inner.width,
                );
                row += 1;
            }
        }

        // A `+N more` hint above the topmost card when the stack overflowed.
        let hidden = self.cards.len().saturating_sub(slots.len());
        if hidden > 0
            && let Some(top) = slots.iter().map(|s| s.rect.y).min()
            && top > area.y
        {
            let dim = self.theme.role(ThemeRole::LineNumber).to_ratatui();
            let x = slots.first().map_or(area.x, |s| s.rect.x);
            let more = format!("+{hidden} more");
            buf.set_line(
                x,
                top - 1,
                &Line::styled(more, Style::default().fg(dim)),
                area.width,
            );
        }
    }
}

/// Draw `count`'s label right-aligned in `rect`'s bottom border, leaving one `─`
/// between it and the corner: `└──────── ×12 ─┘`.
fn render_count(
    count: usize,
    rect: Rect,
    color: ratatui::style::Color,
    bg: ratatui::style::Color,
    buf: &mut Buffer,
) {
    let Some(label) = count_label(count) else {
        return;
    };
    let label = format!(" {label} ");
    let width = u16::try_from(label.width()).unwrap_or(u16::MAX);
    // Two corners and the trailing `─`; a card too narrow for that keeps its border.
    if rect.height < 2 || rect.width < width.saturating_add(3) {
        return;
    }
    let x = rect.right().saturating_sub(2).saturating_sub(width);
    let y = rect.bottom().saturating_sub(1);
    let line = Line::styled(
        label,
        Style::default()
            .fg(color)
            .bg(bg)
            .add_modifier(Modifier::BOLD),
    );
    buf.set_line(x, y, &line, width);
}

#[cfg(test)]
mod tests {
    use karet_core::NotificationId;
    use karet_core::NotificationKind;
    use karet_core::Severity;

    use super::*;

    fn note(id: u64, title: &str, body: Option<&str>) -> Notification {
        Notification {
            id: NotificationId(id),
            severity: Severity::Error,
            kind: NotificationKind::Io,
            title: title.to_string(),
            body: body.map(str::to_string),
            tag: None,
            timeout: None,
            dismissable: true,
        }
    }

    fn area() -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: 80,
            height: 24,
        }
    }

    #[test]
    fn layout_places_non_overlapping_cards_inside_area() {
        let a = area();
        let theme = Theme::dark();
        let notes = [note(1, "one", None), note(2, "two", Some("body"))];
        let refs: Vec<ToastCard> = notes.iter().map(ToastCard::single).collect();
        let toasts = Toasts {
            cards: &refs,
            theme: &theme,
            corner: Corner::BottomRight,
        };
        let slots = toasts.layout(a);
        assert_eq!(slots.len(), 2);
        for s in &slots {
            assert!(s.rect.right() <= a.right());
            assert!(s.rect.bottom() <= a.bottom());
            assert!(s.rect.x >= a.x);
        }
        // Newest (index 0) sits below the second card, and they do not overlap.
        assert!(slots[0].rect.y >= slots[1].rect.bottom());
    }

    #[test]
    fn close_glyph_is_on_the_title_row_at_the_right_edge() {
        let a = area();
        let theme = Theme::dark();
        let notes = [note(1, "hello", None)];
        let refs: Vec<ToastCard> = notes.iter().map(ToastCard::single).collect();
        let slots = Toasts {
            cards: &refs,
            theme: &theme,
            corner: Corner::BottomRight,
        }
        .layout(a);
        let s = slots[0];
        assert_eq!(s.close.1, s.rect.y + 1); // title row (inner top)
        assert_eq!(s.close.0, s.rect.x + s.rect.width - 2); // last inner column
    }

    #[test]
    fn caps_at_max_active() {
        let a = area();
        let theme = Theme::dark();
        let notes: Vec<Notification> = (0..8).map(|i| note(i, "n", None)).collect();
        let refs: Vec<ToastCard> = notes.iter().map(ToastCard::single).collect();
        let slots = Toasts {
            cards: &refs,
            theme: &theme,
            corner: Corner::BottomRight,
        }
        .layout(a);
        assert!(slots.len() <= MAX_ACTIVE);
    }

    #[test]
    fn tiny_area_yields_no_slots() {
        let theme = Theme::dark();
        let notes = [note(1, "x", None)];
        let refs: Vec<ToastCard> = notes.iter().map(ToastCard::single).collect();
        let tiny = Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        };
        let slots = Toasts {
            cards: &refs,
            theme: &theme,
            corner: Corner::BottomRight,
        }
        .layout(tiny);
        assert!(slots.is_empty());
    }

    #[test]
    fn fit_truncates_with_ellipsis() {
        assert_eq!(fit("hello", 10), "hello");
        assert_eq!(fit("hello world", 6), "hello\u{2026}");
        assert_eq!(fit("hello", 0), "");
    }

    #[test]
    fn long_titles_expand_and_wrap_instead_of_being_cut_off() {
        let a = area();
        let theme = Theme::dark();
        let notes = [note(
            1,
            "language server installation failed because the downloaded archive was invalid",
            None,
        )];
        let refs: Vec<ToastCard> = notes.iter().map(ToastCard::single).collect();
        let toasts = Toasts {
            cards: &refs,
            theme: &theme,
            corner: Corner::BottomRight,
        };
        let slots = toasts.layout(a);
        assert_eq!(slots.len(), 1);
        assert!(slots[0].rect.width > MIN_WIDTH);
        assert!(slots[0].rect.width <= MAX_WIDTH);
        assert!(slots[0].rect.height > 3);

        let mut buffer = Buffer::empty(a);
        toasts.render(a, &mut buffer);
        let rendered = (slots[0].rect.y..slots[0].rect.bottom())
            .map(|row| {
                (slots[0].rect.x..slots[0].rect.right())
                    .map(|column| buffer[(column, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("downloaded"), "toast:\n{rendered}");
        assert!(rendered.contains("archive"), "toast:\n{rendered}");
        assert!(rendered.contains("was invalid"), "toast:\n{rendered}");
    }

    #[test]
    fn oversized_toast_is_clamped_and_ellipsized() {
        let a = Rect::new(0, 0, 40, 6);
        let theme = Theme::dark();
        let notes = [note(1, &"long error message ".repeat(30), None)];
        let refs: Vec<ToastCard> = notes.iter().map(ToastCard::single).collect();
        let toasts = Toasts {
            cards: &refs,
            theme: &theme,
            corner: Corner::BottomRight,
        };
        let slots = toasts.layout(a);
        assert_eq!(slots.len(), 1);
        assert!(slots[0].rect.bottom() <= a.bottom());
        let mut buffer = Buffer::empty(a);
        toasts.render(a, &mut buffer);
        assert!(buffer.content.iter().any(|cell| cell.symbol() == "…"));
    }

    /// Render one card holding `count` occurrences into `area`, returning its slot
    /// and the text of its bottom border row.
    fn bottom_border(title: &str, count: usize, area: Rect) -> (ToastSlot, Buffer, String) {
        let theme = Theme::dark();
        let notes = [note(1, title, None)];
        let cards = [ToastCard {
            notification: &notes[0],
            count,
        }];
        let toasts = Toasts {
            cards: &cards,
            theme: &theme,
            corner: Corner::BottomRight,
        };
        let slot = toasts.layout(area).first().copied().unwrap_or(ToastSlot {
            rect: Rect::default(),
            close: (0, 0),
            id: NotificationId(0),
        });
        let mut buffer = Buffer::empty(area);
        toasts.render(area, &mut buffer);
        let row = slot.rect.bottom().saturating_sub(1);
        let text = (slot.rect.x..slot.rect.right())
            .map(|column| buffer[(column, row)].symbol())
            .collect::<String>();
        (slot, buffer, text)
    }

    #[test]
    fn count_label_starts_at_two_and_saturates_past_999() {
        assert_eq!(count_label(0), None);
        assert_eq!(count_label(1), None);
        assert_eq!(count_label(2).as_deref(), Some("×2"));
        assert_eq!(count_label(999).as_deref(), Some("×999"));
        assert_eq!(count_label(1000).as_deref(), Some("×999+"));
    }

    #[test]
    fn the_reserve_holds_the_widest_count_label() {
        let widest = count_label(COUNT_CAP + 1).unwrap_or_default();
        // A space either side, two corners and the trailing `─`.
        assert_eq!(widest.width() + 2 + 3, usize::from(COUNT_RESERVE));
    }

    #[test]
    fn a_single_occurrence_draws_a_plain_bottom_border() {
        let (_, _, text) = bottom_border("hello", 1, area());
        assert!(text.starts_with('└') && text.ends_with('┘'), "{text}");
        assert!(
            text.chars()
                .skip(1)
                .take_while(|c| *c != '┘')
                .all(|c| c == '─')
        );
    }

    #[test]
    fn the_count_sits_right_aligned_in_the_bottom_border() {
        for (count, label) in [(2, " ×2 "), (999, " ×999 "), (1000, " ×999+ ")] {
            let (_, _, text) = bottom_border("hello", count, area());
            assert!(text.ends_with(&format!("{label}─┘")), "{count}: {text}");
            assert!(text.starts_with("└─"), "{count}: {text}");
        }
    }

    #[test]
    fn the_count_is_bold_in_the_severity_colour() {
        let (slot, buffer, _) = bottom_border("hello", 12, area());
        let theme = Theme::dark();
        let color = theme.role(severity_role(Severity::Error)).to_ratatui();
        // `×` sits six columns in from the right edge: `×12 ─┘`.
        let cell = &buffer[(slot.rect.right() - 6, slot.rect.bottom() - 1)];
        assert_eq!(cell.symbol(), "×");
        assert_eq!(cell.fg, color);
        assert!(cell.modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn a_minimum_width_card_still_shows_the_widest_count() {
        let (slot, _, text) = bottom_border("x", 5000, area());
        assert_eq!(slot.rect.width, MIN_WIDTH);
        assert!(text.ends_with(" ×999+ ─┘"), "{text}");
    }

    #[test]
    fn the_narrowest_area_that_draws_a_card_still_shows_the_widest_count() {
        // Layout refuses an area narrower than this, so no laid-out card is ever
        // narrower than `MIN_WIDTH`, which holds the widest label.
        let narrow = Rect::new(0, 0, MIN_WIDTH + MARGIN_X * 2, 6);
        let (slot, _, text) = bottom_border("a title far wider than the card", 5000, narrow);
        assert_eq!(slot.rect.width, MIN_WIDTH);
        assert!(
            text.starts_with("└─") && text.ends_with(" ×999+ ─┘"),
            "{text}"
        );
        let (none, _, _) = bottom_border("x", 5000, Rect::new(0, 0, MIN_WIDTH + 1, 6));
        assert_eq!(none.rect, Rect::default(), "a narrower area draws no card");
    }

    #[test]
    fn a_card_too_narrow_for_its_count_keeps_a_plain_bottom_border() {
        // `render_count` guards a rect below the label, its corners and the `─`
        // kept right of it; draw it straight onto such cards.
        let theme = Theme::dark();
        let color = theme.role(severity_role(Severity::Error)).to_ratatui();
        for (count, width) in [(2, 6), (1000, 9), (1000, 4)] {
            let rect = Rect::new(0, 0, width, 3);
            let mut buffer = Buffer::empty(rect);
            Block::bordered().render(rect, &mut buffer);
            let before = buffer.clone();
            render_count(count, rect, color, color, &mut buffer);
            assert_eq!(buffer, before, "{count} in {width} columns");
            let row = (0..width)
                .map(|column| buffer[(column, 2)].symbol())
                .collect::<String>();
            assert!(row.starts_with('└') && row.ends_with('┘'), "{row}");
        }
        // At exactly the guard's width the label fits between both corners.
        let rect = Rect::new(0, 0, 10, 3);
        let mut buffer = Buffer::empty(rect);
        Block::bordered().render(rect, &mut buffer);
        render_count(1000, rect, color, color, &mut buffer);
        let row = (0..10)
            .map(|column| buffer[(column, 2)].symbol())
            .collect::<String>();
        assert_eq!(row, "└ ×999+ ─┘");
    }

    #[test]
    fn the_count_moves_neither_the_card_nor_its_close_glyph() {
        let (one, _, _) = bottom_border("hello", 1, area());
        for count in [2, 999, 1000] {
            let (many, _, _) = bottom_border("hello", count, area());
            assert_eq!(many.rect, one.rect);
            assert_eq!(many.close, one.close);
        }
    }
}
