//! Moving a selection through an ordered list.

use super::intent::Intent;

/// The item a movement `intent` lands on in `items`, starting from
/// `current`. With nothing selected yet (or a selection no longer in the
/// list), moving down starts at the first item and moving up at the last.
/// Intents that don't move a selection keep it.
///
/// ```
/// use gc_app::nav::{Intent, step};
///
/// let items = ["a", "b", "c"];
/// assert_eq!(step(&items, Some(&"a"), Intent::Down), Some("b"));
/// assert_eq!(step(&items, Some(&"c"), Intent::Down), Some("c"), "stops at the end");
/// assert_eq!(step(&items, None, Intent::Up), Some("c"));
/// assert_eq!(step(&items, Some(&"b"), Intent::Top), Some("a"));
/// assert_eq!(step(&items, Some(&"b"), Intent::Bottom), Some("c"));
/// ```
pub fn step<T: PartialEq + Clone>(items: &[T], current: Option<&T>, intent: Intent) -> Option<T> {
    let last = items.len().checked_sub(1)?;
    let at = current.and_then(|c| items.iter().position(|i| i == c));
    let index = match (intent, at) {
        (Intent::Down, Some(i)) => (i + 1).min(last),
        (Intent::Down, None) => 0,
        (Intent::Up, Some(i)) => i.saturating_sub(1),
        (Intent::Up, None) => last,
        (Intent::Top, _) => 0,
        (Intent::Bottom, _) => last,
        (_, Some(i)) => i,
        (_, None) => return None,
    };
    Some(items[index].clone())
}
