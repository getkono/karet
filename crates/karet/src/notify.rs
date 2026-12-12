//! The notification center: the app-side owner of notification lifetime.
//!
//! [`karet_core::Notification`] is clock-free; this center stamps each accepted
//! notification with the [`Instant`] it arrived so it can auto-expire transient ones
//! while keeping persistent errors until the user dismisses them. Expiry is pure with
//! respect to an injected "now", so the event loop can drive it from a timer and the
//! logic stays unit-testable. The same clock gives each card its age and time left
//! for the toast's footer, and [`NotificationCenter::next_wake`] schedules the
//! repaints that keep that text ticking without input.
//!
//! Identical untagged notifications stack: a repeat folds into the card already
//! showing it, adding to that card's count instead of filling the stack with
//! copies. The count lives here, not on [`Notification`], because it is a fact
//! about what the user has been shown rather than about any one message.

use std::time::Duration;
use std::time::Instant;

use karet_core::Notification;
use karet_core::NotificationId;
use karet_widgets::ToastCard;
use karet_widgets::duration;

/// A live notification, how many identical occurrences it stands for, and the
/// instants its age and its expiry run from.
struct Active {
    note: Notification,
    /// Expiry runs from here, so every repeat restarts it.
    last: Instant,
    /// The card's age runs from here: its latest occurrence, except that a
    /// progress update keeps the operation's start so the age reads as running
    /// time.
    since: Instant,
    /// Occurrences folded into this card; at least 1.
    count: usize,
    /// Whether the card reports a running operation (see
    /// [`NotificationCenter::push_progress`]).
    progress: bool,
}

impl Active {
    /// A fresh card for one occurrence of `note` arriving at `now`.
    fn new(note: Notification, now: Instant) -> Self {
        Self {
            note,
            last: now,
            since: now,
            count: 1,
            progress: false,
        }
    }

    /// How long until this card closes by itself as of `now`; `None` for a card
    /// that waits to be dismissed.
    fn remaining(&self, now: Instant) -> Option<Duration> {
        self.note
            .timeout
            .map(|t| t.saturating_sub(now.saturating_duration_since(self.last)))
    }
}

/// Whether `a` and `b` are the same message for stacking: every field the user
/// can see or that governs the card's lifetime matches. The id is the center's
/// own; the tag is excluded because tagged notifications replace rather than stack.
fn same_message(a: &Notification, b: &Notification) -> bool {
    a.severity == b.severity
        && a.kind == b.kind
        && a.title == b.title
        && a.body == b.body
        && a.timeout == b.timeout
        && a.dismissable == b.dismissable
}

/// Owns the active notification stack (newest last).
#[derive(Default)]
pub(crate) struct NotificationCenter {
    next_id: u64,
    active: Vec<Active>,
}

impl NotificationCenter {
    /// The most notifications shown at once: the widget's own cap, so the cards
    /// [`Self::stack`] treats as hidden behind "+N more" are the ones it hides.
    const MAX_ACTIVE: usize = karet_widgets::notify::MAX_ACTIVE;

    /// Accept `note`, assigning it a fresh [`NotificationId`], and return that id.
    ///
    /// A notification carrying a `tag` replaces any active notification with the same
    /// tag (so a repeated condition updates in place instead of stacking). An
    /// untagged one identical to an active untagged card (see [`same_message`])
    /// folds into it instead: see [`Self::stack`]. When the active stack is full,
    /// the oldest *transient* notification is evicted — a persistent error is never
    /// dropped to make room for a shorter-lived one.
    pub(crate) fn push(&mut self, mut note: Notification, now: Instant) -> NotificationId {
        if note.tag.is_none()
            && let Some(id) = self.stack(&note, now)
        {
            return id;
        }
        let id = NotificationId(self.next_id);
        self.next_id += 1;
        note.id = id;

        if let Some(tag) = note.tag.clone() {
            self.active
                .retain(|a| a.note.tag.as_deref() != Some(tag.as_str()));
        }

        if self.active.len() >= Self::MAX_ACTIVE
            && let Some(pos) = self.active.iter().position(|a| a.note.timeout.is_some())
        {
            self.active.remove(pos);
        }
        self.active.push(Active::new(note, now));
        id
    }

    /// Accept a progress update for the running operation `note.tag` names, and
    /// return the id of the card showing it.
    ///
    /// The first update is pushed like any tagged notification. Each later one
    /// rewrites that progress card in place: it keeps its id, its place and its
    /// start time, so its age reads as how long the operation has been running.
    /// Any other notification under the same tag — the operation's final outcome —
    /// replaces the card as [`Self::push`] does and starts again at `now`.
    pub(crate) fn push_progress(&mut self, mut note: Notification, now: Instant) -> NotificationId {
        let tag = note.tag.clone();
        if tag.is_some()
            && let Some(card) = self
                .active
                .iter_mut()
                .find(|a| a.progress && a.note.tag == tag)
        {
            note.id = card.note.id;
            card.note = note;
            card.last = now;
            return card.note.id;
        }
        let id = self.push(note, now);
        if let Some(card) = self.active.iter_mut().find(|a| a.note.id == id) {
            card.progress = true;
        }
        id
    }

    /// Fold `note` into the active untagged card showing the same message, if one
    /// exists, and return that card's id.
    ///
    /// The card counts one more occurrence and restarts both its age and its
    /// expiry from `now`, since a stack shows its latest occurrence. It
    /// keeps its id, so a click aimed at it still lands, and its place, so two
    /// alternating messages do not swap — unless it sits outside the newest
    /// [`Self::MAX_ACTIVE`], hidden behind "+N more", where a repeat would go
    /// unseen; then it moves to newest.
    fn stack(&mut self, note: &Notification, now: Instant) -> Option<NotificationId> {
        let pos = self
            .active
            .iter()
            .position(|a| a.note.tag.is_none() && same_message(&a.note, note))?;
        let hidden = pos < self.active.len().saturating_sub(Self::MAX_ACTIVE);
        let card = if hidden {
            let card = self.active.remove(pos);
            self.active.push(card);
            self.active.last_mut()?
        } else {
            self.active.get_mut(pos)?
        };
        card.count = card.count.saturating_add(1);
        card.last = now;
        card.since = now;
        Some(card.note.id)
    }

    /// Dismiss whatever card currently holds `tag`, if any.
    ///
    /// The counterpart to tagged replacement: a condition that ends (a download
    /// finishing, a worker going idle) has to be able to take its card away, not
    /// only overwrite it.
    pub(crate) fn dismiss_tagged(&mut self, tag: &str) {
        self.active.retain(|a| a.note.tag.as_deref() != Some(tag));
    }

    /// Dismiss the notification with `id`, if present.
    pub(crate) fn dismiss(&mut self, id: NotificationId) {
        self.active.retain(|a| a.note.id != id);
    }

    /// Dismiss the newest notification, if any.
    pub(crate) fn dismiss_latest(&mut self) {
        self.active.pop();
    }

    /// Dismiss every dismissable notification.
    pub(crate) fn dismiss_all(&mut self) {
        self.active.retain(|a| !a.note.dismissable);
    }

    /// Drop notifications whose relative `timeout` has elapsed as of `now`. Returns
    /// whether anything was removed (a repaint gate).
    pub(crate) fn expire(&mut self, now: Instant) -> bool {
        let before = self.active.len();
        self.active.retain(|a| match a.note.timeout {
            Some(t) => now.duration_since(a.last) < t,
            None => true,
        });
        self.active.len() != before
    }

    /// Whether there is nothing to show.
    pub(crate) fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// The active notifications, newest first (render order).
    pub(crate) fn active(&self) -> Vec<&Notification> {
        self.active.iter().rev().map(|a| &a.note).collect()
    }

    /// The active cards with their occurrence counts, ages and time left as of
    /// `now`, newest first (render order).
    pub(crate) fn cards(&self, now: Instant) -> Vec<ToastCard<'_>> {
        self.active
            .iter()
            .rev()
            .map(|a| ToastCard {
                notification: &a.note,
                count: a.count,
                age: now.saturating_duration_since(a.since),
                remaining: a.remaining(now),
            })
            .collect()
    }

    /// How long until something the cards show must change without input,
    /// expressed as a delay from `now`: the sooner of the exact next expiry
    /// ([`expire`](Self::expire) removing a card) and the next change to a shown
    /// card's age or countdown text. `None` with no cards, so the event loop parks
    /// on its other sources rather than ticking.
    ///
    /// Only the newest [`Self::MAX_ACTIVE`] cards count for text, since the rest
    /// are hidden behind "+N more". Text changes snap up to one shared
    /// one-second tick, anchored at the newest card's age, so however many cards
    /// tick the loop wakes at most once a second for them; a lone card wakes
    /// every second for its first minute, then every minute, then every hour.
    pub(crate) fn next_wake(&self, now: Instant) -> Option<Duration> {
        let expiry = self.active.iter().filter_map(|a| a.remaining(now)).min();
        let text = self
            .active
            .iter()
            .rev()
            .take(Self::MAX_ACTIVE)
            .map(|a| {
                let age = duration::age_changes_in(now.saturating_duration_since(a.since));
                a.remaining(now)
                    .map(duration::remaining_changes_in)
                    .map_or(age, |left| left.min(age))
            })
            .min();
        let anchor = self.active.last().map(|a| a.since);
        let text = text
            .zip(anchor)
            .map(|(change, anchor)| on_tick(now, change, anchor));
        expiry.into_iter().chain(text).min()
    }
}

/// The shared tick text changes snap to.
const TICK: Duration = Duration::from_secs(1);

/// The delay from `now` to the first [`TICK`] counted from `anchor` that falls
/// at or after `now + change`.
fn on_tick(now: Instant, change: Duration, anchor: Instant) -> Duration {
    let due = now.saturating_duration_since(anchor).saturating_add(change);
    // Past `u32::MAX` ticks (over a century) there is no tick left to snap to.
    let snapped = u32::try_from(due.as_nanos().div_ceil(TICK.as_nanos()))
        .ok()
        .and_then(|ticks| TICK.checked_mul(ticks))
        .unwrap_or(due);
    snapped.saturating_sub(now.saturating_duration_since(anchor))
}

#[cfg(test)]
mod tests {
    use karet_core::NotificationKind;
    use karet_core::Severity;

    use super::*;

    fn note(tag: Option<&str>, timeout: Option<Duration>) -> Notification {
        Notification {
            id: NotificationId(0),
            severity: Severity::Error,
            kind: NotificationKind::System,
            title: "t".to_string(),
            body: None,
            tag: tag.map(str::to_string),
            timeout,
            dismissable: true,
        }
    }

    /// An untagged persistent error titled `title`.
    fn titled(title: &str) -> Notification {
        Notification {
            title: title.to_string(),
            ..note(None, None)
        }
    }

    /// The active cards as `(title, count)`, newest first.
    fn stack(c: &NotificationCenter) -> Vec<(String, usize)> {
        c.cards(Instant::now())
            .iter()
            .map(|card| (card.notification.title.clone(), card.count))
            .collect()
    }

    #[test]
    fn ids_increase_monotonically() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        let a = c.push(titled("a"), now);
        let b = c.push(titled("b"), now);
        assert_eq!(a, NotificationId(0));
        assert_eq!(b, NotificationId(1));
    }

    #[test]
    fn expire_drops_elapsed_transient_keeps_persistent() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        c.push(note(None, Some(Duration::from_secs(1))), start);
        c.push(note(None, None), start); // persistent
        // Before the timeout, nothing expires.
        assert!(!c.expire(start));
        assert_eq!(c.active().len(), 2);
        // After it, only the transient one goes.
        let later = start + Duration::from_secs(2);
        assert!(c.expire(later));
        assert_eq!(c.active().len(), 1);
        assert!(c.active()[0].timeout.is_none());
    }

    #[test]
    fn tag_replaces_in_place() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        c.push(note(Some("vcs.status"), None), now);
        c.push(note(Some("vcs.status"), None), now);
        assert_eq!(c.active().len(), 1);
    }

    #[test]
    fn full_stack_never_evicts_a_persistent_error_for_a_transient() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        // Fill with persistent notifications.
        for i in 0..NotificationCenter::MAX_ACTIVE {
            c.push(titled(&i.to_string()), now);
        }
        // A transient arrival cannot displace a persistent; the stack grows past cap
        // only transiently and no persistent is lost.
        c.push(note(None, Some(Duration::from_secs(1))), now);
        assert_eq!(
            c.active().iter().filter(|n| n.timeout.is_none()).count(),
            NotificationCenter::MAX_ACTIVE
        );
    }

    #[test]
    fn dismiss_and_dismiss_all() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        let id = c.push(titled("a"), now);
        c.push(titled("b"), now);
        c.dismiss(id);
        assert_eq!(c.active().len(), 1);
        c.dismiss_all();
        assert!(c.is_empty());
    }

    #[test]
    fn five_hundred_identical_errors_are_one_card_one_dismiss_clears() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        for _ in 0..500 {
            c.push(titled("blame failed"), now);
        }
        assert_eq!(stack(&c), vec![("blame failed".to_string(), 500)]);
        c.dismiss_latest();
        assert!(c.is_empty());
    }

    #[test]
    fn a_repeat_keeps_the_cards_id() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        let first = c.push(titled("a"), now);
        let again = c.push(titled("a"), now);
        assert_eq!(first, again);
        assert_eq!(c.active()[0].id, first);
        // The next new card still draws a fresh id.
        assert_eq!(c.push(titled("b"), now), NotificationId(1));
    }

    #[test]
    fn alternating_messages_keep_their_places() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        for _ in 0..4 {
            c.push(titled("a"), now);
            c.push(titled("b"), now);
        }
        assert_eq!(stack(&c), vec![("b".to_string(), 4), ("a".to_string(), 4)]);
    }

    #[test]
    fn a_repeat_restarts_the_expiry() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        let three = Some(Duration::from_secs(3));
        c.push(note(None, three), start);
        let repeat = start + Duration::from_secs(2);
        c.push(note(None, three), repeat);
        assert_eq!(
            c.cards(repeat).first().and_then(|card| card.remaining),
            three
        );
        // Past the first occurrence's deadline, the card lives on.
        assert!(!c.expire(start + Duration::from_secs(4)));
        assert_eq!(stack(&c), vec![("t".to_string(), 2)]);
        // It closes three seconds after its last occurrence.
        assert!(c.expire(repeat + Duration::from_secs(3)));
        assert!(c.is_empty());
    }

    #[test]
    fn cards_age_from_their_latest_occurrence_and_count_down_their_timeout() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        let three = Some(Duration::from_secs(3));
        c.push(note(None, three), start);
        c.push(titled("persistent"), start);
        c.push(note(None, three), start + Duration::from_secs(1));
        let at = start + Duration::from_millis(2_500);
        let cards: Vec<_> = c
            .cards(at)
            .iter()
            .map(|card| (card.notification.title.clone(), card.age, card.remaining))
            .collect();
        assert_eq!(
            cards,
            vec![
                ("persistent".to_string(), Duration::from_millis(2_500), None),
                (
                    "t".to_string(),
                    Duration::from_millis(1_500),
                    Some(Duration::from_millis(1_500))
                ),
            ]
        );
    }

    /// A progress update titled `title` under the tag `op`.
    fn progress(title: &str) -> Notification {
        Notification {
            title: title.to_string(),
            ..note(Some("op"), None)
        }
    }

    #[test]
    fn progress_updates_keep_their_start_time_id_and_place() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        let first = c.push_progress(progress("downloading 10%"), start);
        c.push(titled("later"), start + Duration::from_secs(1));
        let update = start + Duration::from_secs(5);
        assert_eq!(c.push_progress(progress("downloading 90%"), update), first);
        let cards = c.cards(update + Duration::from_secs(2));
        let shown: Vec<_> = cards
            .iter()
            .map(|card| (card.notification.title.as_str(), card.age))
            .collect();
        assert_eq!(
            shown,
            vec![
                ("later", Duration::from_secs(6)),
                ("downloading 90%", Duration::from_secs(7)),
            ]
        );
        assert_eq!(cards.get(1).map(|card| card.notification.id), Some(first));
    }

    #[test]
    fn any_other_tagged_replacement_starts_again_now() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        let running = c.push_progress(progress("downloading"), start);
        let done = start + Duration::from_secs(5);
        // The outcome under the same tag replaces the progress card afresh.
        let outcome = c.push(progress("downloaded"), done);
        assert_ne!(outcome, running);
        let ages: Vec<_> = c.cards(done).iter().map(|card| card.age).collect();
        assert_eq!(ages, vec![Duration::ZERO]);
        // And a progress update after it is a new operation, not a resumed one.
        let again = done + Duration::from_secs(1);
        let restarted = c.push_progress(progress("downloading"), again);
        assert_ne!(restarted, outcome);
        let ages: Vec<_> = c.cards(again).iter().map(|card| card.age).collect();
        assert_eq!(ages, vec![Duration::ZERO]);
    }

    #[test]
    fn a_repeat_hidden_behind_more_moves_to_newest() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        let hidden = c.push(titled("old"), now);
        for i in 0..NotificationCenter::MAX_ACTIVE {
            c.push(titled(&i.to_string()), now);
        }
        assert_eq!(c.push(titled("old"), now), hidden);
        assert_eq!(stack(&c)[0], ("old".to_string(), 2));
        assert_eq!(
            c.cards(Instant::now()).len(),
            NotificationCenter::MAX_ACTIVE + 1
        );
    }

    /// Whether the widget lays out a card for `id` in a screen with room for
    /// every card it is willing to draw.
    fn drawn(c: &NotificationCenter, id: NotificationId) -> bool {
        let theme = karet_theme::Theme::dark();
        let cards = c.cards(Instant::now());
        let toasts = karet_widgets::Toasts {
            cards: &cards,
            theme: &theme,
            corner: karet_widgets::Corner::BottomRight,
        };
        let area = ratatui::layout::Rect::new(0, 0, 120, 200);
        toasts.layout(area).iter().any(|slot| slot.id == id)
    }

    #[test]
    fn the_card_moved_into_view_is_the_one_the_widget_hid() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        let hidden = c.push(titled("old"), now);
        let mut newest = hidden;
        for i in 0..NotificationCenter::MAX_ACTIVE {
            newest = c.push(titled(&i.to_string()), now);
        }
        let oldest_visible = c
            .cards(Instant::now())
            .get(NotificationCenter::MAX_ACTIVE - 1)
            .map(|card| card.notification.id);
        assert!(!drawn(&c, hidden), "the widget hides the oldest card");
        assert!(drawn(&c, newest));
        assert!(oldest_visible.is_some_and(|id| drawn(&c, id)));
        c.push(titled("old"), now);
        assert!(drawn(&c, hidden), "its repeat brings it back into view");
    }

    #[test]
    fn a_visible_repeat_stays_put_in_a_full_stack() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        for i in 0..NotificationCenter::MAX_ACTIVE {
            c.push(titled(&i.to_string()), now);
        }
        // "0" is the oldest card, still within the newest MAX_ACTIVE.
        c.push(titled("0"), now);
        assert_eq!(
            stack(&c).last(),
            Some(&("0".to_string(), 2)),
            "a visible card keeps its place"
        );
    }

    #[test]
    fn a_repeat_after_dismissal_starts_again_at_one() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        let id = c.push(titled("a"), now);
        c.push(titled("a"), now);
        c.dismiss(id);
        assert!(c.is_empty());
        let fresh = c.push(titled("a"), now);
        assert_ne!(fresh, id);
        assert_eq!(stack(&c), vec![("a".to_string(), 1)]);

        c.push(titled("a"), now);
        c.dismiss_all();
        c.push(titled("a"), now);
        assert_eq!(stack(&c), vec![("a".to_string(), 1)]);
    }

    #[test]
    fn tagged_cards_replace_and_never_count() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        let first = c.push(note(Some("vcs.status"), None), now);
        let second = c.push(note(Some("vcs.status"), None), now);
        assert_ne!(first, second, "a replacement is a new card");
        assert_eq!(stack(&c), vec![("t".to_string(), 1)]);
        // An untagged twin of a tagged card is its own card.
        c.push(note(None, None), now);
        assert_eq!(c.cards(Instant::now()).len(), 2);
        c.push(note(None, None), now);
        assert_eq!(stack(&c), vec![("t".to_string(), 2), ("t".to_string(), 1)]);
    }

    #[test]
    fn cards_differing_in_any_identity_field_stay_separate() {
        let base = titled("same");
        let variants = [
            Notification {
                severity: Severity::Warning,
                ..base.clone()
            },
            Notification {
                kind: NotificationKind::Io,
                ..base.clone()
            },
            Notification {
                title: "other".to_string(),
                ..base.clone()
            },
            Notification {
                body: Some("why".to_string()),
                ..base.clone()
            },
            Notification {
                timeout: Some(Duration::from_secs(3)),
                ..base.clone()
            },
            Notification {
                dismissable: false,
                ..base.clone()
            },
        ];
        for variant in variants {
            let mut c = NotificationCenter::default();
            let now = Instant::now();
            c.push(base.clone(), now);
            c.push(variant.clone(), now);
            assert_eq!(c.cards(Instant::now()).len(), 2, "{variant:?}");
            assert!(c.cards(Instant::now()).iter().all(|card| card.count == 1));
        }
    }

    const fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Every instant the event loop wakes for the notifications from `from` up to
    /// and including `until`, as offsets from `from`, with no input arriving.
    fn wakes(c: &NotificationCenter, from: Instant, until: Instant) -> Vec<Duration> {
        let mut at = from;
        let mut out = Vec::new();
        while let Some(wait) = c.next_wake(at) {
            assert!(!wait.is_zero(), "a zero wake at {:?}", at - from);
            at += wait;
            if at > until {
                break;
            }
            out.push(at - from);
        }
        out
    }

    #[test]
    fn no_cards_no_wake() {
        let mut c = NotificationCenter::default();
        let now = Instant::now();
        assert_eq!(c.next_wake(now), None);
        let id = c.push(titled("a"), now);
        assert!(c.next_wake(now).is_some());
        c.dismiss(id);
        assert_eq!(c.next_wake(now), None);
    }

    #[test]
    fn a_lone_card_wakes_by_the_second_then_minute_then_hour() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        c.push(titled("a"), start);
        for (at, wait) in [
            (Duration::ZERO, secs(1)),
            (ms(300), ms(700)),
            (ms(30_200), ms(800)),
            (secs(90), secs(30)),
            (secs(2 * 3_600), secs(3_600)),
        ] {
            assert_eq!(c.next_wake(start + at), Some(wait), "{at:?}");
        }
        assert_eq!(wakes(&c, start, start + secs(60)).len(), 60);
        assert_eq!(wakes(&c, start + secs(60), start + secs(3_600)).len(), 59);
        assert_eq!(
            wakes(&c, start + secs(3_600), start + secs(7_200)),
            vec![secs(3_600)]
        );
    }

    #[test]
    fn a_countdown_wakes_when_its_text_changes_and_exactly_at_expiry() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        c.push(note(None, Some(secs(3))), start);
        // `closes in 3s` reads `2s` once two seconds are left.
        assert_eq!(c.next_wake(start + ms(300)), Some(ms(700)));
        // A persistent card off the countdown's second boundaries anchors the
        // shared tick; the expiry still lands exactly.
        c.push(titled("b"), start + ms(500));
        assert_eq!(c.next_wake(start + ms(2_800)), Some(ms(200)));
        assert!(!c.expire(start + secs(3) - Duration::from_nanos(1)));
        assert!(c.expire(start + secs(3)));
    }

    #[test]
    fn several_cards_share_one_tick() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        for i in 0..NotificationCenter::MAX_ACTIVE {
            let offset = ms(200 * u64::try_from(i).unwrap_or_default());
            c.push(titled(&i.to_string()), start + offset);
        }
        let newest = start + ms(800);
        let ticks = wakes(&c, newest, newest + secs(60));
        // Unsnapped, five cards a fifth of a second apart would wake five times
        // a second.
        assert_eq!(ticks.len(), 60);
        assert!(ticks.windows(2).all(|pair| pair[1] - pair[0] == secs(1)));
    }

    #[test]
    fn cards_hidden_behind_more_never_wake_the_loop() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        let hidden = c.push(titled("hidden"), start);
        for i in 0..4 {
            c.push(titled(&i.to_string()), start + secs(60));
        }
        c.push(titled("newest"), start + secs(2 * 3_600 - 150));
        assert!(!drawn(&c, hidden));
        // The hidden card's age would turn `2h ago` in a tenth of a second; the
        // shown cards next change when the newest turns `3m ago`.
        let now = start + secs(2 * 3_600) - ms(100);
        assert_eq!(c.next_wake(now), Some(secs(30) + ms(100)));
    }

    #[test]
    fn the_soonest_expiry_wakes_the_loop() {
        let mut c = NotificationCenter::default();
        let start = Instant::now();
        c.push(note(None, Some(secs(5))), start);
        c.push(note(None, Some(secs(2))), start);
        c.push(note(None, None), start);
        assert_eq!(c.next_wake(start + ms(1_900)), Some(ms(100)));
    }
}
