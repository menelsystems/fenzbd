//! Pure queue-ordering rules (sabnzbd `nzbqueue.py` §3.2).
//!
//! The queue is a `Vec<K>` in download order; priorities are looked up through a closure so
//! these functions don't care how jobs are stored. Higher priority values come first
//! (Repair 3 > Force 2 > High 1 > Normal 0 > Low -1 > Paused -2 > Stop -4 > Default -100).

use std::cmp::Reverse;

use fenzbd_core::Priority;

use crate::config::{SortDirection, SortField};

/// Index at which a job of priority `p` is inserted: the end of its priority group
/// (`bisect_right` on `-priority`).
pub(crate) fn insert_position<K: Copy>(
    order: &[K],
    prio: impl Fn(K) -> Priority,
    p: Priority,
) -> usize {
    order
        .iter()
        .position(|k| prio(*k).as_i8() < p.as_i8())
        .unwrap_or(order.len())
}

/// Inserts `key` at the end of its priority group; returns the position.
pub(crate) fn insert<K: Copy>(
    order: &mut Vec<K>,
    key: K,
    prio: impl Fn(K) -> Priority,
    p: Priority,
) -> usize {
    let at = insert_position(order, prio, p);
    order.insert(at, key);
    at
}

/// Removes `key` and re-inserts it at the end of the group for `new_priority` (the caller has
/// already updated the job's priority). Returns the new position, `None` if absent.
pub(crate) fn reposition<K: Copy + PartialEq>(
    order: &mut Vec<K>,
    key: K,
    prio: impl Fn(K) -> Priority,
    new_priority: Priority,
) -> Option<usize> {
    let cur = order.iter().position(|k| *k == key)?;
    order.remove(cur);
    Some(insert(order, key, prio, new_priority))
}

/// Target of a [`switch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwitchTarget<K> {
    /// Another job.
    Job(K),
    /// A queue index.
    Index(usize),
}

/// sabnzbd's `switch(id1, id2)`: moves `key` to the position of the target job (which shifts)
/// and may adopt its priority. Returns `(new_index, new_priority_of_key)`, or `None` when
/// either job is missing or both are the same (the API then reports `(-1, 0)`).
///
/// Priority rule: with an index target `i`, let `p3` be the priority of the job at `i + 1`
/// (if any). `key` adopts the target's priority when (`p2 != p1` and `p3 != p1`) or
/// `p2 > p1`; when there is no job at `i + 1`, or the target was given as a job id, it
/// always adopts the target's priority.
pub(crate) fn switch<K: Copy + PartialEq>(
    order: &mut Vec<K>,
    key: K,
    target: SwitchTarget<K>,
    prio: impl Fn(K) -> Priority,
) -> Option<(usize, Priority)> {
    let (target_key, index_hint) = match target {
        SwitchTarget::Job(k) => (k, None),
        SwitchTarget::Index(i) => (*order.get(i)?, Some(i)),
    };
    if target_key == key || !order.contains(&key) || !order.contains(&target_key) {
        return None;
    }
    let p1 = prio(key);
    let p2 = prio(target_key);
    let below = index_hint.and_then(|i| order.get(i + 1)).map(|k| prio(*k));
    let new_p = match below {
        Some(p3) if !((p2 != p1 && p3 != p1) || p2.as_i8() > p1.as_i8()) => p1,
        _ => p2,
    };
    let from = order.iter().position(|k| *k == key)?;
    let to = order.iter().position(|k| *k == target_key)?;
    let item = order.remove(from);
    order.insert(to, item);
    Some((to, new_p))
}

/// Sort keys of one job for [`sort`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SortKeys {
    pub name_lower: String,
    pub bytes: u64,
    pub avg_stamp: i64,
    pub remaining: u64,
    pub priority: Priority,
}

/// sabnzbd's `sort_queue`: a stable sort by the field (avg_age's direction is flipped so
/// "ascending" means oldest first... reversed like sabnzbd), then a stable sort by priority
/// descending to restore the grouping.
pub(crate) fn sort<K: Copy>(
    order: &mut [K],
    field: SortField,
    dir: SortDirection,
    keys: impl Fn(K) -> SortKeys,
) {
    let mut reverse = dir == SortDirection::Desc;
    if field == SortField::AvgAge {
        reverse = !reverse;
    }
    let mut decorated: Vec<(SortKeys, K)> = order.iter().map(|k| (keys(*k), *k)).collect();
    let cmp = |a: &SortKeys, b: &SortKeys| -> std::cmp::Ordering {
        match field {
            SortField::Name => a.name_lower.cmp(&b.name_lower),
            SortField::Size => a.bytes.cmp(&b.bytes),
            SortField::AvgAge => a.avg_stamp.cmp(&b.avg_stamp),
            SortField::RemainingBytes => a.remaining.cmp(&b.remaining),
            SortField::Remaining => {
                let frac = |k: &SortKeys| {
                    if k.bytes == 0 {
                        1.0
                    } else {
                        k.remaining as f64 / k.bytes as f64
                    }
                };
                frac(a).total_cmp(&frac(b))
            }
        }
    };
    if reverse {
        decorated.sort_by(|a, b| cmp(&b.0, &a.0));
    } else {
        decorated.sort_by(|a, b| cmp(&a.0, &b.0));
    }
    decorated.sort_by_key(|(k, _)| Reverse(k.priority.as_i8()));
    for (slot, (_, k)) in order.iter_mut().zip(decorated) {
        *slot = k;
    }
}

/// Moves `key` to `index` (clamped). Returns the final index.
pub(crate) fn move_to<K: Copy + PartialEq>(
    order: &mut Vec<K>,
    key: K,
    index: usize,
) -> Option<usize> {
    let cur = order.iter().position(|k| *k == key)?;
    order.remove(cur);
    let to = index.min(order.len());
    order.insert(to, key);
    Some(to)
}

/// Direction of a bulk file move (sabnzbd `move_*_bulk`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMove {
    /// One step towards the front, `n` times.
    Up(usize),
    /// One step towards the back, `n` times.
    Down(usize),
    /// To the front, keeping relative order.
    Top,
    /// To the back, keeping relative order.
    Bottom,
}

/// Bulk move of `selected` items inside `order` (sabnzbd O:1486-1552): up/down swap each
/// selected item with its neighbour unless the neighbour is selected too.
pub(crate) fn move_bulk<K: Copy + PartialEq>(order: &mut [K], selected: &[K], how: FileMove) {
    let is_sel = |k: &K| selected.contains(k);
    match how {
        FileMove::Up(n) => {
            for _ in 0..n {
                for i in 1..order.len() {
                    if is_sel(&order[i]) && !is_sel(&order[i - 1]) {
                        order.swap(i, i - 1);
                    }
                }
            }
        }
        FileMove::Down(n) => {
            for _ in 0..n {
                for i in (0..order.len().saturating_sub(1)).rev() {
                    if is_sel(&order[i]) && !is_sel(&order[i + 1]) {
                        order.swap(i, i + 1);
                    }
                }
            }
        }
        FileMove::Top => {
            let (mut sel, rest): (Vec<K>, Vec<K>) = order.iter().partition(|k| is_sel(k));
            sel.extend(rest);
            order.copy_from_slice(&sel);
        }
        FileMove::Bottom => {
            let (sel, mut rest): (Vec<K>, Vec<K>) = order.iter().partition(|k| is_sel(k));
            rest.extend(sel);
            order.copy_from_slice(&rest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Priority::*;
    use std::collections::HashMap;

    fn prios(list: &[(u32, Priority)]) -> (Vec<u32>, HashMap<u32, Priority>) {
        (
            list.iter().map(|(k, _)| *k).collect(),
            list.iter().copied().collect(),
        )
    }

    #[test]
    fn insert_at_end_of_group() {
        let (mut order, mut map) =
            prios(&[(1, Force), (2, High), (3, Normal), (4, Normal), (5, Low)]);
        map.insert(6, Normal);
        let at = insert(&mut order, 6, |k| map[&k], Normal);
        assert_eq!(at, 4);
        assert_eq!(order, vec![1, 2, 3, 4, 6, 5]);
        map.insert(7, Repair);
        assert_eq!(insert(&mut order, 7, |k| map[&k], Repair), 0);
        map.insert(8, Low);
        assert_eq!(
            insert(&mut order, 8, |k| map[&k], Low),
            order.len() - 1 + 1 - 1
        );
        assert_eq!(*order.last().unwrap(), 8);
    }

    #[test]
    fn reposition_on_priority_change() {
        let (mut order, mut map) = prios(&[(1, High), (2, Normal), (3, Normal), (4, Low)]);
        map.insert(4, High);
        assert_eq!(reposition(&mut order, 4, |k| map[&k], High), Some(1));
        assert_eq!(order, vec![1, 4, 2, 3]);
        map.insert(1, Normal);
        assert_eq!(reposition(&mut order, 1, |k| map[&k], Normal), Some(3));
        assert_eq!(order, vec![4, 2, 3, 1]);
        assert_eq!(reposition(&mut order, 99, |k| map[&k], Normal), None);
    }

    #[test]
    fn switch_semantics() {
        // Same priorities: plain move into the target's slot.
        let (mut order, map) = prios(&[(1, Normal), (2, Normal), (3, Normal)]);
        assert_eq!(
            switch(&mut order, 3, SwitchTarget::Job(1), |k| map[&k]),
            Some((0, Normal))
        );
        assert_eq!(order, vec![3, 1, 2]);

        // Target given as id with a different priority: adopt it.
        let (mut order, map) = prios(&[(1, High), (2, Normal), (3, Normal)]);
        assert_eq!(
            switch(&mut order, 3, SwitchTarget::Job(1), |k| map[&k]),
            Some((0, High))
        );

        // Index target: job below has our priority and target is lower → keep ours.
        let (mut order, map) = prios(&[(1, High), (2, Low), (3, High)]);
        // move 1 to index 1 (job 2, Low); below (index 2) is job 3 (High == p1) → keep High.
        assert_eq!(
            switch(&mut order, 1, SwitchTarget::Index(1), |k| map[&k]),
            Some((1, High))
        );
        assert_eq!(order, vec![2, 1, 3]);

        // Index target with higher priority → adopt.
        let (mut order, map) = prios(&[(1, Force), (2, Normal), (3, Normal)]);
        assert_eq!(
            switch(&mut order, 3, SwitchTarget::Index(0), |k| map[&k]),
            Some((0, Force))
        );

        // Index target, last element (no job below) → adopt.
        let (mut order, map) = prios(&[(1, Normal), (2, Low)]);
        assert_eq!(
            switch(&mut order, 1, SwitchTarget::Index(1), |k| map[&k]),
            Some((1, Low))
        );
        assert_eq!(order, vec![2, 1]);

        // Missing/same.
        let (mut order, map) = prios(&[(1, Normal), (2, Normal)]);
        assert_eq!(
            switch(&mut order, 1, SwitchTarget::Job(1), |k| map[&k]),
            None
        );
        assert_eq!(
            switch(&mut order, 1, SwitchTarget::Index(5), |k| map[&k]),
            None
        );
        assert_eq!(
            switch(&mut order, 9, SwitchTarget::Job(1), |k| map[&k]),
            None
        );
    }

    fn keys(name: &str, bytes: u64, age: i64, remaining: u64, p: Priority) -> SortKeys {
        SortKeys {
            name_lower: name.to_lowercase(),
            bytes,
            avg_stamp: age,
            remaining,
            priority: p,
        }
    }

    #[test]
    fn sort_by_fields_keeps_priority_groups() {
        let jobs: HashMap<u32, SortKeys> = [
            (1, keys("charlie", 300, 10, 300, Normal)),
            (2, keys("Alpha", 100, 30, 50, Normal)),
            (3, keys("bravo", 200, 20, 0, High)),
            (4, keys("delta", 50, 5, 50, Normal)),
        ]
        .into_iter()
        .collect();
        let mut order = vec![1, 2, 3, 4];
        sort(&mut order, SortField::Name, SortDirection::Asc, |k| {
            jobs[&k].clone()
        });
        assert_eq!(order, vec![3, 2, 1, 4]);
        sort(&mut order, SortField::Name, SortDirection::Desc, |k| {
            jobs[&k].clone()
        });
        assert_eq!(order, vec![3, 4, 1, 2]);
        sort(&mut order, SortField::Size, SortDirection::Asc, |k| {
            jobs[&k].clone()
        });
        assert_eq!(order, vec![3, 4, 2, 1]);
        // avg_age ascending = newest stamp first (direction flipped).
        sort(&mut order, SortField::AvgAge, SortDirection::Asc, |k| {
            jobs[&k].clone()
        });
        assert_eq!(order, vec![3, 2, 1, 4]);
        sort(&mut order, SortField::Remaining, SortDirection::Asc, |k| {
            jobs[&k].clone()
        });
        // fractions: 1 → 1.0, 2 → 0.5, 4 → 1.0
        assert_eq!(order, vec![3, 2, 1, 4]);
        sort(
            &mut order,
            SortField::RemainingBytes,
            SortDirection::Desc,
            |k| jobs[&k].clone(),
        );
        assert_eq!(order, vec![3, 1, 2, 4]);
    }

    #[test]
    fn move_job() {
        let mut order = vec![1, 2, 3, 4];
        assert_eq!(move_to(&mut order, 4, 1), Some(1));
        assert_eq!(order, vec![1, 4, 2, 3]);
        assert_eq!(move_to(&mut order, 1, 99), Some(3));
        assert_eq!(order, vec![4, 2, 3, 1]);
        assert_eq!(move_to(&mut order, 7, 0), None);
    }

    #[test]
    fn bulk_file_moves() {
        let mut v = vec![1, 2, 3, 4, 5];
        move_bulk(&mut v, &[3, 4], FileMove::Up(1));
        assert_eq!(v, vec![1, 3, 4, 2, 5]);
        move_bulk(&mut v, &[1, 3], FileMove::Up(1));
        assert_eq!(v, vec![1, 3, 4, 2, 5]);
        move_bulk(&mut v, &[1], FileMove::Down(2));
        assert_eq!(v, vec![3, 4, 1, 2, 5]);
        move_bulk(&mut v, &[2, 4], FileMove::Top);
        assert_eq!(v, vec![4, 2, 3, 1, 5]);
        move_bulk(&mut v, &[4, 3], FileMove::Bottom);
        assert_eq!(v, vec![2, 1, 5, 4, 3]);
    }
}
