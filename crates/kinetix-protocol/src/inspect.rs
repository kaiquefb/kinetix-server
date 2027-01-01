// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! Windows that tell about one thing: an item, or the blessings of a player.

use kinetix_core::Spot;

use crate::{
    ItemView,
    client::spot,
    wire::{Reader, WireError, Writer},
};

/// What a player wants to know about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inspected {
    Item(Spot),
    /// A type in the shop of an NPC or in the Cyclopedia.
    Type {
        type_id: u16,
        count: u8,
        in_cyclopedia: bool,
    },
    /// Something in a trade with a player, by its place.
    Traded {
        theirs: bool,
        index: u8,
    },
    /// What a weapon gives to who masters it.
    Mastery(u16),
}

/// The window that shows an item which was asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectWindow {
    Inspection,
    Cyclopedia,
    Proficiency,
}

impl Inspected {
    pub(crate) fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match reader.u8()? {
            0 => Self::Item(spot(reader)?),
            kind @ (1 | 3) => Self::Type {
                type_id: reader.u16()?,
                count: reader.u8()?,
                in_cyclopedia: kind == 3,
            },
            2 => Self::Traded {
                theirs: reader.u8()? != 0,
                index: reader.u8()?,
            },
            4 => Self::Mastery(reader.u16()?),
            _ => return Err(WireError::InvalidValue),
        })
    }
}

/// What a player wants about looking closely at another, by its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closeness {
    /// Lets it look, asked or not.
    Allow(u32),
    /// Asks for its leave.
    Ask(u32),
    Revoke(u32),
    Look(u32),
    /// Whether everyone may look.
    Everyone(bool),
}

impl Closeness {
    pub(crate) fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match reader.u8()? {
            1 | 3 => Self::Allow(reader.u32()?),
            2 => Self::Ask(reader.u32()?),
            4 => Self::Look(reader.u32()?),
            5 => Self::Revoke(reader.u32()?),
            6 => Self::Everyone(true),
            7 => Self::Everyone(false),
            _ => return Err(WireError::InvalidValue),
        })
    }
}

/// Who may look closely at whom. `state` adds 1 if that player asked for it,
/// 2 if the viewer did, 4 if the viewer may and 8 if the other may.
/// ASSUMED(15.40): 2 comes from Canary; no menu of the client uses it.
pub fn inspection_state(writer: &mut Writer, player: u32, state: u8) {
    writer.u8(0x77).u32(player).u8(state);
}

/// `about` has the name and the value of each property.
pub fn inspection(
    writer: &mut Writer,
    player: u32,
    window: InspectWindow,
    (name, item): (&str, ItemView),
    (icons, about): (&[u16], &[(&str, &str)]),
) {
    // One item, not what someone wears.
    let window = match window {
        InspectWindow::Inspection => 0,
        InspectWindow::Cyclopedia => 1,
        InspectWindow::Proficiency => 2,
    };
    writer.u8(0x76).bool(false).u8(window).u32(player);
    writer.u8(1).text(name).item(item);
    let imbuements = u8::try_from(icons.len()).unwrap_or(u8::MAX);
    writer.u8(imbuements);
    for icon in icons.iter().take(imbuements.into()) {
        writer.u16(*icon);
    }
    let count = u8::try_from(about.len()).unwrap_or(u8::MAX);
    writer.u8(count);
    for (name, value) in about.iter().take(count.into()) {
        writer.text(name).text(value);
    }
}

/// Names of types, which the client asks for its action bars.
pub fn type_names(writer: &mut Writer, names: &[(u16, u8, &str)]) {
    let count = u8::try_from(names.len()).unwrap_or(u8::MAX);
    writer.u8(0xF4).u8(count);
    for &(type_id, amount, name) in names.iter().take(count.into()) {
        writer.u16(type_id).u8(amount).text(name);
    }
}

/// Which blessings a player has, with a bit for each from the Adventurer's
/// one, and how their icon looks: one of none, enough and all.
pub fn blessings(writer: &mut Writer, common: u8, owned: [u8; 8], is_adventurer: bool) {
    let state = match common {
        7.. => 3,
        5.. => 2,
        _ => 1,
    };
    let marks = (1_u16..).zip(owned).filter(|&(_, amount)| amount > 0);
    let marks = marks.fold(u16::from(is_adventurer), |marks, (place, _)| {
        marks | 1 << place
    });
    writer.u8(0x9C).u16(marks).u8(state);
}

/// What the blessings of a player do when it dies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlessingsView<'a> {
    /// What happened to them, the newest first: unix time, why, as the client
    /// numbers it, and the words.
    pub history: &'a [(u32, u8, &'a str)],
    /// How many of each came from the store.
    pub from_store: [u8; 8],
    /// How many times it has each one, from the twist of fate.
    pub blessings: [u8; 8],
    /// Whether the first of them exists in this world.
    pub has_twist: bool,
    pub is_adventurer: bool,
    pub is_promoted: bool,
    /// In a hundred, less experience and skills lost to monsters and, at the
    /// least and at the most, to players.
    pub spared: u8,
    pub spared_from_players: (u8, u8),
    /// In a hundred, how likely it is to lose the backpack. Nothing for a
    /// player who loses everything.
    pub container_loss: Option<u8>,
    pub has_skull: bool,
    pub has_amulet: bool,
}

pub fn blessings_dialog(writer: &mut Writer, view: BlessingsView<'_>) {
    const EVERYTHING: u8 = 255;
    /// How much less who is promoted loses (manual of the game).
    const PROMOTION: u8 = 30;
    // The first one is the Adventurer's Blessing, which has no icon.
    writer.u8(0x9B).u8(8 + u8::from(view.has_twist)).u16(1);
    writer.u8(view.is_adventurer.into()).u8(0);
    let amounts = view.blessings.into_iter().zip(view.from_store);
    for (place, (amount, from_store)) in (1_u16..).zip(amounts) {
        if place == 1 && !view.has_twist {
            continue;
        }
        writer.u16(1 << place).u8(amount).u8(from_store);
    }
    writer.bool(view.is_promoted).u8(PROMOTION);
    let (least, most) = view.spared_from_players;
    writer.u8(least).u8(most).u8(view.spared);
    let loss = view.container_loss.unwrap_or(EVERYTHING);
    writer.u8(loss).u8(loss);
    writer.bool(view.has_skull).bool(view.has_amulet);
    let count = u8::try_from(view.history.len()).unwrap_or(u8::MAX);
    writer.u8(count);
    for &(at, change, text) in view.history.iter().take(count.into()) {
        writer.u32(at).u8(change).text(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemExtra;

    /// Layouts read from the 15.40 client (`INSPECTIONLIST` and
    /// `BLESSINGSDIALOG`).
    #[test]
    fn windows_have_the_exact_bytes() {
        let mut writer = Writer::default();
        let item = ItemView {
            id: 9,
            extra: ItemExtra::Count(2),
        };
        let about = (&[15][..], &[("B", "C")][..]);
        inspection(
            &mut writer,
            5,
            InspectWindow::Cyclopedia,
            ("A", item),
            about,
        );
        let expected = [
            0x76, 0, 1, 5, 0, 0, 0, 1, 1, 0, b'A', 9, 0, 2, 1, 15, 0, 1, 1, 0, b'B', 1, 0, b'C',
        ];
        assert_eq!(writer.into_bytes(), expected);

        let mut writer = Writer::default();
        let view = BlessingsView {
            has_twist: true,
            ..BlessingsView::default()
        };
        blessings_dialog(&mut writer, view);
        assert!(writer.as_bytes().starts_with(&[0x9B, 9, 1, 0, 0, 0]));
        // 9 blessings of 4 bytes and 9 values, from the promotion on.
        assert_eq!(writer.as_bytes().len(), 2 + 9 * 4 + 10);
    }

    #[test]
    fn blessings_are_told_one_by_one_with_their_history() {
        let mut writer = Writer::default();
        blessings(&mut writer, 5, [0, 1, 1, 1, 1, 1, 0, 0], false);
        // The bit of the Adventurer's Blessing is not lit.
        assert_eq!(writer.into_bytes(), [0x9C, 0b0111_1100, 0, 2]);
        let mut writer = Writer::default();
        let view = BlessingsView {
            blessings: [0, 3, 0, 0, 0, 0, 0, 0],
            from_store: [0, 1, 0, 0, 0, 0, 0, 0],
            history: &[(7, 3, "A")],
            ..BlessingsView::default()
        };
        blessings_dialog(&mut writer, view);
        let told = writer.into_bytes();
        assert_eq!(told[..10], [0x9B, 8, 1, 0, 0, 0, 4, 0, 3, 1]);
        assert!(told.ends_with(&[1, 7, 0, 0, 0, 3, 1, 0, b'A']));
    }
}
