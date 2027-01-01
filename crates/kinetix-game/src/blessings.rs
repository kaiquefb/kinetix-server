// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! How the blessings of a player came and went, which their window tells, and
//! how many of them came from the store.

use std::collections::BTreeMap;

use kinetix_core::Data;

use crate::{Creature, CreatureId, Player, World, dossier::BLESSINGS};

/// The newest first.
const HISTORY: &str = "blessings.history";
const FROM_STORE: &str = "blessings.from-store";
/// What happened before these is forgotten.
/// ASSUMED(15.40): the official number is not known.
const MOST_NOTES: usize = 50;

/// Why a blessing came or went, as the client numbers it. It shows deaths and
/// redemptions as losses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BlessingChange {
    Death = 0,
    Npc = 1,
    Charm = 2,
    Store = 3,
    Compensation = 4,
    Redemption = 5,
    Refund = 6,
}

impl BlessingChange {
    /// Of what scripts say about a blessing they give.
    #[must_use]
    pub fn given(number: u8) -> Option<Self> {
        let ways = [
            Self::Npc,
            Self::Charm,
            Self::Store,
            Self::Compensation,
            Self::Refund,
        ];
        ways.into_iter().find(|&way| way as u8 == number)
    }
}

/// A line of the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlessingNote {
    /// Unix time in seconds.
    pub at: u32,
    pub change: u8,
    pub text: String,
}

impl Player {
    /// How many of each blessing it has that came from the store.
    #[must_use]
    pub fn blessings_from_store(&self) -> [u8; 8] {
        let mut amounts = [0; 8];
        if let Some(Data::List(kept)) = self.data.get(FROM_STORE) {
            let kept = kept.iter().map(|it| it.whole().unwrap_or(0));
            for ((amount, kept), owned) in amounts.iter_mut().zip(kept).zip(self.blessings) {
                // Those from elsewhere are spent first.
                // ASSUMED(15.40): the order is not known.
                *amount = u8::try_from(kept).unwrap_or(0).min(owned);
            }
        }
        amounts
    }

    /// The newest first.
    #[must_use]
    pub fn blessing_notes(&self) -> Vec<BlessingNote> {
        let Some(Data::List(notes)) = self.data.get(HISTORY) else {
            return Vec::new();
        };
        let read = |note: &Data| {
            let Data::Map(note) = note else { return None };
            let Some(Data::Text(text)) = note.get("text") else {
                return None;
            };
            Some(BlessingNote {
                at: u32::try_from(note.get("at")?.whole()?).ok()?,
                change: u8::try_from(note.get("change")?.whole()?).ok()?,
                text: text.clone(),
            })
        };
        notes.iter().filter_map(read).take(MOST_NOTES).collect()
    }
}

impl World {
    /// Notes what happened to a blessing, numbered from 1, or to none of them.
    /// Those of the store are also counted.
    /// ASSUMED(15.40): the words are not known, only what the client does with
    /// each kind.
    pub fn note_blessing(
        &mut self,
        id: CreatureId,
        change: BlessingChange,
        blessing: u8,
        amount: u8,
        killer: Option<&str>,
    ) {
        let index = usize::from(blessing).wrapping_sub(1);
        let name = BLESSINGS.get(index).copied().unwrap_or("a blessing");
        let text = match (change, killer) {
            (BlessingChange::Death, None) => format!("Lost {name} when you died."),
            (BlessingChange::Death, Some(killer)) => {
                format!("Lost {name} when {killer} killed you.")
            }
            (BlessingChange::Npc, _) => format!("Received {name} from an NPC."),
            (BlessingChange::Charm, _) => format!("Received {name} from a charm."),
            (BlessingChange::Store, _) => format!("Received {name} from the Store."),
            (BlessingChange::Compensation, _) => format!("Received {name} as a gift."),
            (BlessingChange::Redemption, _) => "Redeemed your last death.".into(),
            (BlessingChange::Refund, _) => format!("Got {name} back."),
        };
        let at = i64::try_from(self.unix_time()).unwrap_or(i64::MAX);
        let Some(player) = self.creature_mut(id).and_then(Creature::player_mut) else {
            return;
        };
        if change == BlessingChange::Store {
            let mut amounts = player.blessings_from_store();
            if let Some(own) = amounts.get_mut(index) {
                *own = own.saturating_add(amount);
            }
            let amounts = amounts.map(|amount| Data::Whole(amount.into()));
            player
                .data
                .set(FROM_STORE, Some(Data::List(amounts.into())));
        }
        let note = Data::Map(BTreeMap::from([
            ("at".into(), Data::Whole(at)),
            ("change".into(), Data::Whole((change as u8).into())),
            ("text".into(), Data::Text(text)),
        ]));
        let mut notes = match player.data.get(HISTORY) {
            Some(Data::List(notes)) => notes.clone(),
            _ => Vec::new(),
        };
        notes.insert(0, note);
        notes.truncate(MOST_NOTES);
        player.data.set(HISTORY, Some(Data::List(notes)));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use kinetix_core::Position;

    use super::*;
    use crate::CreatureKind;

    #[test]
    fn the_last_changes_are_kept_and_those_of_the_store_are_told_apart() {
        let mut world = World::default();
        let player = Player::default();
        let mut creature = Creature::new("A", Position::new(5, 5, 7), 100);
        creature.kind = CreatureKind::Player(Box::new(player));
        let id = world.add_creature(creature);
        let own = |world: &World| {
            world
                .creature(id)
                .unwrap()
                .player()
                .unwrap()
                .blessings_from_store()
        };
        world.set_blessing(id, 3, 2);
        world.note_blessing(id, BlessingChange::Store, 3, 1, None);
        assert_eq!(own(&world), [0, 0, 1, 0, 0, 0, 0, 0]);
        world.set_blessing(id, 3, 0);
        assert_eq!(own(&world), [0; 8]);
        for _ in 0..MOST_NOTES {
            world.note_blessing(id, BlessingChange::Death, 3, 1, Some("a rat"));
        }
        let notes = world
            .creature(id)
            .unwrap()
            .player()
            .unwrap()
            .blessing_notes();
        assert_eq!(notes.len(), MOST_NOTES);
        assert!(
            notes
                .iter()
                .all(|it| it.change == 0 && it.text.ends_with("when a rat killed you."))
        );
        assert_eq!(BlessingChange::given(3), Some(BlessingChange::Store));
        assert_eq!(BlessingChange::given(0), None);
    }
}
