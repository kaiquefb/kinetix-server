// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! Powers that players put on their equipment for a while.

use std::collections::HashMap;

use kinetix_core::Element;
use serde::Deserialize;

use crate::gear::{FightSkill, Gear};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imbuement {
    /// Its place in the list, from 1. Items keep it, so the order of the file
    /// cannot change.
    pub number: u16,
    /// With its strength, as "Powerful Strike".
    pub name: Box<str>,
    /// The same for every strength, as "Strike".
    pub family: Box<str>,
    pub description: Box<str>,
    /// From 1, the weakest, to 3.
    pub strength: u8,
    pub category: u8,
    pub icon: u16,
    pub premium: bool,
    /// What a player has to have done to know it; zero for nothing.
    pub storage: u32,
    /// Types it is made of, with how many of each.
    pub parts: Vec<(u16, u16)>,
    /// The scroll that holds it; zero for none.
    pub scroll: u16,
    pub price: u32,
    pub removal_price: u32,
    /// How long it lasts.
    pub seconds: u32,
    /// Runs out all the time it is worn, and not only in fights.
    pub always_runs: bool,
    /// What it does as a piece of equipment would.
    pub gear: Gear,
    /// How much of the physical damage of a weapon turns into an element, in
    /// a hundred.
    pub turns: Option<(Element, u8)>,
    /// More weight, in a hundred.
    pub capacity: u8,
    /// How often it keeps a paralysis away, in a hundred.
    pub deflects: u8,
}

/// The name an item type gives to each category it takes.
const CATEGORIES: [(&str, u8); 22] = [
    ("elemental damage", 0),
    ("life leech", 1),
    ("mana leech", 2),
    ("critical hit", 3),
    ("elemental protection death", 4),
    ("elemental protection earth", 5),
    ("elemental protection fire", 6),
    ("elemental protection ice", 7),
    ("elemental protection energy", 8),
    ("elemental protection holy", 9),
    ("increase speed", 10),
    ("skillboost axe", 11),
    ("skillboost sword", 12),
    ("skillboost club", 13),
    ("skillboost shielding", 14),
    ("skillboost distance", 15),
    ("skillboost magic level", 16),
    ("increase capacity", 17),
    ("skillboost fist", 18),
    ("paralysis deflection", 19),
    ("paralysis removal", 19),
    ("vibrancy", 19),
];

pub(crate) fn category(name: &str) -> Option<u8> {
    let mut known = CATEGORIES.iter();
    known.find(|(known, _)| *known == name).map(|&(_, it)| it)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    /// Categories that run out all the time.
    #[serde(default)]
    always_run: Vec<String>,
    strength: Vec<RawStrength>,
    imbuement: Vec<RawImbuement>,
}

/// What all imbuements of a strength have in common.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStrength {
    number: u8,
    name: String,
    price: u32,
    removal_price: u32,
    seconds: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawImbuement {
    name: String,
    strength: u8,
    category: String,
    icon: u16,
    #[serde(default)]
    premium: bool,
    #[serde(default)]
    storage: u32,
    #[serde(default)]
    description: Box<str>,
    effect: Effect,
    #[serde(default)]
    items: Vec<RawPart>,
    #[serde(default)]
    scroll: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPart {
    id: u16,
    count: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Effect {
    Damage { element: String, percent: u8 },
    Protection { element: String, percent: i8 },
    Critical { damage: u16, chance: u16 },
    LifeLeech(u16),
    ManaLeech(u16),
    Skill { name: String, points: i8 },
    Magic(i8),
    Speed(i16),
    Capacity(u8),
    Paralysis(u8),
}

/// Reads the list.
///
/// # Errors
/// Fails on malformed TOML and on an imbuement that cannot be understood.
pub fn read(text: &str) -> Result<Vec<Imbuement>, String> {
    let raw: Raw = toml::from_str(text).map_err(|error| error.to_string())?;
    let mut strengths = HashMap::new();
    for strength in raw.strength {
        let number = strength.number;
        if strengths.insert(number, strength).is_some() {
            return Err(format!("strength {number} is there twice"));
        }
    }
    let always = raw.always_run.iter().map(|name| known_category(name));
    let always: Vec<u8> = always.collect::<Result<_, _>>()?;
    let list = raw.imbuement.into_iter().zip(1..).map(|(raw, place)| {
        let name = format!("{} {}", raw.name, raw.strength);
        let read = imbuement(place, raw, &strengths, &always);
        read.map_err(|reason| format!("{name}: {reason}"))
    });
    list.collect()
}

fn known_category(name: &str) -> Result<u8, String> {
    category(name).ok_or_else(|| format!("unknown category {name:?}"))
}

fn imbuement(
    place: u16,
    raw: RawImbuement,
    strengths: &HashMap<u8, RawStrength>,
    always: &[u8],
) -> Result<Imbuement, String> {
    let strength = strengths.get(&raw.strength).ok_or("an unknown strength")?;
    let category = known_category(&raw.category)?;
    let mut imbuement = Imbuement {
        number: place,
        name: format!("{} {}", strength.name, raw.name).into(),
        family: raw.name.into(),
        description: raw.description,
        strength: raw.strength,
        category,
        // The client has one picture for each strength, side by side.
        icon: raw.icon + u16::from(raw.strength.saturating_sub(1)),
        premium: raw.premium,
        storage: raw.storage,
        parts: raw.items.iter().map(|it| (it.id, it.count)).collect(),
        scroll: raw.scroll,
        price: strength.price,
        removal_price: strength.removal_price,
        seconds: strength.seconds,
        always_runs: always.contains(&category),
        ..Imbuement::default()
    };
    raw.effect.apply(&mut imbuement)?;
    Ok(imbuement)
}

impl Effect {
    fn apply(self, imbuement: &mut Imbuement) -> Result<(), String> {
        let known =
            |name: &str| Element::named(name).ok_or_else(|| format!("unknown element {name:?}"));
        let gear = &mut imbuement.gear;
        match self {
            Self::Damage { element, percent } => {
                imbuement.turns = Some((known(&element)?, percent.min(100)));
            }
            Self::Protection { element, percent } => {
                gear.resistances.set(known(&element)?, percent);
            }
            Self::Critical { damage, chance } => {
                gear.edge.critical_damage = damage;
                gear.edge.critical_chance = chance;
            }
            Self::LifeLeech(amount) => gear.edge.life_leech = amount,
            Self::ManaLeech(amount) => gear.edge.mana_leech = amount,
            Self::Skill { name, points } => {
                let skill = match name.as_str() {
                    "fist" => FightSkill::Fist,
                    "club" => FightSkill::Club,
                    "sword" => FightSkill::Sword,
                    "axe" => FightSkill::Axe,
                    "distance" => FightSkill::Distance,
                    "shielding" => FightSkill::Shielding,
                    other => return Err(format!("unknown skill {other:?}")),
                };
                if let Some(level) = gear.skills.get_mut(skill as usize) {
                    *level = points;
                }
            }
            Self::Magic(points) => gear.magic = points,
            Self::Speed(points) => gear.speed = points,
            Self::Capacity(percent) => imbuement.capacity = percent,
            Self::Paralysis(chance) => imbuement.deflects = chance,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str = r#"
        always_run = ["increase speed"]
        [[strength]]
        number = 3
        name = "Powerful"
        price = 200000
        removal_price = 15000
        seconds = 72000
    "#;

    #[test]
    fn reads_what_each_one_does() {
        let text = format!(
            r#"{START}
            [[imbuement]]
            name = "Scorch"
            strength = 3
            category = "elemental damage"
            icon = 13
            premium = true
            storage = 7
            description = "Hot."
            effect = {{ damage = {{ element = "fire", percent = 50 }} }}
            items = [{{ id = 9636, count = 25 }}]
            scroll = 51459
            [[imbuement]]
            name = "Strike"
            strength = 3
            category = "critical hit"
            icon = 1
            effect = {{ critical = {{ damage = 4000, chance = 500 }} }}
            [[imbuement]]
            name = "Swiftness"
            strength = 3
            category = "increase speed"
            icon = 2
            effect = {{ speed = 30 }}"#
        );
        let [scorch, strike, swiftness] = &read(&text).unwrap()[..] else {
            panic!("there are three")
        };
        assert_eq!((scorch.number, &*scorch.name), (1, "Powerful Scorch"));
        assert_eq!((&*scorch.family, scorch.icon), ("Scorch", 15));
        assert_eq!(scorch.turns, Some((Element::Fire, 50)));
        assert_eq!(
            (&scorch.parts[..], scorch.scroll),
            (&[(9636, 25)][..], 51_459)
        );
        assert_eq!((scorch.price, scorch.storage), (200_000, 7));
        assert!(!scorch.always_runs && scorch.premium);
        assert_eq!(strike.gear.edge.critical_damage, 4_000);
        assert_eq!(strike.gear.edge.critical_chance, 500);
        assert!(swiftness.always_runs && swiftness.gear.speed == 30);
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        for wrong in [
            "strength = 9\ncategory = 'life leech'\neffect = { life_leech = 1 }",
            "strength = 3\ncategory = 'luck'\neffect = { life_leech = 1 }",
            "strength = 3\ncategory = 'life leech'\neffect = { luck = 1 }",
            "strength = 3\ncategory = 'life leech'",
            "strength = 3\ncategory = 'life leech'\neffect = { skill = { name = 'luck', points = 1 } }",
        ] {
            let text = format!("{START}\n[[imbuement]]\nname = 'A'\nicon = 1\n{wrong}");
            assert!(read(&text).is_err(), "{wrong}");
        }
    }

    /// Items keep the number of what is on them.
    #[test]
    fn the_list_of_the_server_is_read() {
        let list = read(include_str!("../../../data/items/imbuements.toml")).unwrap();
        assert_eq!(list.len(), 72);
        let named = |number: usize| &*list[number - 1].name;
        assert_eq!(
            (named(1), named(72)),
            ("Basic Scorch", "Powerful Featherweight")
        );
    }
}
