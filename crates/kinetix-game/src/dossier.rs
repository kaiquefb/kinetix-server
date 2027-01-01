// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! All that is shown of a character on sale before someone bids for it.
//!
//! Who is on sale does not play, so it is not in the world. It is brought in
//! for as long as it takes to look at it, in a place of no map, and everything
//! that would come of that is thrown away.
//!
//! ASSUMED(15.40): the official website is where this is seen, so what each
//! section has comes from there, and not from the client.

use std::sync::Arc;

use kinetix_core::{ItemPlace, Outfit, SaleSection, StoredItem};
use kinetix_data::items::ItemTypes;

use crate::{
    BossRank, Charm, Creature, CreatureId, Player, Quality, Vocation, World,
    hireling::{DRESSES, Job},
    tasks::{TaskBoard, talisman_power, twice_chance},
};

pub(crate) const BLESSINGS: [&str; 8] = [
    "Twist of Fate",
    "The Wisdom of Solitude",
    "The Spark of the Phoenix",
    "The Fire of the Suns",
    "The Spiritual Shielding",
    "The Embrace of Tibia",
    "Heart of the Mountain",
    "Blood of the Mountain",
];

/// One thing a character has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detail {
    /// A number the window has words for. The second one is what it is out of,
    /// or zero.
    Fact(&'static str, u64, u64),
    Skill {
        /// As in `SaleTraits::skills`.
        number: u8,
        level: u16,
        /// Of the way to the next level, in hundredths of a percent.
        progress: u16,
    },
    Item {
        type_id: u16,
        tier: u8,
        amount: u32,
    },
    /// An outfit, a mount or a familiar.
    Garment {
        name: Arc<str>,
        look: u16,
        addons: u8,
    },
    Blessing {
        name: &'static str,
        amount: u8,
    },
    Imbuement {
        name: Arc<str>,
        icon: u16,
    },
    Charm {
        charm: Charm,
        tier: u8,
        /// All it was paid with.
        cost: u32,
    },
    Beast {
        race: u16,
        name: Arc<str>,
        stage: u8,
        kills: u32,
    },
    Boss {
        race: u16,
        name: Arc<str>,
        rank: BossRank,
        stage: u8,
        kills: u32,
    },
    /// A race whose soul was mastered.
    Animus {
        race: u16,
        name: Arc<str>,
    },
    Gem {
        quality: Quality,
        /// The vessel it is in.
        vessel: Option<u8>,
        /// Each mod and its grade. The third one is a supreme one.
        mods: Vec<(u8, u8)>,
    },
    Weapon {
        type_id: u16,
        level: u8,
        levels: u8,
        experience: u32,
        is_mastered: bool,
        perks: u8,
    },
    Area {
        name: Arc<str>,
        /// How much of it was discovered, in a hundred.
        share: u8,
    },
    Quest {
        name: Arc<str>,
        is_done: bool,
    },
    Title {
        name: &'static str,
        description: &'static str,
    },
    Achievement {
        name: Arc<str>,
        description: Arc<str>,
        grade: u8,
        points: u8,
    },
    /// What its hirelings know and can wear.
    Job(Job),
    Dress(&'static str, u32),
    Hireling {
        name: Arc<str>,
        is_male: bool,
        outfit: Outfit,
    },
}

impl Detail {
    /// What it is looked for by.
    #[must_use]
    pub fn name<'a>(&'a self, types: &'a ItemTypes) -> &'a str {
        match self {
            Self::Fact(name, ..) | Self::Dress(name, _) => name,
            Self::Job(job) => job.key(),
            Self::Skill { .. } | Self::Gem { .. } => "",
            Self::Item { type_id, .. } | Self::Weapon { type_id, .. } => types.name(*type_id),
            Self::Blessing { name, .. } | Self::Title { name, .. } => name,
            Self::Charm { charm, .. } => charm.name(),
            Self::Garment { name, .. }
            | Self::Imbuement { name, .. }
            | Self::Beast { name, .. }
            | Self::Boss { name, .. }
            | Self::Animus { name, .. }
            | Self::Area { name, .. }
            | Self::Quest { name, .. }
            | Self::Achievement { name, .. }
            | Self::Hireling { name, .. } => name,
        }
    }
}

/// What a character on sale has, section by section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dossier([Box<[Detail]>; SaleSection::ALL.len()]);

impl Dossier {
    #[must_use]
    pub fn section(&self, section: SaleSection) -> &[Detail] {
        self.0.get(section as usize).map_or(&[], |all| all)
    }
}

fn small<N: TryInto<u8>>(number: N) -> u8 {
    number.try_into().unwrap_or(u8::MAX)
}

fn long<N: TryInto<u64>>(number: N) -> u64 {
    number.try_into().unwrap_or(u64::MAX)
}

/// How far `done` is, in hundredths of a percent.
fn progress(done: u64, needed: u64) -> u16 {
    const WHOLE: u128 = 10_000;
    let part = u128::from(done) * WHOLE / u128::from(needed.max(1));
    // Who has all of it would be on the next level.
    u16::try_from(part.min(WHOLE - 1)).unwrap_or(0)
}

impl World {
    /// Looks at a character who is not in the world, as it was stored. Nothing
    /// if it plays after all: its items cannot be in two places.
    pub fn appraise(&mut self, mut creature: Creature, items: Vec<StoredItem>) -> Option<Dossier> {
        let player = creature.player_mut()?;
        if self.player_of(player.character).is_some() {
            return None;
        }
        player.tasks = TaskBoard::read(&player.data);
        // Whoever buys it brings its own.
        player.premium_until = u32::MAX;
        let events = std::mem::take(&mut self.events);
        let triggers = std::mem::take(&mut self.triggers);
        let agenda = std::mem::take(&mut self.agenda);
        let id = self.creatures.insert(creature);
        // Rewards that nobody took are not told.
        let chest = ItemPlace::Kept(ItemPlace::REWARDS);
        let items = items.into_iter().filter(|item| item.place != chest);
        self.equip(id, items.collect());
        self.recall_journey(id);
        let dossier = self.describe_all(id);
        if let Some(mut gone) = self.creatures.remove(id) {
            self.discard_belongings(&mut gone);
        }
        self.events = events;
        self.triggers = triggers;
        self.agenda = agenda;
        Some(dossier)
    }

    fn describe_all(&mut self, id: CreatureId) -> Dossier {
        // The only one that notes something.
        let titles = self.titles_of(id).into_iter().filter(|(_, has)| *has);
        let titles: Vec<_> = titles.map(|(title, _)| title).collect();
        let Some(creature) = self.creature(id) else {
            return Dossier::default();
        };
        let Some(player) = creature.player() else {
            return Dossier::default();
        };
        let titles = titles.into_iter().map(|title| Detail::Title {
            name: title.name_for(player.is_male),
            description: title.description,
        });
        let titles: Vec<_> = titles.collect();
        let [items, store] = self.sale_items(id).map(|items| {
            let items = items.into_iter();
            let items = items.map(|(type_id, tier, amount)| Detail::Item {
                type_id,
                tier,
                amount,
            });
            items.collect::<Vec<_>>()
        });
        Dossier(SaleSection::ALL.map(|section| {
            let mut found = match section {
                SaleSection::General => self.facts_of(id, creature, player, titles.len()),
                SaleSection::Items => items.clone(),
                SaleSection::StoreItems => store.clone(),
                SaleSection::Outfits => self.outfits_owned(player),
                SaleSection::Mounts => self.mounts_owned(player),
                SaleSection::Familiars => self.familiars_owned(player),
                SaleSection::Blessings => blessings_of(player),
                SaleSection::Imbuements => self.imbuements_known(player),
                SaleSection::Charms => self.charms_owned(player),
                SaleSection::Bestiary => self.beasts_met(player),
                SaleSection::Animus => self.souls_mastered(player),
                SaleSection::Bosstiary => self.bosses_met(player),
                SaleSection::Gems => gems_of(player),
                SaleSection::Proficiency => self.weapons_learned(id, player),
                SaleSection::Map => self.areas_seen(id),
                SaleSection::Quests => self.quests_begun(id),
                SaleSection::Titles => titles.clone(),
                SaleSection::Achievements => self.achievements_told(id),
                SaleSection::Hirelings => self.servants_of(id, player),
            };
            // Those of others have an order of their own.
            if !matches!(
                section,
                SaleSection::General
                    | SaleSection::Blessings
                    | SaleSection::Gems
                    | SaleSection::Hirelings
            ) {
                let name = |detail: &Detail| detail.name(&self.types).to_lowercase();
                found.sort_by_cached_key(name);
            }
            found.into()
        }))
    }

    fn facts_of(
        &self,
        id: CreatureId,
        creature: &Creature,
        player: &Player,
        titles: usize,
    ) -> Vec<Detail> {
        let vocation = Vocation::get(player.vocation);
        let trained = (1..).zip(player.skills.iter().enumerate());
        let trained = trained.map(|(number, (index, skill))| Detail::Skill {
            number,
            level: skill.level,
            progress: progress(
                skill.tries,
                vocation.tries_for(index, skill.level.saturating_add(1)),
            ),
        });
        let magic = player.magic;
        let magic = Detail::Skill {
            number: 0,
            level: magic.level,
            progress: progress(
                magic.tries,
                vocation.mana_for(magic.level.saturating_add(1)),
            ),
        };
        let hunts = &player.hunts;
        let points = hunts.charm_points(&self.charm_rules);
        let echoes = hunts.charm_echoes(&self.charm_rules);
        let streak = self.reward_wall(id).map_or(0, |wall| wall.streak);
        let (by_level, bonus) = self.wheel_points(id);
        let board = &player.tasks;
        let [damage, leech, loot, twice] = board.upgrades;
        let jobs = Job::ALL.into_iter().filter(|&job| player.has_job(job));
        let bought = player.preys.bought.iter().filter(|&&it| it).count();
        let areas = self.atlas.explorable().count();
        let fact = Detail::Fact;
        let mut all = vec![
            fact("health", creature.max_health().into(), 0),
            fact("mana", player.max_mana.into(), 0),
            fact("capacity", u64::from(player.capacity / 100), 0),
            fact("experience", player.experience, 0),
            fact("gold", self.gold_everywhere(id), 0),
            fact("blessings", player.protections().into(), 7),
            fact("titles", long(titles), 0),
            fact("achievement-points", self.achievement_points(id).into(), 0),
            fact("charm-expansion", hunts.expansion.into(), 0),
            fact("charm-points", points.left.into(), points.earned.into()),
            fact("charm-echoes", echoes.left.into(), echoes.earned.into()),
            fact("boss-points", self.boss_points(id).into(), 0),
            fact("animus", self.animus_count(id).into(), 0),
            fact("areas", long(self.areas_discovered(id)), long(areas)),
            fact("promotion-points", by_level.into(), 0),
            fact("bonus-promotion-points", bonus.into(), 0),
            fact("dust", player.forge.dust.into(), player.forge.limit.into()),
            fact("streak", streak.into(), 0),
            fact("prey-cards", player.preys.cards.into(), 0),
            fact("prey-slots", long(bought), 0),
            fact("hunting-points", player.task_points(), 0),
            fact("weekly-expansion", board.expansion.into(), 0),
            fact("bounty-points", board.bounty_points.into(), 0),
            fact(
                "bounty-rerolls",
                board.rerolls.into(),
                self.reroll_limit(id).into(),
            ),
            // The level, and what it gives in hundredths of a percent.
            fact(
                "talisman-damage",
                damage.into(),
                talisman_power(damage).into(),
            ),
            fact("talisman-leech", leech.into(), talisman_power(leech).into()),
            fact("talisman-loot", loot.into(), talisman_power(loot).into()),
            fact(
                "talisman-bestiary",
                twice.into(),
                u64::from(twice_chance(twice)) * 10,
            ),
            fact("hirelings", long(self.hirelings(id).len()), 0),
            fact("hireling-jobs", long(jobs.count()), 0),
        ];
        all.push(magic);
        all.extend(trained);
        all
    }

    /// Those for the sex it has now: the others come with a change of sex.
    fn outfits_owned(&self, player: &Player) -> Vec<Detail> {
        let outfits = self.wardrobe.outfits.iter();
        let outfits = outfits.filter(|outfit| (outfit.fits == 1) == player.is_male);
        outfits
            .filter_map(|outfit| {
                Some(Detail::Garment {
                    name: (&*outfit.name).into(),
                    look: outfit.look,
                    addons: player.addons(outfit)?,
                })
            })
            .collect()
    }

    fn mounts_owned(&self, player: &Player) -> Vec<Detail> {
        let mounts = self.wardrobe.mounts.iter();
        let mounts = mounts.filter(|mount| player.closet.mounts.contains(&mount.number));
        mounts.map(garment).collect()
    }

    fn familiars_owned(&self, player: &Player) -> Vec<Detail> {
        let familiars = self.wardrobe.familiars.iter();
        let familiars = familiars.filter(|familiar| {
            familiar.fits == player.vocation
                && (familiar.free || player.closet.familiars.contains(&familiar.look))
        });
        familiars.map(garment).collect()
    }

    /// Those that had to be learned.
    fn imbuements_known(&self, player: &Player) -> Vec<Detail> {
        let known = self.imbuements.iter().filter(|imbuement| {
            self.imbuements_need_quests && imbuement.storage != 0 && player.has_earned(imbuement)
        });
        known
            .map(|imbuement| Detail::Imbuement {
                name: (&*imbuement.name).into(),
                icon: imbuement.icon,
            })
            .collect()
    }

    fn charms_owned(&self, player: &Player) -> Vec<Detail> {
        let owned = player.hunts.owned().filter(|(_, own)| own.tier > 0);
        owned
            .map(|(charm, own)| {
                let costs = self.charm_rules.of(charm).costs.into_iter();
                Detail::Charm {
                    charm,
                    tier: own.tier,
                    cost: costs.take(own.tier.into()).sum(),
                }
            })
            .collect()
    }

    fn beasts_met(&self, player: &Player) -> Vec<Detail> {
        let met = player.hunts.tallies.iter().filter(|(_, it)| it.kills > 0);
        met.filter_map(|(&race, tally)| {
            let kind = self.beast(race)?;
            Some(Detail::Beast {
                race,
                name: (&*kind.name).into(),
                stage: kind.beast.as_deref()?.stage(tally.kills),
                kills: tally.kills,
            })
        })
        .collect()
    }

    fn souls_mastered(&self, player: &Player) -> Vec<Detail> {
        let mastered = player.hunts.tallies.iter().filter(|(_, it)| it.mastered);
        mastered
            .filter_map(|(&race, _)| {
                let name = (&*self.beast(race)?.name).into();
                Some(Detail::Animus { race, name })
            })
            .collect()
    }

    fn bosses_met(&self, player: &Player) -> Vec<Detail> {
        let met = player.hunts.tallies.iter().filter(|(_, it)| it.kills > 0);
        met.filter_map(|(&race, tally)| {
            let kind = self.boss(race)?;
            let rank = kind.boss?.rank;
            Some(Detail::Boss {
                race,
                name: (&*kind.name).into(),
                rank,
                stage: rank.stage(tally.kills),
                kills: tally.kills,
            })
        })
        .collect()
    }

    fn weapons_learned(&self, id: CreatureId, player: &Player) -> Vec<Detail> {
        let weapons = player.masteries.weapons.iter();
        weapons
            .filter(|(weapon, mastery)| {
                mastery.experience > 0 && !self.weapon_levels(**weapon).is_empty()
            })
            .map(|(&type_id, mastery)| Detail::Weapon {
                type_id,
                level: small(self.open_levels(id, type_id)),
                levels: small(self.weapon_levels(type_id).len()),
                experience: mastery.experience,
                is_mastered: self.has_mastered(id, type_id),
                perks: small(mastery.picked().count()),
            })
            .collect()
    }

    fn areas_seen(&self, id: CreatureId) -> Vec<Detail> {
        let areas = self.atlas.explorable();
        areas
            .map(|(number, area)| Detail::Area {
                name: (&*area.name).into(),
                share: self.area_share(id, number),
            })
            .filter(|area| !matches!(area, Detail::Area { share: 0, .. }))
            .collect()
    }

    fn quests_begun(&self, id: CreatureId) -> Vec<Detail> {
        let quests = self.quest_log(id).into_iter();
        quests
            .map(|(_, name, is_done)| Detail::Quest {
                name: name.into(),
                is_done,
            })
            .collect()
    }

    fn achievements_told(&self, id: CreatureId) -> Vec<Detail> {
        let own = self.achievements_of(id).into_iter();
        own.map(|(achievement, _)| Detail::Achievement {
            name: (&*achievement.name).into(),
            description: (&*achievement.description).into(),
            grade: achievement.grade,
            points: achievement.points,
        })
        .collect()
    }

    fn servants_of(&self, id: CreatureId, player: &Player) -> Vec<Detail> {
        let hirelings = self.hirelings(id).into_iter().map(|own| Detail::Hireling {
            name: (&*own.hireling.name).into(),
            is_male: own.hireling.is_male,
            outfit: own.hireling.outfit(),
        });
        let jobs = Job::ALL.into_iter().filter(|&job| player.has_job(job));
        let dresses = DRESSES
            .iter()
            .map(|dress| (dress.name, player.dresses(dress)));
        let dresses = dresses.filter(|(_, count)| *count > 0);
        hirelings
            .chain(jobs.map(Detail::Job))
            .chain(dresses.map(|(name, count)| Detail::Dress(name, count)))
            .collect()
    }
}

fn garment(garment: &kinetix_data::wardrobe::Garment) -> Detail {
    Detail::Garment {
        name: (&*garment.name).into(),
        look: garment.look,
        addons: 0,
    }
}

/// All of them, as having none of one tells something too.
fn blessings_of(player: &Player) -> Vec<Detail> {
    let all = BLESSINGS.into_iter().zip(player.blessings);
    all.map(|(name, amount)| Detail::Blessing { name, amount })
        .collect()
}

/// Those in use come first, then the best ones.
fn gems_of(player: &Player) -> Vec<Detail> {
    let wheel = &player.wheel;
    let mut gems: Vec<_> = wheel.gems.iter().collect();
    gems.sort_by_key(|gem| {
        let vessel = gem.vessel.unwrap_or(u8::MAX);
        (vessel, std::cmp::Reverse(gem.quality as u8), gem.number)
    });
    let grade = |place: usize, number: u8| {
        let grades = match place {
            2 => &wheel.supreme_grades[..],
            _ => &wheel.basic_grades[..],
        };
        grades.get(usize::from(number)).copied().unwrap_or(0)
    };
    gems.into_iter()
        .map(|gem| Detail::Gem {
            quality: gem.quality,
            vessel: gem.vessel,
            mods: gem
                .mods
                .iter()
                .take(gem.quality.mods())
                .enumerate()
                .map(|(place, &number)| (number, grade(place, number)))
                .collect(),
        })
        .collect()
}
