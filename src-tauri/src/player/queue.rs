//! M2-C in-memory playback queue model.
//!
//! The queue is authoritative in memory only (M2-C scope). `order` is the
//! fixed playback order (a permutation of item indices); `current_index` is
//! the currently playing item index within `items`.

use lyrion_core::{QueueContext, QueueSnapshot, RepeatMode, TrackSummary};
use std::hash::BuildHasher;
use std::hash::Hasher;

/// In-memory queue state owned exclusively by the PlayerService event loop.
#[derive(Debug, Clone)]
pub(crate) struct QueueModel {
    pub(crate) items: Vec<TrackSummary>,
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
    #[allow(dead_code)] // M2-C queue-loading command lands in a later phase
    pub fn set_items(&mut self, items: Vec<TrackSummary>, context: Option<QueueContext>) {
        self.items = items;
        self.context = context;
        self.order = self.build_order();
        self.current_index = None;
        self.bump_revision();
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
        self.bump_revision();
    }

    /// Toggle shuffle. When enabling, regenerate the fixed order while keeping
    /// the current track as the current item.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        if self.shuffle == shuffle {
            return;
        }
        self.shuffle = shuffle;
        let current = self.current_index;
        self.order = self.build_order();
        if let Some(cur) = current {
            if let Some(pos) = self.order.iter().position(|&i| i == cur) {
                self.current_index = Some(pos as u32);
            }
        }
        self.bump_revision();
    }

    pub fn current_track(&self) -> Option<&TrackSummary> {
        self.current_index
            .and_then(|i| self.items.get(i as usize))
    }

    pub fn current_track_id(&self) -> Option<String> {
        self.current_track().map(|t| t.id.clone())
    }

    pub fn current_duration_ms(&self) -> Option<u64> {
        self.current_track()
            .and_then(|t| t.duration_ms)
            .map(|d| d as u64)
    }

    pub fn current_index(&self) -> Option<u32> {
        self.current_index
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
        QueueSnapshot {
            revision: self.revision,
            current_index: self.current_index,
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
            // dependency). Deterministic enough for a fixed shuffle sequence.
            let state = std::collections::hash_map::RandomState::new();
            for i in (1..order.len() as usize).rev() {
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
    use lyrion_core::TrackAvailability;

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
    fn shuffle_keeps_current_and_is_a_permutation() {
        let mut q = QueueModel::empty();
        q.set_items(vec![track("a"), track("b"), track("c")], None);
        q.set_current(1);
        q.set_shuffle(true);
        // current stays b (index 1)
        assert_eq!(q.current_index(), Some(1));
        // order is a permutation of 0..3
        let mut sorted = q.order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2]);
        // next/previous still resolve within the permutation
        assert!(q.next_index().is_some());
        assert!(q.previous_index().is_some());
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
    }
}
