// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! What a player can do with its level, skills and equipment, and how they
//! grow.

use kinetix_core::Element;
use kinetix_data::{
    gear::{Arm, Edge, FightSkill, Gear, Gift},
    notes::Notes,
    proficiency::Gain,
};

use crate::{
    Creature, CreatureId, Feat, GameEvent, MessageKind, Player, Skill, Vocation, World,
    condition::State,
    inventory::slot,
    player::{experience_for_level, level_for_experience, level_progress},
    vocation::FIRST_SKILL_LEVEL,
};

/// How much faster than usual players grow in this world.
#[derive(Clone, Debug, PartialEq)]
pub struct Rates {
    /// From each level on, in rising order.
    pub experience: Vec<(u32, f64)>,
    pub skill: f64,
    pub magic: f64,
    pub loot: f64,
    /// What each monster killed counts for in the bestiary.
    pub bestiary: u32,
    /// Of what kills teach about the weapon held.
    pub proficiency: f64,
    /// Whether the first levels learn faster.
    pub helps_beginners: bool,
}

/// What the mitigation of a player is made of. The first two are percents that
/// add up, and the others multiply them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MitigationParts {
    pub defense: f64,
    pub skill: f64,
    pub gear: f64,
    pub wheel: f64,
}

impl Default for MitigationParts {
    fn default() -> Self {
        Self {
            defense: 0.0,
            skill: 0.0,
            gear: 1.0,
            wheel: 1.0,
        }
    }
}

impl Default for Rates {
    fn default() -> Self {
        Self {
            experience: Vec::new(),
            skill: 1.0,
            magic: 1.0,
            loot: 1.0,
            bestiary: 1,
            proficiency: 1.0,
            helps_beginners: false,
        }
    }
}

impl Rates {
    /// What is added to the experience of a level, in a hundred: twice as much
    /// for the first two, and a little less at each one until there is none.
    /// ASSUMED(15.40): the client only shows the number; the line between both
    /// ends is what players wrote down.
    fn head_start(&self, level: u32) -> u16 {
        const LAST: u32 = 50;
        let left = LAST - level.clamp(2, LAST);
        let percent = if self.helps_beginners {
            left * 100 / (LAST - 2)
        } else {
            0
        };
        u16::try_from(percent).unwrap_or(0)
    }

    fn experience_at(&self, level: u32) -> f64 {
        let steps = self.experience.iter().rev();
        steps
            .copied()
            .find_map(|(from, rate)| (from <= level).then_some(rate))
            .unwrap_or(1.0)
    }
}

/// Slots whose armor counts.
const ARMOR_SLOTS: [u8; 7] = [1, 2, 4, 7, 8, 9, 10];
const SKILL_NAMES: [&str; 7] = [
    "fist fighting",
    "club fighting",
    "sword fighting",
    "axe fighting",
    "distance fighting",
    "shielding",
    "fishing",
];
/// Speed of anyone at level 1.
const BASE_SPEED: u32 = 110;
/// Minutes of stamina above which premium players learn more.
const RESTED: u16 = 39 * 60;
/// Below these, everyone learns less.
pub(crate) const TIRED: u16 = 14 * 60;

/// What makes the experience of a kill worth more.
#[derive(Clone, Copy, Debug, Default)]
pub struct Prized {
    /// Number of the kind in the bestiary, or zero.
    pub race: u16,
    /// Whether it was a danger as a hazard says.
    pub is_hazardous: bool,
}

fn times(amount: u64, rate: f64) -> u64 {
    // Large amounts lose nothing that matters, and the result stops at the
    // limits of the type.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let result = (amount as f64 * rate).round() as u64;
    result
}

impl Player {
    /// Whether the level, magic level and vocation are enough to use something
    /// at full strength.
    #[must_use]
    pub fn meets(&self, gear: &Gear) -> bool {
        self.level >= gear.level.into()
            && self.magic.level >= gear.magic_level
            && gear.vocations.allow(self.vocation)
    }

    /// The element whose spells its stance makes better.
    #[must_use]
    pub fn stance(&self) -> Option<Element> {
        self.stance
    }

    /// How much stamina changes the experience of a hunt (tibia.com, manual
    /// 5.1.4). Who has none left learns nothing.
    fn restedness(&self, unix: u64) -> f64 {
        let premium = u64::from(self.premium_until) > unix;
        match self.stamina_minutes {
            minutes if minutes > RESTED && premium => 1.5,
            minutes if minutes > TIRED => 1.0,
            0 => 0.0,
            _ => 0.5,
        }
    }

    /// Progress to the next level of a skill, in hundredths of a percent.
    #[must_use]
    pub fn skill_progress(&self, skill: usize) -> u16 {
        let vocation = Vocation::get(self.vocation);
        self.skills.get(skill).map_or(0, |known| {
            progress(
                known.tries,
                vocation.tries_for(skill, known.level.saturating_add(1)),
            )
        })
    }

    #[must_use]
    pub fn magic_progress(&self) -> u16 {
        let next = Vocation::get(self.vocation).mana_for(self.magic.level.saturating_add(1));
        progress(self.magic.tries, next)
    }
}

fn progress(done: u64, needed: u64) -> u16 {
    const WHOLE: u128 = 10_000;
    let part = u128::from(done) * WHOLE / u128::from(needed.max(1));
    u16::try_from(part.min(WHOLE)).unwrap_or(0)
}

impl World {
    pub(crate) fn gear_in(&self, id: CreatureId, slot: u8) -> Option<(u16, &Gear)> {
        let type_id = self.body(id)?.get(usize::from(slot))?.as_ref()?.type_id;
        Some((type_id, self.types.gear(type_id)?))
    }

    /// Everything worn that the player is able to benefit from.
    pub(crate) fn worn_gear(&self, id: CreatureId) -> impl Iterator<Item = &Gear> + '_ {
        let imbued = self.worn_imbuements(id).map(|imbuement| &imbuement.gear);
        self.bare_gear(id).chain(imbued)
    }

    /// The same, without what was put on it.
    fn bare_gear(&self, id: CreatureId) -> impl Iterator<Item = &Gear> + '_ {
        (1..=slot::EXTRA)
            .filter_map(move |slot| self.gear_in(id, slot))
            .map(|(_, gear)| gear)
            .filter(move |gear| self.helps(id, gear) && !matches!(gear.arm, Arm::Ammunition(_)))
    }

    /// Whether something gives what it promises to a player who wears it, there
    /// where it is.
    pub(crate) fn helps(&self, id: CreatureId, gear: &Gear) -> bool {
        self.creature(id).is_some_and(|creature| {
            creature.player().is_some_and(|player| player.meets(gear))
                && (gear.map_part == 0 || self.map_part(creature.position()) == Some(gear.map_part))
        })
    }

    /// What is told about everything worn that helps the player.
    pub(crate) fn worn_notes(&self, id: CreatureId) -> impl Iterator<Item = &Notes> + '_ {
        let body = self.body(id).into_iter().flatten();
        let worn = body.take(usize::from(slot::STORE_INBOX)).flatten();
        worn.filter(move |item| {
            let gear = self.types.gear(item.type_id);
            gear.is_none_or(|gear| self.helps(id, gear))
        })
        .filter_map(|item| self.types.notes(item.type_id))
    }

    /// The weapon in either hand.
    pub(crate) fn weapon(&self, id: CreatureId) -> Option<(u8, u16, &Gear)> {
        [slot::LEFT_HAND, slot::RIGHT_HAND]
            .into_iter()
            .filter_map(|slot| {
                self.gear_in(id, slot)
                    .map(|(item, gear)| (slot, item, gear))
            })
            .find(|(_, _, gear)| {
                matches!(
                    gear.arm,
                    Arm::Melee(_) | Arm::Launcher(_) | Arm::Thrown | Arm::Wand
                )
            })
    }

    fn shield(&self, id: CreatureId) -> Option<&Gear> {
        [slot::RIGHT_HAND, slot::LEFT_HAND]
            .into_iter()
            .filter_map(|slot| self.gear_in(id, slot))
            .map(|(_, gear)| gear)
            .find(|gear| matches!(gear.arm, Arm::Shield | Arm::Spellbook))
    }

    pub(crate) fn has_shield(&self, id: CreatureId) -> bool {
        self.shield(id)
            .is_some_and(|gear| gear.arm == Arm::Shield || gear.defense > 0)
    }

    pub(crate) fn strengths(
        &self,
        id: CreatureId,
    ) -> impl Iterator<Item = &crate::condition::Strength> + '_ {
        self.creature(id)
            .into_iter()
            .flat_map(|creature| &creature.conditions)
            .filter_map(|condition| match &condition.state {
                State::Strength(strength) => Some(&**strength),
                _ => None,
            })
    }

    /// Level of a skill with everything that changes it.
    #[must_use]
    pub fn skill_level(&self, id: CreatureId, skill: usize) -> u16 {
        let base = self
            .creature(id)
            .and_then(Creature::player)
            .and_then(|player| player.skills.get(skill))
            .map_or(0, |skill| skill.level);
        let player = self.creature(id).and_then(Creature::player);
        let loyal = player.map_or(0, |player| player.loyal_skill(skill));
        let worn = self.worn_gear(id).filter_map(|gear| gear.skills.get(skill));
        let mut level = i64::from(loyal) + worn.map(|&extra| i64::from(extra)).sum::<i64>();
        for strength in self.strengths(id) {
            let percent = strength.skills_percent.get(skill).copied().unwrap_or(100);
            let extra = strength.skills.get(skill).copied().unwrap_or(0);
            level += i64::from(extra) + i64::from(base) * (i64::from(percent) - 100) / 100;
        }
        level += self.wheel_skill(id, skill) + self.perk_skill(id, skill);
        level += level * self.stance_skill_percent(id, skill) / 100;
        u16::try_from(level.max(0)).unwrap_or(u16::MAX)
    }

    /// Magic level with everything that changes it.
    #[must_use]
    pub fn magic_level(&self, id: CreatureId) -> u16 {
        let base = self
            .creature(id)
            .and_then(Creature::player)
            .map_or(0, |player| player.magic.level);
        let player = self.creature(id).and_then(Creature::player);
        let loyal = player.map_or(0, Player::loyal_magic);
        let worn = self.worn_gear(id).map(|gear| i64::from(gear.magic));
        let mut level = i64::from(loyal) + worn.sum::<i64>();
        for strength in self.strengths(id) {
            level += i64::from(strength.magic)
                + i64::from(base) * (i64::from(strength.magic_percent) - 100) / 100;
        }
        level += self.wheel_magic(id) + i64::from(self.perk(id, Gain::Magic));
        u16::try_from(level.max(0)).unwrap_or(u16::MAX)
    }

    /// Magic level for damage of an element, or for healing.
    #[must_use]
    pub fn magic_level_of(&self, id: CreatureId, element: Element) -> u16 {
        let worn = self.worn_gear(id);
        let extra: i32 = worn
            .map(|gear| i32::from(gear.element_magic.get(element)))
            .sum();
        let perks = self.perk(id, Gain::ElementMagic(element));
        let extra = extra + i32::try_from(perks).unwrap_or(0) + self.wheel_magic_of(id, element);
        let whole = i32::from(self.magic_level(id)) + extra;
        u16::try_from(whole.max(0)).unwrap_or(u16::MAX)
    }

    /// The element the weapon of a monk gives to spells.
    #[must_use]
    pub fn weapon_bond(&self, id: CreatureId) -> Option<Element> {
        self.weapon(id).and_then(|(_, _, gear)| gear.bond)
    }

    /// Where the edge of a player comes from: itself, what it wears, the
    /// imbuements it has, its wheel and the perks of its weapon.
    #[must_use]
    pub fn edge_sources(&self, id: CreatureId) -> [Edge; 5] {
        let gear = self.bare_gear(id).map(|gear| gear.edge);
        let mut worn = Edge::default();
        for more in gear {
            worn.add(more);
        }
        let mut imbued = Edge::default();
        for more in self.worn_imbuements(id) {
            imbued.add(more.gear.edge);
        }
        [
            Self::OWN_EDGE,
            worn,
            imbued,
            self.wheel_edge(id),
            self.perk_edge(id),
        ]
    }

    /// What every character has (tibia.com, news 8421).
    const OWN_EDGE: Edge = Edge {
        critical_chance: 500,
        critical_damage: 1_000,
        life_leech: 0,
        mana_leech: 0,
    };

    /// What makes the blows of a creature better.
    #[must_use]
    pub fn edge(&self, id: CreatureId) -> Edge {
        let Some(creature) = self.creature(id) else {
            return Edge::default();
        };
        if let Some(monster) = creature.monster() {
            let more = match self.might(id) {
                Some(crate::Might::Overpower) => crate::soul::OVERPOWER,
                _ => (0, 0),
            };
            return Edge {
                critical_chance: monster.kind.critical_chance.saturating_add(more.0),
                critical_damage: more.1,
                ..Edge::default()
            };
        }
        let mut edge = Self::OWN_EDGE;
        let worn = self.worn_gear(id).map(|gear| gear.edge);
        for more in worn.chain(self.strengths(id).map(|strength| strength.edge)) {
            edge.add(more);
        }
        edge.add(self.wheel_edge(id));
        edge.add(self.perk_edge(id));
        edge
    }

    /// Hundredths of its damage a creature deals.
    pub(crate) fn strength_dealt(&self, id: CreatureId) -> u32 {
        let own = self.enraged(id, self.forge_attack(id), true);
        let own = own * self.echo_attack(id) / 100;
        self.strengths(id).fold(own, |percent, strength| {
            percent * u32::from(strength.dealt_percent) / 100
        })
    }

    /// How much less a monster resists its damage of an element. By CipSoft,
    /// what amplifies treats the target as that much more sensitive (tibia.com,
    /// forum post 39196391), and the items say it is only against monsters.
    pub(crate) fn amplified(&self, by: CreatureId, target: CreatureId, element: Element) -> i32 {
        if self.creature(target).and_then(Creature::monster).is_none() {
            return 0;
        }
        let pierces = self.strengths(by).map(|it| it.pierces.get(element));
        pierces.map(i32::from).sum()
    }

    pub(crate) fn lucky_charms(&self, id: CreatureId) -> u32 {
        let strengths = self.strengths(id);
        strengths.map(|it| u32::from(it.charm_chance)).sum()
    }

    pub(crate) fn strength_received(&self, id: CreatureId) -> u32 {
        let own = self.enraged(id, 100, false);
        self.strengths(id).fold(own, |percent, strength| {
            percent * u32::from(strength.received_percent) / 100
        })
    }

    /// Healing between two creatures, with all that changes it.
    pub(crate) fn healing(&self, by: Option<CreatureId>, id: CreatureId, amount: u32) -> u32 {
        let given = by.map_or(100, |by| {
            self.strengths(by).fold(100, |percent, strength| {
                percent * u32::from(strength.heals_percent) / 100
            })
        });
        let received = self.strengths(id).fold(100, |percent, strength| {
            percent * u32::from(strength.healed_percent) / 100
        });
        let sustained = by
            .filter(|&by| self.is_monk(by))
            .and_then(|by| Some((by, self.creature(by)?.player()?.virtue)))
            .filter(|&(_, virtue)| virtue == crate::Virtue::Sustain)
            .map_or(100, |(by, _)| if self.is_serene(by) { 170 } else { 135 });
        let share = crate::combat::share;
        share(share(share(amount, given), received), sustained)
    }

    pub(crate) fn gear_speed(&self, id: CreatureId) -> i32 {
        self.worn_gear(id).map(|gear| i32::from(gear.speed)).sum()
    }

    #[must_use]
    pub fn armor(&self, id: CreatureId) -> u32 {
        match self.creature(id).and_then(Creature::monster) {
            Some(monster) => crate::combat::share(monster.kind.armor, self.forge_defense(id)),
            None => ARMOR_SLOTS
                .into_iter()
                .filter_map(|slot| self.gear_in(id, slot))
                // ASSUMED(15.40): players tell that what is worn without its
                // level gives nothing.
                .filter(|(_, gear)| self.helps(id, gear))
                .map(|(_, gear)| u32::from(gear.armor))
                .sum(),
        }
    }

    /// The defense of a shield: one less for each level its owner lacks.
    ///
    /// ASSUMED(15.40): as players tell, and none for another vocation.
    fn shield_defense(&self, id: CreatureId, shield: &Gear) -> u32 {
        let Some(player) = self.creature(id).and_then(Creature::player) else {
            return 0;
        };
        if !shield.vocations.allow(player.vocation) || player.magic.level < shield.magic_level {
            return 0;
        }
        let missing = u32::from(shield.level).saturating_sub(player.level);
        u32::from(shield.defense).saturating_sub(missing)
    }

    /// What the weapon adds to the defense of a shield.
    fn extra_defense(&self, id: CreatureId) -> i32 {
        self.weapon(id)
            .filter(|(_, _, gear)| self.helps(id, gear))
            .map_or(0, |(_, _, gear)| gear.extra_defense.into())
    }

    /// The most a block can stop.
    #[must_use]
    pub fn defense(&self, id: CreatureId) -> u32 {
        if let Some(creature) = self.creature(id)
            && let Some(monster) = creature.monster()
        {
            let defense = crate::combat::share(monster.kind.defense, self.forge_defense(id));
            return defense.saturating_add_signed(creature.extra_defense());
        }
        // Small and not negative by construction.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let defense = self.held_defense(id).2.max(0.0) as u32;
        defense
    }

    /// What a player holds defends this much, with this skill, and both
    /// together are the last number.
    #[must_use]
    pub fn held_defense(&self, id: CreatureId) -> (f64, FightSkill, f64) {
        const BARE_HANDS: u32 = 7;
        if self.creature(id).and_then(Creature::player).is_none() {
            return (0.0, FightSkill::Fist, 0.0);
        }
        let weapon = self.weapon(id).map(|(_, _, gear)| gear);
        // What a weapon adds counts only beside a shield.
        let (value, skill) = if let Some(shield) = self.shield(id) {
            let value = self.shield_defense(id, shield);
            let value = value.saturating_add_signed(self.extra_defense(id));
            (value, FightSkill::Shielding)
        } else if let Some(weapon) = weapon {
            let skill = match weapon.arm {
                Arm::Melee(skill) => skill,
                Arm::Launcher(_) | Arm::Thrown => FightSkill::Distance,
                _ => FightSkill::Fist,
            };
            (weapon.defense.into(), skill)
        } else {
            (BARE_HANDS, FightSkill::Fist)
        };
        // ASSUMED(15.40): players worked it out from what the client showed in
        // the balanced mode (the page of formulas of the wiki); when the modes
        // ended the shields themselves got better (tibia.com, news 8833).
        let level = f64::from(self.skill_level(id, skill as usize));
        let value = f64::from(value) + self.perk_defense(id);
        (value, skill, value * (level + 10.0) / 40.0)
    }

    /// Percentage of any damage that shielding takes away.
    #[must_use]
    pub fn mitigation(&self, id: CreatureId) -> f64 {
        let Some(creature) = self.creature(id) else {
            return 0.0;
        };
        if let Some(monster) = creature.monster() {
            return monster.kind.mitigation * f64::from(self.forge_defense(id)) / 100.0;
        }
        let parts = self.mitigation_parts(id);
        let whole = (parts.skill + parts.defense) * parts.gear * parts.wheel;
        (whole * 100.0).ceil() / 100.0
    }

    /// What the mitigation of a player is made of.
    #[must_use]
    pub fn mitigation_parts(&self, id: CreatureId) -> MitigationParts {
        let Some(player) = self.creature(id).and_then(Creature::player) else {
            return MitigationParts::default();
        };
        // ASSUMED(15.40): there is no fighting mode any more and Canary keeps
        // the numbers of the attacking one.
        const FIGHTING: f64 = 0.8;
        let rules = Vocation::get(player.vocation).mitigation;
        let weapon = self.weapon(id).map(|(_, _, gear)| gear);
        let shield = self.shield(id);
        let ranged = weapon.is_some_and(|gear| matches!(gear.arm, Arm::Launcher(_)))
            || shield.is_some_and(|gear| gear.arm == Arm::Spellbook);
        let (factor, defense) = match (shield, weapon) {
            (Some(shield), _) => (
                rules.shield,
                f64::from(self.shield_defense(id, shield)) + f64::from(self.extra_defense(id)),
            ),
            (None, Some(weapon)) => (
                rules.weapon,
                f64::from(weapon.defense) + f64::from(weapon.extra_defense),
            ),
            (None, None) => (rules.shield, 0.0),
        };
        let defense = defense + self.perk_defense(id);
        let skill =
            f64::from(self.skill_level(id, FightSkill::Shielding as usize)) * rules.skill / 100.0;
        let distance = if ranged { rules.weapon } else { 1.0 };
        let more = self.powers(id).map_or(0, |powers| powers.mitigation);
        MitigationParts {
            defense: factor * defense / 100.0 * FIGHTING,
            skill: skill * FIGHTING,
            gear: distance,
            wheel: 1.0 + f64::from(more) / 10_000.0,
        }
    }

    /// Percentage of an element that does nothing to a creature.
    #[must_use]
    pub fn resistance(&self, id: CreatureId, element: Element) -> i32 {
        let own = match self.creature(id).and_then(Creature::monster) {
            Some(monster) => i32::from(monster.kind.resistances.get(element)),
            None => {
                // Each piece takes its part of what the others let through.
                let through = self.worn_gear(id).fold(100.0, |through: f64, gear| {
                    through * (1.0 - f64::from(gear.resistances.get(element)) / 100.0)
                });
                // Between -100 and 100 by far.
                #[allow(clippy::cast_possible_truncation)]
                let resistance = (100.0 - through).round() as i32;
                resistance
            }
        };
        let strengths = self.strengths(id);
        own + strengths
            .map(|strength| i32::from(strength.resistances.get(element)))
            .sum::<i32>()
    }

    /// Whether a kind of condition never gets hold of a creature.
    #[must_use]
    pub fn is_immune(&self, id: CreatureId, kind: crate::Ailment) -> bool {
        if let Some(monster) = self.creature(id).and_then(Creature::monster)
            && monster.kind.immunities.contains(&kind)
        {
            return true;
        }
        let gift = match kind {
            crate::Ailment::Drunk => Some(Gift::Sobriety),
            crate::Ailment::Drown => Some(Gift::Breath),
            _ => None,
        };
        gift.is_some_and(|gift| self.has_gift(id, gift))
            || kind
                .element()
                .is_some_and(|element| self.resistance(id, element) >= 100)
    }

    /// What a player learns at its level and what stamina makes of it, both in
    /// hundredths of the usual.
    #[must_use]
    pub fn experience_rates(&self, id: CreatureId) -> (u16, u16) {
        let Some(player) = self.creature(id).and_then(Creature::player) else {
            return (100, 100);
        };
        let hundredths = |rate: f64| u16::try_from(times(100, rate)).unwrap_or(u16::MAX);
        let rest = player.restedness(self.unix_time());
        (
            hundredths(self.teaches(player) * self.feast(id)),
            hundredths(rest),
        )
    }

    /// What the world teaches at the level of a player, in hundredths of the
    /// usual, without what takes place today.
    #[must_use]
    pub fn level_rate(&self, id: CreatureId) -> u16 {
        let player = self.creature(id).and_then(Creature::player);
        let rate = player.map_or(1.0, |player| self.teaches(player));
        u16::try_from(times(100, rate)).unwrap_or(u16::MAX)
    }

    /// How many times the usual the world teaches a player.
    fn teaches(&self, player: &crate::Player) -> f64 {
        let more = self.premium_more(player, self.rules.premium_bonus_exp);
        self.rates.experience_at(player.level) * more
    }

    /// What a bonus of premium accounts, in percent, multiplies for a player.
    fn premium_more(&self, player: &crate::Player, percent: u16) -> f64 {
        match player.is_premium(self.unix_time()) {
            true => 1.0 + f64::from(percent) / 100.0,
            false => 1.0,
        }
    }

    /// How many times more likely the loot of a player is for its premium.
    pub(crate) fn premium_loot(&self, id: CreatureId) -> f64 {
        let player = self.creature(id).and_then(Creature::player);
        player.map_or(1.0, |player| {
            self.premium_more(player, self.rules.premium_bonus_loot)
        })
    }

    /// How many times the usual the loot of a player is, without what takes
    /// place today.
    #[must_use]
    pub fn loot_rate(&self, id: CreatureId) -> f64 {
        self.rates.loot * self.premium_loot(id)
    }

    /// How many times the usual the skills and the magic level of a player
    /// grow today.
    #[must_use]
    pub fn training_rates(&self, id: CreatureId) -> (f64, f64) {
        let player = self.creature(id).and_then(Creature::player);
        let more = player.map_or(1.0, |player| {
            self.premium_more(player, self.rules.premium_bonus_skill)
        });
        let today = self.festivity.skill() * more;
        (self.rates.skill * today, self.rates.magic * today)
    }

    /// What a player learns more for being of a low level, in a hundred.
    #[must_use]
    pub fn head_start(&self, id: CreatureId) -> u16 {
        let player = self.creature(id).and_then(Creature::player);
        player.map_or(0, |player| self.rates.head_start(player.level))
    }

    /// Gives experience as it is, without any rate.
    pub fn add_experience(&mut self, id: CreatureId, amount: u64) {
        self.gain_experience(id, amount);
    }

    /// The same, telling what it was for.
    pub(crate) fn reward_experience(&mut self, id: CreatureId, amount: u64, source: &'static str) {
        self.gain_from(id, (amount, amount), 0, source);
    }

    pub(crate) fn gain_experience(&mut self, id: CreatureId, amount: u64) {
        self.gain_from(id, (amount, amount), 0, "");
    }

    /// `amount` is what it gets and `raw` what that was before any bonus;
    /// `mastery` is what a mastery added, in thousandths.
    fn gain_from(
        &mut self,
        id: CreatureId,
        (amount, raw): (u64, u64),
        mastery: u16,
        source: &'static str,
    ) {
        self.set_experience(id, |experience| experience.saturating_add(amount));
        if amount == 0 {
            return;
        }
        const COLOR: u8 = 215;
        if let Some(victim) = self.named(id)
            && let Some(position) = self.creature(id).map(Creature::position)
        {
            self.emit(GameEvent::Learned {
                who: victim,
                position,
                experience: amount,
                raw,
                mastery,
                source,
                color: COLOR,
            });
        }
    }

    /// Experience of a monster, with the rates of the world and of the player.
    pub(crate) fn learn(&mut self, id: CreatureId, amount: u64, from: Prized) {
        let race = from.race;
        let unix = self.unix_time();
        let prey = self.prey_bonus(id, race, crate::PreyBonus::Experience);
        let boosted = race != 0 && race == self.boosted.beast;
        let Some(player) = self.creature(id).and_then(Creature::player) else {
            return;
        };
        let rest = player.restedness(unix);
        // Bonuses are added to each other, as the manual says of an event and a
        // boost (tibia.com, 6.3.5).
        // ASSUMED(15.40): so are the prey and the low level, and the rest
        // multiplies. Players measured it.
        let more = player.boosts().percent() + u32::from(self.rates.head_start(player.level));
        let more = f64::from(more + u32::from(prey)) / 100.0;
        let rate = self.teaches(player) * rest;
        let rate = rate * (self.feast_for(id, race) + more);
        let hazard = match from.is_hazardous {
            true => self.hazard_experience(id),
            false => 1_000,
        };
        let rate = rate * f64::from(hazard) / 1_000.0;
        let blight = self.creature(id).and_then(Creature::blight);
        let blight = blight.map_or(0, |blight| blight.experience);
        let rate = rate * f64::from(1_000 + u32::from(blight)) / 1_000.0;
        let rate = rate * self.instance_lesson(id);
        let mastery = self.animus_bonus(id, race);
        let rate = rate * f64::from(1_000 + u32::from(mastery)) / 1_000.0;
        let gained = times(amount, if boosted { rate * 2.0 } else { rate });
        // Earning as much as the level brings the soul back for a while.
        const SOUL_MS: u64 = 4 * 60_000;
        let now = self.now;
        if let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut)
            && gained >= player.level.into()
        {
            if player.soul_until <= now {
                player.soul_at = now + u64::from(Vocation::get(player.vocation).soul_every());
            }
            player.soul_until = now + SOUL_MS;
        }
        self.gain_from(id, (gained, amount), mastery, "");
        self.tire(id);
    }

    /// Hunting takes a minute of stamina each minute.
    fn tire(&mut self, id: CreatureId) {
        const MINUTE: u64 = 60_000;
        let now = self.now;
        let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) else {
            return;
        };
        if player.hunted_at > 0 && now < player.hunted_at + MINUTE {
            return;
        }
        let minutes = match player.hunted_at {
            0 => 1,
            before => u16::try_from((now - before) / MINUTE).map_or(2, |passed| passed.min(2)),
        };
        player.hunted_at = now.max(1);
        player.pass_boosts(minutes);
        player.stamina_minutes = player.stamina_minutes.saturating_sub(minutes);
        self.tell_once(GameEvent::StatsChanged { id });
        self.pass_prey_time(id, minutes * 60);
    }

    /// Takes experience, and levels with it.
    pub(crate) fn lose_experience(&mut self, id: CreatureId, amount: u64) {
        let player = self.creature(id).and_then(Creature::player);
        let lost = player.map_or(0, |player| player.experience.min(amount));
        self.set_experience(id, |experience| experience.saturating_sub(lost));
        if lost > 0 {
            self.emit(GameEvent::Unlearned {
                id,
                experience: lost,
            });
        }
    }

    pub(crate) fn set_experience(&mut self, id: CreatureId, change: impl FnOnce(u64) -> u64) {
        let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) else {
            return;
        };
        player.experience = change(player.experience);
        let before = player.level;
        let level = level_for_experience(player.experience);
        player.level = level;
        self.tell_once(GameEvent::StatsChanged { id });
        if level == before {
            return;
        }
        self.outgrow_blessing(id, before, level);
        self.after_wearing(id);
        self.mark_quiver(id);
        self.refresh_limits(id);
        if let Some(creature) = self.creatures.get_mut(id) {
            let speed = BASE_SPEED + level - 1;
            creature.speed = u16::try_from(speed).unwrap_or(u16::MAX);
            if level > before {
                creature.gain_health(u32::MAX);
                if let Some(player) = creature.player_mut() {
                    player.mana = player.max_mana;
                }
            }
        }
        self.refresh_speed(id);
        self.emit(GameEvent::HealthChanged { id });
        self.emit(GameEvent::SkillsChanged { id });
        // A list of preys costs more the higher the level.
        self.tell_once(GameEvent::PreysChanged { id });
        let verb = if level > before {
            "advanced"
        } else {
            "were downgraded"
        };
        let text = format!("You {verb} from Level {before} to Level {level}.");
        self.tell(id, MessageKind::Event, &text);
        if level > before {
            self.celebrate_feat(id, Feat::Level(level));
            self.triggers.push_back(crate::Trigger::Advance {
                id,
                skill: None,
                from: before,
                to: level,
            });
        }
    }

    /// Makes the limits of health, mana and weight agree with the level.
    pub fn refresh_limits(&mut self, id: CreatureId) {
        let (mut health, mut mana) = ((0_i64, 100_i64), (0_i64, 100_i64));
        for strength in self.strengths(id) {
            health.0 += i64::from(strength.max_health);
            health.1 += i64::from(strength.max_health_percent) - 100;
            mana.0 += i64::from(strength.max_mana);
            mana.1 += i64::from(strength.max_mana_percent) - 100;
        }
        let mut capacity = 0;
        if let Some(powers) = self.powers(id) {
            health.0 += i64::from(powers.health);
            mana.0 += i64::from(powers.mana);
            capacity = powers.capacity;
        }
        let Some(creature) = self.creatures.get_mut(id) else {
            return;
        };
        let Some(player) = creature.player_mut() else {
            return;
        };
        let vocation = Vocation::get(player.vocation);
        let changed = |base: u32, (extra, percent): (i64, i64)| {
            let total = i64::from(base) * percent.max(1) / 100 + extra;
            u32::try_from(total.max(1)).unwrap_or(u32::MAX)
        };
        player.max_mana = changed(vocation.max_mana(player.level), mana);
        player.mana = player.mana.min(player.max_mana);
        player.capacity = (vocation.capacity(player.level) + capacity).saturating_mul(100);
        let max_health = changed(vocation.max_health(player.level), health);
        creature.set_max_health(max_health);
        self.tell_once(GameEvent::StatsChanged { id });
    }

    /// Counts tries towards the next level of a skill.
    pub fn train(&mut self, id: CreatureId, skill: usize, tries: u64) {
        let tries = times(tries, self.training_rates(id).0);
        self.train_tries(id, skill, tries);
    }

    fn train_tries(&mut self, id: CreatureId, skill: usize, tries: u64) {
        if self.practises(id) {
            return;
        }
        let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) else {
            return;
        };
        let vocation = Vocation::get(player.vocation);
        let Some(known) = player.skills.get_mut(skill) else {
            return;
        };
        let before = known.level;
        climb(known, tries, |level| vocation.tries_for(skill, level));
        let after = known.level;
        self.tell_once(GameEvent::SkillsChanged { id });
        if after > before {
            let name = SKILL_NAMES.get(skill).copied().unwrap_or_default();
            let text = format!("You advanced to {name} level {after}.");
            self.tell(id, MessageKind::Event, &text);
            self.celebrate_feat(id, Feat::Skill(Some(skill), after));
            self.triggers.push_back(crate::Trigger::Advance {
                id,
                skill: u8::try_from(skill).ok(),
                from: before.into(),
                to: after.into(),
            });
        }
    }

    /// Gives whole character levels for a staff command, returning the gain.
    /// The experience calculation stays exact even for very high levels.
    pub fn raise_level(&mut self, id: CreatureId, levels: u16) -> u32 {
        let Some(player) = self.creature(id).and_then(Creature::player) else {
            return 0;
        };
        let before = player.level;
        let experience = player.experience;
        let wanted = experience_for_level(before.saturating_add(u32::from(levels)));
        let wanted = if wanted == u64::MAX {
            experience_for_level(level_for_experience(u64::MAX - 1))
        } else {
            wanted
        };
        if wanted <= experience {
            return 0;
        }
        self.add_experience(id, wanted - experience);
        self.creature(id)
            .and_then(Creature::player)
            .map_or(0, |player| player.level.saturating_sub(before))
    }

    /// Gives whole skill levels for a staff command, returning the gain.
    /// The tries stay in u64, and the world training rates do not multiply
    /// a grant of a specified number of levels.
    pub fn raise_skill(&mut self, id: CreatureId, skill: usize, levels: u16) -> u16 {
        let read = |world: &Self| {
            let player = world.creature(id)?.player()?;
            let magic = skill == player.skills.len();
            let known = if magic {
                player.magic
            } else {
                *player.skills.get(skill)?
            };
            Some((known, Vocation::get(player.vocation), magic))
        };
        let Some((initial, _, _)) = read(self) else {
            return 0;
        };
        let mut current = initial.level;
        for _ in 0..levels {
            let Some((known, vocation, magic)) = read(self) else {
                break;
            };
            let Some(next) = known.level.checked_add(1) else {
                break;
            };
            let cost = if magic {
                vocation.mana_for(next)
            } else {
                vocation.tries_for(skill, next)
            };
            if cost == u64::MAX {
                break;
            }
            let remaining = cost.saturating_sub(known.tries);
            if magic {
                self.study_mana(id, remaining);
            } else {
                self.train_tries(id, skill, remaining);
            }
            let after = read(self).map_or(current, |(known, _, _)| known.level);
            if after <= current {
                break;
            }
            current = after;
            if current.saturating_sub(initial.level) >= levels {
                break;
            }
        }
        current.saturating_sub(initial.level)
    }

    /// Counts what was trained while away, up to a level, and tells the
    /// result. Magic is the one after all skills. False if nothing changed.
    pub fn train_away(&mut self, id: CreatureId, skill: usize, tries: u64, most: u16) -> bool {
        const MAGIC: u8 = 13;
        // What counts is the event of when it comes back.
        let tries = times(tries, self.festivity.skill());
        let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) else {
            return false;
        };
        let vocation = Vocation::get(player.vocation);
        let is_magic = skill == player.skills.len();
        let most = match player.magic_limit {
            Some(limit) if is_magic => most.min(limit),
            _ => most,
        };
        let known = if is_magic {
            Some(&mut player.magic)
        } else {
            player.skills.get_mut(skill)
        };
        let needed = |level| match is_magic {
            true => vocation.mana_for(level),
            false => vocation.tries_for(skill, level),
        };
        let Some(known) = known.filter(|known| known.level < most && tries > 0) else {
            return false;
        };
        let before = *known;
        climb(known, tries, needed);
        if known.level >= most {
            *known = Skill {
                level: most,
                tries: 0,
            };
        }
        let after = *known;
        if after == before {
            return false;
        }
        self.tell_once(GameEvent::StatsChanged { id });
        self.tell_once(GameEvent::SkillsChanged { id });
        let name = SKILL_NAMES.get(skill).copied().unwrap_or("magic");
        let mut capital = name.to_owned();
        if let Some(first) = capital.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let progress = |skill: Skill| {
            let hundredths = u128::from(skill.tries) * 10_000
                / u128::from(needed(skill.level.saturating_add(1)).max(1));
            let (whole, rest) = (hundredths / 100, hundredths % 100);
            let next = skill.level.saturating_add(1);
            format!(
                "level {} (with {whole}.{rest:02}% progress towards level {next})",
                skill.level
            )
        };
        let text = format!(
            "Your {capital} skill changed from {} to {}.",
            progress(before),
            progress(after)
        );
        if after.level > before.level {
            self.triggers.push_back(crate::Trigger::Advance {
                id,
                skill: match is_magic {
                    true => Some(MAGIC),
                    false => u8::try_from(skill).ok(),
                },
                from: before.level.into(),
                to: after.level.into(),
            });
        }
        self.tell(id, MessageKind::Event, &text);
        true
    }

    /// Changes for how many minutes it may still train while away.
    pub fn change_training_time(&mut self, id: CreatureId, minutes: i32) {
        /// Twelve hours.
        const MOST: u16 = 720;
        if let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) {
            let left = i32::from(player.offline_training_minutes).saturating_add(minutes);
            let left = left.clamp(0, MOST.into());
            player.offline_training_minutes = u16::try_from(left).unwrap_or(MOST);
        }
        self.tell_once(GameEvent::StatsChanged { id });
    }

    /// Gives a skill a level, with part of the way to the next one. The magic
    /// level is the one after all skills.
    pub fn set_skill(&mut self, id: CreatureId, skill: usize, level: u16, tries: u64) {
        let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) else {
            return;
        };
        let known = if skill == player.skills.len() {
            Some(&mut player.magic)
        } else {
            player.skills.get_mut(skill)
        };
        if let Some(known) = known {
            *known = Skill { level, tries };
        }
        self.tell_once(GameEvent::StatsChanged { id });
        self.tell_once(GameEvent::SkillsChanged { id });
    }

    /// Changes the most mana until the level or what is worn changes.
    pub fn set_max_mana(&mut self, id: CreatureId, most: u32) {
        if let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) {
            player.max_mana = most;
            player.mana = player.mana.min(most);
        }
        self.tell_once(GameEvent::StatsChanged { id });
    }

    /// The same for the weight it can carry, in hundredths of an ounce.
    pub fn set_capacity(&mut self, id: CreatureId, most: u32) {
        if let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) {
            player.capacity = most;
        }
        self.tell_once(GameEvent::StatsChanged { id });
    }

    /// Spends mana; what is spent teaches magic.
    ///
    /// # Errors
    /// Fails if there is not enough.
    pub fn spend_mana(&mut self, id: CreatureId, amount: u32) -> Result<(), crate::Refusal> {
        let player = self
            .creatures
            .get_mut(id)
            .and_then(Creature::player_mut)
            .ok_or(crate::Refusal::NotPossible)?;
        player.mana = player
            .mana
            .checked_sub(amount)
            .ok_or(crate::Refusal::NotEnoughMana)?;
        if amount > 0 {
            self.study(id, amount.into());
        }
        Ok(())
    }

    /// The most the magic level grows to by training, until the player leaves.
    pub fn limit_magic(&mut self, id: CreatureId, most: Option<u16>) {
        if let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) {
            player.magic_limit = most;
        }
    }

    /// Counts mana as if it had been spent on spells.
    pub fn study(&mut self, id: CreatureId, mana: u64) {
        let mana = times(mana, self.training_rates(id).1);
        self.study_mana(id, mana);
    }

    fn study_mana(&mut self, id: CreatureId, mana: u64) {
        if self.practises(id) {
            return;
        }
        let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) else {
            return;
        };
        let vocation = Vocation::get(player.vocation);
        let before = player.magic.level;
        let limit = player.magic_limit.unwrap_or(u16::MAX);
        if before >= limit {
            return;
        }
        climb(&mut player.magic, mana, |level| vocation.mana_for(level));
        if player.magic.level >= limit {
            player.magic = Skill {
                level: limit,
                tries: 0,
            };
        }
        let after = player.magic.level;
        self.tell_once(GameEvent::StatsChanged { id });
        self.tell_once(GameEvent::SkillsChanged { id });
        if after > before {
            const MAGIC: u8 = 13;
            let text = format!("You advanced to magic level {after}.");
            self.tell(id, MessageKind::Event, &text);
            self.celebrate_feat(id, Feat::Skill(None, after));
            self.triggers.push_back(crate::Trigger::Advance {
                id,
                skill: Some(MAGIC),
                from: before.into(),
                to: after.into(),
            });
        }
    }

    /// Takes part of everything learned, in hundredths of a percent.
    pub(crate) fn unlearn(&mut self, id: CreatureId, hundredths: u32) {
        let part = f64::from(hundredths.min(10_000)) / 10_000.0;
        let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) else {
            return;
        };
        let vocation = Vocation::get(player.vocation);
        for (index, skill) in player.skills.iter_mut().enumerate() {
            fall_back(skill, FIRST_SKILL_LEVEL, part, |level| {
                vocation.tries_for(index, level)
            });
        }
        fall_back(&mut player.magic, 0, part, |level| vocation.mana_for(level));
        let lost = times(player.experience, part);
        self.lose_experience(id, lost);
        self.tell_once(GameEvent::SkillsChanged { id });
    }

    /// What goes on by itself for a player, each second.
    pub(crate) fn upkeep(&mut self, id: CreatureId) {
        let now = self.now;
        let Some(player) = self.creatures.get_mut(id).and_then(Creature::player_mut) else {
            return;
        };
        let vocation = Vocation::get(player.vocation);
        player.waits.retain(|&(_, until)| until > now);
        if player.soul_until > now && now >= player.soul_at {
            player.soul_at = now + u64::from(vocation.soul_every());
            if player.soul < vocation.max_soul() {
                player.soul += 1;
                self.tell_once(GameEvent::StatsChanged { id });
            }
        }
        self.review_fight(id);
        self.recover_at_rest(id);
        self.wear_favors(id);
    }

    /// Seconds for which what was eaten still gives strength.
    #[must_use]
    pub fn food_left(&self, id: CreatureId) -> u64 {
        let conditions = self.creature(id).map_or(&[][..], |it| &it.conditions);
        let food = conditions
            .iter()
            .find(|it| it.kind == crate::Ailment::Regeneration && it.slot == 0);
        food.map_or(0, |food| self.time_left(food) / 1000)
    }

    /// Eating gives strength for a while.
    pub fn feed(&mut self, id: CreatureId, seconds: u32) -> bool {
        const MOST: u64 = 1200;
        let Some(player) = self.creature(id).and_then(Creature::player) else {
            return false;
        };
        let vocation = Vocation::get(player.vocation);
        let total = self.food_left(id) + u64::from(seconds);
        if total >= MOST {
            return false;
        }
        let lasts = u32::try_from(total * 1000).ok();
        self.end_conditions(id, |it| {
            it.kind == crate::Ailment::Regeneration && it.slot == 0
        });
        let food = crate::Affliction {
            work: crate::Work::Regeneration {
                health: (1, vocation.health_every),
                mana: (2, vocation.mana_every),
            },
            ..crate::Affliction::simple(crate::Ailment::Regeneration, lasts)
        };
        self.afflict(id, &food, None)
    }

    pub fn tell(&mut self, id: CreatureId, kind: MessageKind, text: &str) {
        self.emit(GameEvent::Told {
            id,
            kind,
            text: text.into(),
        });
    }

    /// The level and how far the next one is, in hundredths of a percent.
    #[must_use]
    pub fn level_of(&self, id: CreatureId) -> Option<(u32, u16)> {
        let player = self.creature(id)?.player()?;
        Some((
            player.level,
            level_progress(player.level, player.experience),
        ))
    }
}

pub(crate) fn climb(skill: &mut Skill, tries: u64, needed: impl Fn(u16) -> u64) {
    skill.tries = skill.tries.saturating_add(tries);
    loop {
        let Some(next) = skill.level.checked_add(1) else {
            return;
        };
        let cost = needed(next);
        if cost == u64::MAX || skill.tries < cost {
            return;
        }
        skill.tries -= cost;
        skill.level = next;
    }
}

/// Everything it took to get this far.
pub(crate) fn worth(skill: Skill, least: u16, needed: impl Fn(u16) -> u64) -> u64 {
    let steps = (least..=skill.level).skip(1).map(needed);
    steps.fold(skill.tries, u64::saturating_add)
}

fn fall_back(skill: &mut Skill, least: u16, part: f64, needed: impl Fn(u16) -> u64) {
    let all = worth(*skill, least, &needed);
    let mut lost = times(all, part).min(all);
    while lost > skill.tries && skill.level > least {
        lost -= skill.tries;
        skill.tries = needed(skill.level);
        skill.level -= 1;
    }
    skill.tries = skill.tries.saturating_sub(lost);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_climb_and_fall_by_the_same_table() {
        let knight = Vocation::get(4);
        let needed = |level| knight.tries_for(2, level);
        let mut skill = Skill {
            level: 10,
            tries: 0,
        };
        climb(&mut skill, 50 + 55 + 10, needed);
        assert_eq!((skill.level, skill.tries), (12, 10));
        // Everything learned was worth 115 tries.
        fall_back(&mut skill, 10, 0.5, needed);
        assert_eq!((skill.level, skill.tries), (11, 7));
        fall_back(&mut skill, 10, 1.0, needed);
        assert_eq!((skill.level, skill.tries), (10, 0));
    }

    #[test]
    fn experience_rates_change_with_the_level() {
        let rates = Rates {
            experience: vec![(1, 7.0), (50, 3.0)],
            ..Rates::default()
        };
        assert_eq!(
            (rates.experience_at(49), rates.experience_at(50)),
            (7.0, 3.0)
        );
        assert_eq!(Rates::default().experience_at(8), 1.0);
    }

    #[test]
    fn beginners_learn_faster_until_level_fifty() {
        let rates = Rates {
            helps_beginners: true,
            ..Rates::default()
        };
        let percents = [1, 2, 3, 6, 14, 15, 49, 50, 900].map(|level| rates.head_start(level));
        assert_eq!(percents, [100, 100, 97, 91, 75, 72, 2, 0, 0]);
        assert_eq!(Rates::default().head_start(1), 0);
    }
}
