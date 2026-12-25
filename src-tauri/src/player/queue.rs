//! M2-C in-memory playback queue model.
//!
//! The queue is authoritative in memory only (M2-C scope). `order` is the
//! fixed playback order (a permutation of item indices); `current_index` is
//! always the currently playing item index within `items` (never a position
//! inside the shuffled order).

use lyrion_core::{
    ApiError, ApiResult, QueueContext, QueueItemId, QueueSnapshot, RepeatMode, TrackSummary,
};
use std::hash::BuildHasher;
use std::hash::Hasher;

/// In-memory queue state owned exclusively by the PlayerService event loop.
#[derive(Debug, Clone)]
pub(crate) struct QueueModel {
    pub(crate) items: Vec<TrackSummary>,
    /// Aligned with `items`: `item_ids[i]` identifies the entry `items[i]`.
    item_ids: Vec<QueueItemId>,
    /// Monotonic counter for `QueueItemId` allocation; never wraps/reuses.
    next_item_id: u64,
    /// Item index in `items` of the currently playing track.
    current_index: Option<u32>,
    pub(crate) repeat: RepeatMode,
    shuffle: bool,
    context: Option<QueueContext>,
    revision: u64,
    /// Fixed playback order as a permutation of `items` indices. When shuffle
    /// is off this is `0..n`; when on it is a one-time shuffled permutation.
    order: Vec<u32>,
}

impl QueueModel {
    pub fn empty() -> Self {
        Self {
            items: Vec::new(),
            item_ids: Vec::new(),
            next_item_id: 0,
            current_index: None,
            repeat: RepeatMode::Off,
            shuffle: false,
            context: None,
            revision: 0,
            order: Vec::new(),
        }
    }

    /// Replace the queue contents and (optionally) its context. The current
    /// index is cleared; playback starts from the first item on next/load.
    /// Every new entry receives a fresh, never-reused `QueueItemId`.
    pub fn set_items(&mut self, items: Vec<TrackSummary>, context: Option<QueueContext>) {
        let mut item_ids = Vec::with_capacity(items.len());
        for _ in 0..items.len() {
            item_ids.push(self.allocate_item_id());
        }
        self.item_ids = item_ids;
        self.items = items;
        self.context = context;
        self.order = self.build_order();
        self.current_index = None;
        debug_assert_eq!(self.items.len(), self.item_ids.len());
        self.bump_revision();
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
        self.bump_revision();
    }

    /// Toggle shuffle. When enabling or disabling, regenerate the fixed order
    /// while keeping `current_index` (an item index) unchanged so the current
    /// track identity is preserved.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        if self.shuffle == shuffle {
            return;
        }
        self.shuffle = shuffle;
        self.order = self.build_order();
        self.bump_revision();
    }

    /// Current queue entry (item index), used by queue snapshot tests and the
    /// eventual PlayerService snapshot sync. Kept as part of the queue API even
    /// though the audio engine is the authoritative source for playback state.
    #[allow(dead_code)]
    pub fn current_track(&self) -> Option<&TrackSummary> {
        self.current_index.and_then(|i| self.items.get(i as usize))
    }

    /// Current track id in the queue (item identity, not shuffled position).
    #[allow(dead_code)]
    pub fn current_track_id(&self) -> Option<String> {
        self.current_track().map(|t| t.id.clone())
    }

    /// Current queue item duration in milliseconds.
    #[allow(dead_code)]
    pub fn current_duration_ms(&self) -> Option<u64> {
        self.current_track()
            .and_then(|t| t.duration_ms)
            .map(|d| d as u64)
    }

    pub fn current_index(&self) -> Option<u32> {
        self.current_index
    }

    /// Internal F5-1 API; exposed over IPC in the next phase.
    #[allow(dead_code)]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Internal F5-1 API; exposed over IPC in the next phase.
    #[allow(dead_code)]
    pub fn item_ids(&self) -> &[QueueItemId] {
        &self.item_ids
    }

    /// Internal F5-1 API; exposed over IPC in the next phase.
    #[allow(dead_code)]
    pub fn item_id_at(&self, index: u32) -> Option<&QueueItemId> {
        self.item_ids.get(index as usize)
    }

    pub fn current_item_id(&self) -> Option<&QueueItemId> {
        self.current_index
            .and_then(|index| self.item_ids.get(index as usize))
    }

    /// True when `queue_item_id` identifies the current queue entry. Uses the
    /// entry id, never a track id, so duplicate tracks stay distinguishable.
    pub fn is_current_item(&self, queue_item_id: &QueueItemId) -> bool {
        self.current_item_id() == Some(queue_item_id)
    }

    /// Locate an entry by its queue-entry identity (never by track id).
    pub fn find_index_by_item_id(&self, queue_item_id: &QueueItemId) -> Option<u32> {
        self.item_ids
            .iter()
            .position(|id| id == queue_item_id)
            .map(|index| index as u32)
    }

    /// Test-only deterministic shuffle order injection for service-level tests.
    #[cfg(test)]
    pub(crate) fn set_order_for_test(&mut self, order: Vec<u32>) -> ApiResult<QueueSnapshot> {
        if !self.shuffle {
            return Err(ApiError::conflict(
                "shuffle must be enabled to set the test order",
            ));
        }
        let mut sorted = order.clone();
        sorted.sort_unstable();
        let expected: Vec<u32> = (0..self.items.len() as u32).collect();
        if sorted != expected {
            return Err(ApiError::validation(
                "order must be a permutation of item indices",
            ));
        }
        self.order = order;
        self.bump_revision();
        Ok(self.snapshot())
    }

    /// D1: remove a non-current entry by its `QueueItemId`.
    ///
    /// The current entry is rejected in every playback state (this method
    /// never inspects the engine). A stale `expected_revision` is rejected
    /// before the target is looked up.
    pub(crate) fn remove_queue_item(
        &mut self,
        queue_item_id: &QueueItemId,
        expected_revision: u64,
    ) -> ApiResult<QueueSnapshot> {
        self.validate_expected_revision(expected_revision)?;
        let index = self
            .find_index_by_item_id(queue_item_id)
            .ok_or_else(|| ApiError::not_found("queue item not found"))?;
        if self.is_current_item(queue_item_id) {
            return Err(ApiError::conflict(
                "cannot remove the currently playing queue item",
            ));
        }
        self.remove_at(index);
        Ok(self.snapshot())
    }

    /// Move an entry (current or non-current) by its `QueueItemId`.
    ///
    /// `to_index` is the final list index after removal (same semantics as
    /// `splice`). `from == to` is a successful no-op with no revision change.
    /// Shuffle-off keeps `order = 0..n`; shuffle-on rewrites only the unplayed
    /// suffix of `order` while preserving the played prefix and current item.
    pub(crate) fn move_queue_item(
        &mut self,
        queue_item_id: &QueueItemId,
        to_index: u32,
        expected_revision: u64,
    ) -> ApiResult<QueueSnapshot> {
        self.validate_expected_revision(expected_revision)?;
        let from_index = self
            .find_index_by_item_id(queue_item_id)
            .ok_or_else(|| ApiError::not_found("queue item not found"))?;
        if to_index as usize >= self.items.len() {
            return Err(ApiError::validation("queue index is out of range"));
        }
        if from_index == to_index {
            return Ok(self.snapshot());
        }
        self.apply_move(from_index, to_index);
        Ok(self.snapshot())
    }

    fn validate_expected_revision(&self, expected_revision: u64) -> ApiResult<()> {
        if expected_revision != self.revision {
            return Err(ApiError::conflict("queue revision mismatch"));
        }
        Ok(())
    }

    fn allocate_item_id(&mut self) -> QueueItemId {
        self.next_item_id = self
            .next_item_id
            .checked_add(1)
            .expect("queue item id counter exhausted");
        QueueItemId::new(format!("qi-{}", self.next_item_id))
    }

    fn remove_at(&mut self, index: u32) {
        let idx = index as usize;
        self.items.remove(idx);
        self.item_ids.remove(idx);

        self.order.retain(|&entry| entry != index);
        for entry in &mut self.order {
            if *entry > index {
                *entry -= 1;
            }
        }

        self.current_index = match self.current_index {
            Some(current) if current == index => None,
            Some(current) if current > index => Some(current - 1),
            other => other,
        };

        debug_assert_eq!(self.items.len(), self.item_ids.len());
        debug_assert_eq!(self.order.len(), self.items.len());
        self.bump_revision();
    }

    fn apply_move(&mut self, from: u32, to: u32) {
        let len = self.items.len();
        debug_assert!(from < len as u32 && to < len as u32 && from != to);

        // List-index mapping (old -> new) for the splice move. Bijective on
        // 0..len, so the current entry and the index permutation stay aligned.
        let map_index = |index: u32| -> u32 {
            if index == from {
                to
            } else if from < index && index <= to {
                index - 1
            } else if to <= index && index < from {
                index + 1
            } else {
                index
            }
        };

        let item = self.items.remove(from as usize);
        self.items.insert(to as usize, item);
        let item_id = self.item_ids.remove(from as usize);
        self.item_ids.insert(to as usize, item_id);

        let old_current_index = self.current_index;
        let new_current_index = old_current_index.map(map_index);

        if self.shuffle {
            let old_order = std::mem::take(&mut self.order);
            let current_order_pos = old_current_index
                .and_then(|current| old_order.iter().position(|&entry| entry == current));
            let (prefix_old, future_old): (&[u32], &[u32]) = match current_order_pos {
                Some(pos) => (&old_order[..=pos], &old_order[pos + 1..]),
                None => (&[], &old_order[..]),
            };
            let moved_in_prefix = current_order_pos.is_some_and(|pos| {
                old_order
                    .iter()
                    .position(|&entry| entry == from)
                    .is_some_and(|entry_pos| entry_pos <= pos)
            });

            // The played prefix (including the current entry) keeps its
            // relative order; only indices are remapped.
            let mut new_order: Vec<u32> = prefix_old.iter().map(|&i| map_index(i)).collect();

            if moved_in_prefix {
                // Moving the current or an already-played entry never
                // reorders the unplayed suffix.
                new_order.extend(future_old.iter().map(|&i| map_index(i)));
            } else {
                // Moving an unplayed entry rewrites only the unplayed suffix.
                let mut future_remaining: Vec<u32> = future_old
                    .iter()
                    .filter(|&&i| i != from)
                    .map(|&i| map_index(i))
                    .collect();
                let insert_at = if to as usize == len - 1 {
                    // Destination is the end of the visible list ("move to end").
                    future_remaining.len()
                } else if to == 0 {
                    // Destination is the start of the visible list.
                    0
                } else {
                    // Insert after the visible predecessor when it is still
                    // unplayed; otherwise play it next (start of suffix).
                    let predecessor_new_index = to - 1;
                    future_remaining
                        .iter()
                        .position(|&i| i == predecessor_new_index)
                        .map_or(0, |pos| pos + 1)
                };
                future_remaining.insert(insert_at, to);
                new_order.extend(future_remaining);
            }

            self.order = new_order;
            if let (Some(pos), Some(current)) = (current_order_pos, new_current_index) {
                debug_assert_eq!(self.order[pos], current);
            }
        } else {
            self.order = (0..len as u32).collect();
        }

        self.current_index = new_current_index;

        debug_assert_eq!(self.items.len(), self.item_ids.len());
        debug_assert_eq!(self.order.len(), len);
        debug_assert_eq!(
            self.current_index,
            old_current_index.map(map_index),
            "current index must follow the entry identity"
        );
        self.bump_revision();
    }

    pub fn set_current(&mut self, index: u32) {
        if (index as usize) < self.items.len() {
            self.current_index = Some(index);
            self.bump_revision();
        }
    }

    /// Find the item index for a track id, if present.
    pub fn find_index(&self, track_id: &str) -> Option<u32> {
        self.items
            .iter()
            .position(|t| t.id == track_id)
            .map(|i| i as u32)
    }

    /// Next item index per repeat/shuffle rules. `None` means stop (no more).
    pub fn next_index(&self) -> Option<u32> {
        let len = self.order.len();
        if len == 0 {
            return None;
        }
        let cur = self.current_index?;
        let pos = self.order.iter().position(|&i| i == cur)?;
        match self.repeat {
            RepeatMode::One => Some(cur),
            RepeatMode::All => Some(self.order[(pos + 1) % len]),
            RepeatMode::Off => {
                if pos + 1 < len {
                    Some(self.order[pos + 1])
                } else {
                    None
                }
            }
        }
    }

    /// Previous item index per repeat/shuffle rules. `None` means stop.
    pub fn previous_index(&self) -> Option<u32> {
        let len = self.order.len();
        if len == 0 {
            return None;
        }
        let cur = self.current_index?;
        let pos = self.order.iter().position(|&i| i == cur)?;
        match self.repeat {
            RepeatMode::One => Some(cur),
            RepeatMode::All => Some(self.order[(pos + len - 1) % len]),
            RepeatMode::Off => {
                if pos > 0 {
                    Some(self.order[pos - 1])
                } else {
                    None
                }
            }
        }
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        debug_assert_eq!(self.items.len(), self.item_ids.len());
        QueueSnapshot {
            revision: self.revision,
            current_index: self.current_index,
            item_ids: self.item_ids.clone(),
            items: self.items.clone(),
            context: self.context.clone(),
            repeat: self.repeat,
            shuffle: self.shuffle,
        }
    }

    fn build_order(&self) -> Vec<u32> {
        let mut order: Vec<u32> = (0..self.items.len() as u32).collect();
        if self.shuffle && order.len() > 1 {
            // Fisher-Yates with RandomState-derived values (std only, no new
            // dependency).
            let state = std::collections::hash_map::RandomState::new();
            for i in (1..order.len()).rev() {
                let hash = state.build_hasher().finish();
                let j = (hash % (i as u64 + 1)) as usize;
                order.swap(i, j);
            }
        }
        order
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyrion_core::{ApiErrorCode, TrackAvailability};
    use std::collections::HashSet;

    fn track(id: &str) -> TrackSummary {
        TrackSummary {
            id: id.to_string(),
            provider_id: None,
            title: id.to_string(),
            artist_display: "A".into(),
            artists: vec!["A".into()],
            album_id: None,
            album_title: None,
            track_no: None,
            disc_no: None,
            duration_ms: Some(1000),
            year: None,
            format: None,
            cover_key: None,
            availability: TrackAvailability::Playable,
            availability_reason: None,
            is_local: true,
        }
    }

    #[test]
    fn empty_queue_has_no_next_or_previous() {
        let q = QueueModel::empty();
        assert_eq!(q.next_index(), None);
        assert_eq!(q.previous_index(), None);
    }

    #[test]
    fn sequential_next_and_previous_follow_order() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c")], None);
        q.set_current(0);
        assert_eq!(q.next_index(), Some(1));
        q.set_current(1);
        assert_eq!(q.next_index(), Some(2));
        q.set_current(2);
        assert_eq!(q.next_index(), None, "repeat off stops at end");
        assert_eq!(q.previous_index(), Some(1));
    }

    #[test]
    fn repeat_all_wraps_around() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b")], None);
        q.set_repeat(RepeatMode::All);
        q.set_current(1);
        assert_eq!(q.next_index(), Some(0));
        q.set_current(0);
        assert_eq!(q.previous_index(), Some(1));
    }

    #[test]
    fn repeat_one_stays_on_current() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b")], None);
        q.set_repeat(RepeatMode::One);
        q.set_current(1);
        assert_eq!(q.next_index(), Some(1));
        assert_eq!(q.previous_index(), Some(1));
    }

    #[test]
    fn shuffle_keeps_current_track_identity_and_navigates_in_shuffled_order() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c"), track("d")], None);
        q.set_current(1); // current track is "b" (item index 1)
        q.set_shuffle(true);

        // Regression: current_index must remain the item index, never a
        // position inside the shuffled order, so the current track identity
        // ("b") is preserved.
        assert_eq!(q.current_track_id().as_deref(), Some("b"));
        assert_eq!(q.current_index(), Some(1));

        // order is a permutation of 0..4
        let mut sorted = q.order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2, 3]);

        // Next/Previous navigate according to the shuffled order around the
        // current item's position. Use Repeat::All so wrap-around is exercised
        // regardless of where the current item lands in the permutation.
        q.set_repeat(RepeatMode::All);
        let len = q.order.len();
        let pos = q.order.iter().position(|&i| i == 1).unwrap();
        let next_item = q.order[(pos + 1) % len];
        let prev_item = q.order[(pos + len - 1) % len];
        assert_eq!(q.next_index(), Some(next_item));
        assert_eq!(q.previous_index(), Some(prev_item));
        assert_eq!(
            q.items[next_item as usize].id,
            q.items[q.next_index().unwrap() as usize].id
        );

        // Switching the current track while shuffled keeps the new identity.
        q.set_current(3); // "d"
        assert_eq!(q.current_track_id().as_deref(), Some("d"));
        assert_eq!(q.current_index(), Some(3));

        // Disabling shuffle restores the original item order and keeps the
        // current track identity.
        q.set_repeat(RepeatMode::Off);
        q.set_shuffle(false);
        assert_eq!(q.current_track_id().as_deref(), Some("d"));
        assert_eq!(q.current_index(), Some(3));
        assert_eq!(q.order, vec![0, 1, 2, 3]);
        // "d" is last in original order; repeat off stops at boundary.
        assert_eq!(q.next_index(), None);
        assert_eq!(q.previous_index(), Some(2));

        q.set_current(1); // "b"
        assert_eq!(q.next_index(), Some(2));
        assert_eq!(q.previous_index(), Some(0));
    }

    #[test]
    fn shuffle_off_is_identity_order_and_preserves_track() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c")], None);
        q.set_shuffle(true);
        q.set_current(2); // "c"
        let current_id = q.current_track_id();
        q.set_shuffle(false);
        assert_eq!(q.current_track_id(), current_id);
        assert_eq!(q.current_index(), Some(2));
        assert_eq!(q.order, vec![0, 1, 2]);
    }

    #[test]
    fn snapshot_reflects_state() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a")], None);
        q.set_current(0);
        let snap = q.snapshot();
        assert_eq!(snap.current_index, Some(0));
        assert_eq!(snap.items.len(), 1);
        assert_eq!(snap.repeat, RepeatMode::Off);
        assert!(!snap.shuffle);
        assert_eq!(q.snapshot().item_ids, q.item_ids().to_vec());
    }

    // ---------- F5-1: QueueItemId, revision, D1 and queue edits ----------

    fn item_ids(q: &QueueModel) -> Vec<QueueItemId> {
        q.item_ids().to_vec()
    }

    fn track_ids_in_playback_order(q: &QueueModel) -> Vec<String> {
        q.order
            .iter()
            .map(|&index| q.items[index as usize].id.clone())
            .collect()
    }

    /// Five-item fixture with a deterministic shuffled order A,D,B,E,C and
    /// item index 0 (A) as current.
    fn shuffle_fixture() -> QueueModel {
        let mut q = QueueModel::empty();
        q.set_items(
            vec![track("a"), track("b"), track("c"), track("d"), track("e")],
            None,
        );
        q.set_current(0);
        q.set_shuffle(true);
        // Deterministic order instead of relying on RandomState.
        q.order = vec![0, 3, 1, 4, 2];
        debug_assert_eq!(track_ids_in_playback_order(&q), ["a", "d", "b", "e", "c"]);
        q
    }

    #[test]
    fn queue_item_ids_are_unique_across_duplicates_and_reallocations() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("x"), track("x"), track("y")], None);
        let ids = item_ids(&q);
        assert_eq!(ids.len(), 3);
        assert_eq!(q.items[0].id, q.items[1].id, "duplicate track id allowed");
        assert_ne!(ids[0], ids[1], "duplicate tracks have distinct QueueItemId");
        assert_ne!(ids[1], ids[2]);
        assert_eq!(
            ids.iter().collect::<HashSet<_>>().len(),
            3,
            "all QueueItemIds are unique"
        );
        for (index, id) in ids.iter().enumerate() {
            assert_eq!(q.item_id_at(index as u32), Some(id));
            assert_eq!(q.find_index_by_item_id(id), Some(index as u32));
            assert_eq!(q.item_ids()[index], *id);
        }
        assert_eq!(q.find_index_by_item_id(&QueueItemId::new("missing")), None);

        let old: HashSet<QueueItemId> = ids.iter().cloned().collect();
        q.set_items(vec![track("x"), track("y")], None);
        let fresh = item_ids(&q);
        assert_eq!(fresh.len(), 2);
        for id in &fresh {
            assert!(!old.contains(id), "set_items must allocate fresh ids");
        }
        // Removing one duplicate does not reuse or shift the other's id.
        let removed = q.remove_queue_item(&fresh[0], q.revision()).unwrap();
        assert_eq!(removed.item_ids, vec![fresh[1].clone()]);
    }

    #[test]
    fn remove_current_item_is_rejected_by_queue_item_id_even_with_duplicates() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("x"), track("x"), track("b")], None);
        q.set_current(2); // current is "b", not either "x"
        let ids = item_ids(&q);
        let current_id = q.current_item_id().unwrap().clone();
        let before = q.snapshot();
        let rev = q.revision();

        let err = q
            .remove_queue_item(&current_id, rev)
            .expect_err("D1 must reject removing the current entry");
        assert_eq!(err.code, ApiErrorCode::Conflict);
        assert_eq!(
            err.message,
            "cannot remove the currently playing queue item"
        );
        assert_eq!(q.snapshot(), before);
        assert_eq!(q.revision(), rev);
        assert_eq!(q.current_index(), Some(2));
        assert_eq!(q.current_item_id(), Some(&current_id));

        // The first duplicate is non-current and removable by its item id.
        let view = q.remove_queue_item(&ids[0], rev).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["x", "b"]
        );
        assert_eq!(view.current_index, Some(1));
        assert_eq!(view.item_ids, vec![ids[1].clone(), current_id.clone()]);
        assert_eq!(view.item_ids[1], current_id);
        assert_eq!(view.revision, rev + 1);
        assert_eq!(q.revision(), rev + 1);
    }

    #[test]
    fn remove_non_current_item_maps_indices_order_and_revision() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c"), track("d")], None);
        q.set_current(1); // b
        let ids = item_ids(&q);
        let rev = q.revision();

        // Remove after current.
        let view = q.remove_queue_item(&ids[2], rev).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "d"]
        );
        assert_eq!(view.current_index, Some(1));
        assert_eq!(
            view.item_ids,
            vec![ids[0].clone(), ids[1].clone(), ids[3].clone()]
        );
        assert_eq!(view.revision, rev + 1);
        assert_eq!(q.order, vec![0, 1, 2]);
        assert_eq!(q.current_item_id(), Some(&ids[1]));
        assert_eq!(q.next_index(), Some(2)); // d

        // Remove before current: current index shifts down, identity stays.
        let rev2 = q.revision();
        let view = q.remove_queue_item(&ids[0], rev2).unwrap();
        assert_eq!(view.current_index, Some(0));
        assert_eq!(view.item_ids, vec![ids[1].clone(), ids[3].clone()]);
        assert_eq!(q.current_item_id(), Some(&ids[1]));
        assert_eq!(q.current_track_id().as_deref(), Some("b"));
        assert_eq!(view.revision, rev2 + 1);
        assert_eq!(q.order, vec![0, 1]);
        assert_eq!(q.next_index(), Some(1)); // d
    }

    #[test]
    fn remove_errors_leave_queue_untouched() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b")], None);
        q.set_current(0);
        let ids = item_ids(&q);
        let before = q.snapshot();
        let stale = q.revision() - 1;

        let err = q
            .remove_queue_item(&ids[1], stale)
            .expect_err("stale revision must conflict");
        assert_eq!(err.code, ApiErrorCode::Conflict);
        assert_eq!(err.message, "queue revision mismatch");
        assert_eq!(q.snapshot(), before);

        let err = q
            .remove_queue_item(&QueueItemId::new("qi-unknown"), q.revision())
            .expect_err("unknown item id must be not found");
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert_eq!(err.message, "queue item not found");
        assert_eq!(q.snapshot(), before);

        let mut empty = QueueModel::empty();
        let err = empty
            .remove_queue_item(&QueueItemId::new("qi-1"), empty.revision())
            .expect_err("empty queue has no such item");
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert_eq!(empty.snapshot(), QueueModel::empty().snapshot());
    }

    #[test]
    fn move_current_item_keeps_identity_and_maps_current_index() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c"), track("d")], None);
        q.set_current(1); // b
        let ids = item_ids(&q);
        let rev = q.revision();

        let view = q.move_queue_item(&ids[1], 3, rev).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c", "d", "b"]
        );
        assert_eq!(view.current_index, Some(3));
        assert_eq!(
            view.item_ids,
            vec![
                ids[0].clone(),
                ids[2].clone(),
                ids[3].clone(),
                ids[1].clone()
            ]
        );
        assert_eq!(view.item_ids[3], ids[1]);
        assert_eq!(q.current_item_id(), Some(&ids[1]));
        assert_eq!(q.current_track_id().as_deref(), Some("b"));
        assert_eq!(view.revision, rev + 1);
        assert_eq!(q.order, vec![0, 1, 2, 3]);
        assert_eq!(q.next_index(), None, "repeat off stops at new end");
        assert_eq!(q.previous_index(), Some(2));

        // Move the current item back to the front.
        let rev2 = q.revision();
        let view2 = q.move_queue_item(&ids[1], 0, rev2).unwrap();
        assert_eq!(view2.current_index, Some(0));
        assert_eq!(view2.item_ids[0], ids[1]);
        assert_eq!(q.current_track_id().as_deref(), Some("b"));
        assert_eq!(q.next_index(), Some(1));
        assert_eq!(view2.revision, rev2 + 1);
    }

    #[test]
    fn move_non_current_item_across_current_maps_indices() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c"), track("d")], None);
        q.set_current(1); // b
        let ids = item_ids(&q);
        let rev = q.revision();

        // Move d (after current) to the front (before current).
        let view = q.move_queue_item(&ids[3], 0, rev).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["d", "a", "b", "c"]
        );
        assert_eq!(view.current_index, Some(2));
        assert_eq!(
            view.item_ids,
            vec![
                ids[3].clone(),
                ids[0].clone(),
                ids[1].clone(),
                ids[2].clone()
            ]
        );
        assert_eq!(q.current_item_id(), Some(&ids[1]));
        assert_eq!(view.revision, rev + 1);
        assert_eq!(q.order, vec![0, 1, 2, 3]);
        assert_eq!(q.next_index(), Some(3)); // c

        // Move that same item from the front back past current.
        let rev2 = q.revision();
        let view2 = q.move_queue_item(&ids[3], 3, rev2).unwrap();
        assert_eq!(view2.current_index, Some(1));
        assert_eq!(
            view2
                .items
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b", "c", "d"]
        );
        assert_eq!(q.current_item_id(), Some(&ids[1]));
        assert_eq!(view2.revision, rev2 + 1);
    }

    #[test]
    fn move_noop_bounds_and_error_precedence() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c")], None);
        q.set_current(0);
        let ids = item_ids(&q);
        let rev = q.revision();
        let before = q.snapshot();

        // from == to: successful no-op, no revision change.
        let noop = q.move_queue_item(&ids[1], 1, rev).unwrap();
        assert_eq!(noop, before);
        assert_eq!(q.revision(), rev);

        // to_index == len is validation; state unchanged.
        let err = q.move_queue_item(&ids[1], 3, rev).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "queue index is out of range");
        assert_eq!(q.snapshot(), before);

        // Stale revision is checked before the target/bounds.
        let err = q.move_queue_item(&ids[1], 99, rev - 1).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        assert_eq!(err.message, "queue revision mismatch");
        assert_eq!(q.snapshot(), before);

        // Unknown id with current revision.
        let err = q
            .move_queue_item(&QueueItemId::new("qi-unknown"), 1, rev)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert_eq!(err.message, "queue item not found");
        assert_eq!(q.snapshot(), before);

        // A real move bumps revision exactly once.
        let moved = q.move_queue_item(&ids[2], 0, rev).unwrap();
        assert_eq!(moved.revision, rev + 1);
        assert_eq!(q.revision(), rev + 1);
        // Replaying the old revision now conflicts.
        let err = q.move_queue_item(&ids[2], 2, rev).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        assert_eq!(q.revision(), rev + 1);
    }

    #[test]
    fn shuffle_move_future_item_rewrites_unplayed_order() {
        // S1a: move E (index 4) to to=1 ("play next").
        let mut q = shuffle_fixture();
        let ids = item_ids(&q);
        let rev = q.revision();
        let view = q.move_queue_item(&ids[4], 1, rev).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "e", "b", "c", "d"]
        );
        assert_eq!(view.revision, rev + 1);
        assert_eq!(q.current_index(), Some(0));
        assert_eq!(q.order, vec![0, 1, 4, 2, 3]);
        assert_eq!(track_ids_in_playback_order(&q), ["a", "e", "d", "b", "c"]);
        assert_eq!(q.next_index(), Some(1)); // E becomes next

        // S1b: move B (index 1) to to=4 ("move to end").
        let mut q = shuffle_fixture();
        let ids = item_ids(&q);
        let view = q.move_queue_item(&ids[1], 4, q.revision()).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c", "d", "e", "b"]
        );
        assert_eq!(q.order, vec![0, 2, 3, 1, 4]);
        assert_eq!(track_ids_in_playback_order(&q), ["a", "d", "e", "c", "b"]);
        assert_eq!(q.current_index(), Some(0));
        assert_eq!(q.next_index(), Some(2)); // D

        // Move C (index 2) to to=0.
        let mut q = shuffle_fixture();
        let ids = item_ids(&q);
        let view = q.move_queue_item(&ids[2], 0, q.revision()).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["c", "a", "b", "d", "e"]
        );
        assert_eq!(q.order, vec![1, 0, 3, 2, 4]);
        assert_eq!(track_ids_in_playback_order(&q), ["a", "c", "d", "b", "e"]);
        assert_eq!(q.current_index(), Some(1)); // A
        assert_eq!(q.next_index(), Some(0)); // C plays next
        assert_eq!(q.previous_index(), None);

        // Move C (index 2) to to=4 ("move to end").
        let mut q = shuffle_fixture();
        let ids = item_ids(&q);
        let view = q.move_queue_item(&ids[2], 4, q.revision()).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "d", "e", "c"]
        );
        assert_eq!(q.order, vec![0, 2, 1, 3, 4]);
        assert_eq!(track_ids_in_playback_order(&q), ["a", "d", "b", "e", "c"]);
        assert_eq!(q.next_index(), Some(2));
    }

    #[test]
    fn shuffle_move_current_and_played_items_preserve_prefix_and_future() {
        // S1c: move current A (index 0) to to=2.
        let mut q = shuffle_fixture();
        let ids = item_ids(&q);
        let before_order_tracks = track_ids_in_playback_order(&q);
        let view = q.move_queue_item(&ids[0], 2, q.revision()).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["b", "c", "a", "d", "e"]
        );
        assert_eq!(q.order, vec![2, 3, 0, 4, 1]);
        assert_eq!(q.current_index(), Some(2));
        assert_eq!(q.current_item_id(), Some(&ids[0]));
        assert_eq!(q.current_track_id().as_deref(), Some("a"));
        // The whole playback track sequence is unchanged: current stays at
        // its order position and the unplayed suffix keeps its order.
        assert_eq!(track_ids_in_playback_order(&q), before_order_tracks);
        assert_eq!(q.next_index(), Some(3)); // D
        assert_eq!(q.previous_index(), None);
        // Moving current never changes the future order in playback terms.

        // S1d: current is E (index 4, order pos 3); move already-played A
        // (index 0) to to=3.
        let mut q = shuffle_fixture();
        q.set_current(4); // E
        let ids = item_ids(&q);
        let before_order_tracks = track_ids_in_playback_order(&q);
        assert_eq!(before_order_tracks, ["a", "d", "b", "e", "c"]);
        let rev = q.revision();
        let view = q.move_queue_item(&ids[0], 3, rev).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["b", "c", "d", "a", "e"]
        );
        assert_eq!(q.order, vec![3, 2, 0, 4, 1]);
        assert_eq!(q.current_index(), Some(4));
        assert_eq!(q.current_item_id(), Some(&ids[4]));
        assert_eq!(q.current_track_id().as_deref(), Some("e"));
        assert_eq!(
            track_ids_in_playback_order(&q),
            before_order_tracks,
            "played prefix and unplayed suffix keep their relative order"
        );
        assert_eq!(q.next_index(), Some(1)); // C is still after current E
        assert_eq!(q.previous_index(), Some(0)); // B (order pos 2) remains previous
    }

    #[test]
    fn shuffle_move_duplicate_track_ids_targets_queue_item_id() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("x"), track("y"), track("x"), track("z")], None);
        q.set_current(0);
        q.set_shuffle(true);
        q.order = vec![0, 1, 2, 3];
        let ids = item_ids(&q);
        assert_eq!(q.items[0].id, q.items[2].id);
        assert_ne!(ids[0], ids[2]);

        // Move the second "x" (item id ids[2], old index 2) to to=0.
        let view = q.move_queue_item(&ids[2], 0, q.revision()).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["x", "x", "y", "z"]
        );
        assert_eq!(
            view.item_ids,
            vec![
                ids[2].clone(),
                ids[0].clone(),
                ids[1].clone(),
                ids[3].clone()
            ]
        );
        // Current was the first "x" (ids[0]); it moved from index 0 to 1.
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.current_item_id(), Some(&ids[0]));
        assert_eq!(q.order, vec![1, 0, 2, 3]);
        assert_eq!(q.next_index(), Some(0)); // the moved second "x"
        assert_eq!(q.item_id_at(q.next_index().unwrap()), Some(&ids[2]));
    }

    #[test]
    fn repeat_modes_after_edits_keep_playback_control_semantics() {
        // RepeatOne: moving/removing non-current entries never changes
        // next/previous replaying the current entry.
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c")], None);
        q.set_current(1); // b
        q.set_repeat(RepeatMode::One);
        let ids = item_ids(&q);
        let view = q.move_queue_item(&ids[2], 0, q.revision()).unwrap();
        assert_eq!(q.repeat, RepeatMode::One);
        assert_eq!(q.current_index(), Some(2)); // b at index 2
        assert_eq!(q.current_item_id(), Some(&ids[1]));
        assert_eq!(q.next_index(), q.current_index());
        assert_eq!(q.previous_index(), q.current_index());

        let rev2 = view.revision;
        let view2 = q.remove_queue_item(&ids[0], rev2).unwrap();
        assert_eq!(q.repeat, RepeatMode::One);
        assert_eq!(q.current_index(), Some(1)); // items [c, b]
        assert_eq!(q.current_item_id(), Some(&ids[1]));
        assert_eq!(q.next_index(), Some(1));
        assert_eq!(q.previous_index(), Some(1));
        assert_eq!(view2.revision, rev2 + 1);

        // RepeatAll: wrap-around follows the edited order and skips removed
        // non-current entries.
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c"), track("d")], None);
        q.set_current(0); // a
        q.set_repeat(RepeatMode::All);
        let ids = item_ids(&q);
        let view = q.move_queue_item(&ids[1], 3, q.revision()).unwrap(); // b to end
        assert_eq!(q.repeat, RepeatMode::All);
        assert_eq!(q.current_index(), Some(0));
        assert_eq!(q.order, vec![0, 1, 2, 3]);
        assert_eq!(q.next_index(), Some(1)); // c
        assert_eq!(q.previous_index(), Some(3)); // b wraps before a

        let rev2 = view.revision;
        let view2 = q.remove_queue_item(&ids[2], rev2).unwrap(); // remove c
        assert_eq!(q.repeat, RepeatMode::All);
        assert_eq!(q.order, vec![0, 1, 2]);
        assert_eq!(q.next_index(), Some(1)); // d
        assert_eq!(q.previous_index(), Some(2)); // b
        assert_eq!(view2.revision, rev2 + 1);
    }

    #[test]
    fn shuffle_remove_non_current_item_preserves_played_prefix_and_future_order() {
        // Remove a future entry (B) while A is current.
        let mut q = shuffle_fixture();
        let ids = item_ids(&q);
        let rev = q.revision();
        let snapshot = q.snapshot();
        let noop = q.move_queue_item(&ids[1], 1, rev).unwrap();
        assert_eq!(noop, snapshot);
        assert_eq!(q.revision(), rev);

        let view = q.remove_queue_item(&ids[1], rev).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c", "d", "e"]
        );
        assert_eq!(
            view.item_ids,
            vec![
                ids[0].clone(),
                ids[2].clone(),
                ids[3].clone(),
                ids[4].clone()
            ]
        );
        assert_eq!(view.current_index, Some(0));
        assert_eq!(view.revision, rev + 1);
        assert!(view.shuffle);
        assert_eq!(q.order, vec![0, 2, 3, 1]);
        assert_eq!(track_ids_in_playback_order(&q), ["a", "d", "e", "c"]);
        assert_eq!(q.next_index(), Some(2)); // D
        assert_eq!(q.item_id_at(2), Some(&ids[3]));

        // Remove an already-played entry (A) while E is current.
        let mut q = shuffle_fixture();
        q.set_current(4); // E at order position 3
        let ids = item_ids(&q);
        let rev = q.revision();
        let view = q.remove_queue_item(&ids[0], rev).unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["b", "c", "d", "e"]
        );
        assert_eq!(
            view.item_ids,
            vec![
                ids[1].clone(),
                ids[2].clone(),
                ids[3].clone(),
                ids[4].clone()
            ]
        );
        assert_eq!(view.current_index, Some(3)); // E
        assert_eq!(view.item_ids[3], ids[4]);
        assert_eq!(q.order, vec![2, 0, 3, 1]);
        assert_eq!(track_ids_in_playback_order(&q), ["d", "b", "e", "c"]);
        assert_eq!(q.next_index(), Some(1)); // C
        assert_eq!(q.previous_index(), Some(0)); // B
    }

    #[test]
    fn repeat_all_with_shuffle_move_and_remove_keeps_wrap_semantics() {
        let mut q = shuffle_fixture();
        q.set_repeat(RepeatMode::All);
        let ids = item_ids(&q);
        let rev = q.revision();
        assert_eq!(q.next_index(), Some(3)); // D
        assert_eq!(q.previous_index(), Some(2)); // C wraps before A

        // S1a: move E (index 4) to index 1 ("play next").
        let view = q.move_queue_item(&ids[4], 1, rev).unwrap();
        assert_eq!(view.repeat, RepeatMode::All);
        assert!(view.shuffle);
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "e", "b", "c", "d"]
        );
        assert_eq!(q.order, vec![0, 1, 4, 2, 3]);
        assert_eq!(track_ids_in_playback_order(&q), ["a", "e", "d", "b", "c"]);
        assert_eq!(q.current_index(), Some(0));
        assert_eq!(q.next_index(), Some(1)); // E
        assert_eq!(q.previous_index(), Some(3)); // C wraps before A

        // Remove B (now index 2) and verify RepeatAll wrap skips it.
        let rev2 = view.revision;
        let view2 = q.remove_queue_item(&ids[1], rev2).unwrap();
        assert_eq!(view2.repeat, RepeatMode::All);
        assert!(view2.shuffle);
        assert_eq!(
            view2
                .items
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "e", "c", "d"]
        );
        assert_eq!(q.order, vec![0, 1, 3, 2]);
        assert_eq!(track_ids_in_playback_order(&q), ["a", "e", "d", "c"]);
        assert_eq!(q.current_index(), Some(0));
        assert_eq!(q.next_index(), Some(1)); // E
        assert_eq!(q.previous_index(), Some(2)); // C wraps before A
        assert_eq!(view2.revision, rev2 + 1);
    }

    #[test]
    fn empty_and_single_item_boundaries_and_id_reuse() {
        let mut empty = QueueModel::empty();
        let before = empty.snapshot();
        let err = empty
            .move_queue_item(&QueueItemId::new("qi-1"), 0, empty.revision())
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert_eq!(err.message, "queue item not found");
        let err = empty
            .remove_queue_item(&QueueItemId::new("qi-1"), empty.revision())
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert_eq!(empty.snapshot(), before);

        let mut single = QueueModel::empty();
        single.set_items(vec![track("a")], None);
        single.set_current(0);
        let ids = item_ids(&single);
        let rev = single.revision();
        let before = single.snapshot();
        let noop = single.move_queue_item(&ids[0], 0, rev).unwrap();
        assert_eq!(noop, before);
        assert_eq!(single.revision(), rev);
        let err = single.move_queue_item(&ids[0], 1, rev).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "queue index is out of range");
        assert_eq!(single.snapshot(), before);

        // Repeat/shuffle/current changes never reallocate entry identities.
        single.set_repeat(RepeatMode::All);
        single.set_shuffle(true);
        single.set_current(0);
        single.set_shuffle(false);
        assert_eq!(item_ids(&single), ids);

        // Removing the last entry is allowed only when it is not current.
        let mut orphan = QueueModel::empty();
        orphan.set_items(vec![track("a")], None);
        let old_id = item_ids(&orphan)[0].clone();
        let rev = orphan.revision();
        let view = orphan.remove_queue_item(&old_id, rev).unwrap();
        assert!(view.items.is_empty());
        assert!(view.item_ids.is_empty());
        assert_eq!(view.current_index, None);
        assert_eq!(view.revision, rev + 1);
        assert_eq!(orphan.next_index(), None);
        assert_eq!(orphan.previous_index(), None);

        // A removed id is never reused by a later set_items.
        orphan.set_items(vec![track("a")], None);
        let fresh = item_ids(&orphan);
        assert_ne!(fresh[0], old_id);
        assert!(!orphan.item_ids().contains(&old_id));
    }
}
