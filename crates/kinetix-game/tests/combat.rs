// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! Hunts, grows, dies and comes back on a small hand-made map.
#![allow(clippy::unwrap_used, clippy::field_reassign_with_default)]

use std::sync::Arc;

use kinetix_core::{Data, Direction, Element, Position, Resistances, Spot, StoredItem};
use kinetix_data::{
    items::{Extra, ItemType, ItemTypes, Layer, Role},
    map::BaseMap,
    otbm::{RawItem, RawTile, Town},
    spawns::Spawn,
};
use kinetix_game::{
    Achievement, Act, Affliction, Ailment, Aim, Allegiance, Area, Attack, Beast, Blow, Boss,
    BossRank, Charm, CharmOrder, CharmRule, Creature, CreatureId, CreatureKind, Dose, Drop, Feat,
    GameEvent, Mark, MessageKind, Moment, MonsterKind, OwnCharm, Player, PreyOrder, Refusal, Skill,
    Skull, SpellRules, Strength, Strike, Tactics, Tally, Toll, Trigger, Work, World, slot,
};

const GRASS: u16 = 1;
const WALL: u16 = 2;
const SWORD: u16 = 3;
const CORPSE: u16 = 4;
const COIN: u16 = 5;
const FIRE: u16 = 6;
const FIRE_BOOTS: u16 = 70;
const EMBERS: u16 = 7;
const BOW: u16 = 8;
const ARROW: u16 = 9;
const BACKPACK: u16 = 10;
const BAG: u16 = 2853;
const AMULET_OF_LOSS: u16 = 3057;
/// What the reward chest holds for each boss.
const REWARDS: u16 = 19202;
const CRATE: u16 = 11;
/// Its blows reach who stands beside the target.
const CLAYMORE: u16 = 12;
const QUIVER: u16 = 13;
/// An arrow whose damage is all of ice, and one that reaches an area.
const FROST: u16 = 14;
const BURST: u16 = 15;
const SPEAR: u16 = 16;
const WAND: u16 = 17;
/// Asks for level 50.
const SHIELD: u16 = 18;
/// An arrow that asks for level 50.
const DRILL: u16 = 19;
const POOL: u16 = 2889;
const MALE_CORPSE: u16 = 4240;

const SAFE: u32 = 1;
const SIZE: u16 = 24;
/// The corner where players fight for nothing.
const ARENA: Position = Position::new(123, 123, 7);
const PVP: u32 = 1 << 4;

const ITEMS: &str = r#"<items>
<item id="3" name="sword"><attribute key="weaponType" value="sword"/><attribute key="attack" value="50"/></item>
<item id="4" name="dead rat"><attribute key="decayTo" value="0"/><attribute key="duration" value="11"/></item>
<item id="5" name="gold coin" plural="gold coins"/>
<item id="6" name="fire field"><attribute key="type" value="magicfield"/><attribute key="decayTo" value="7"/><attribute key="duration" value="20"/>
  <attribute key="field" value="fire"><attribute key="damage" value="20"/><attribute key="ticks" value="2000"/><attribute key="count" value="3"/></attribute></item>
<item id="7" name="embers"/>
<item id="70" name="firewalker boots"><attribute key="primarytype" value="boots"/><attribute key="fieldabsorbpercentfire" value="90"/></item>
<item id="8" name="bow"><attribute key="weaponType" value="distance"/><attribute key="ammoType" value="arrow"/><attribute key="range" value="6"/></item>
<item id="9" name="arrow"><attribute key="weaponType" value="ammunition"/><attribute key="ammoType" value="arrow"/><attribute key="attack" value="25"/><attribute key="shootType" value="arrow"/><attribute key="maxhitchance" value="90"/></item>
<item id="12" name="claymore"><attribute key="weaponType" value="sword"/><attribute key="attack" value="50"/><attribute key="cleavepercent" value="50"/></item>
<item id="13" name="quiver"><attribute key="primarytype" value="quivers"/><attribute key="containersize" value="6"/></item>
<item id="14" name="frost arrow"><attribute key="weaponType" value="ammunition"/><attribute key="ammoType" value="arrow"/><attribute key="elementice" value="25"/><attribute key="shootType" value="arrow"/><attribute key="maxhitchance" value="100"/></item>
<item id="15" name="burst arrow"><attribute key="weaponType" value="ammunition"/><attribute key="ammoType" value="arrow"/><attribute key="attack" value="25"/><attribute key="shootType" value="arrow"/><attribute key="maxhitchance" value="100"/></item>
<item id="16" name="spear"><attribute key="weaponType" value="distance"/><attribute key="attack" value="25"/><attribute key="range" value="4"/><attribute key="shootType" value="spear"/><attribute key="breakChance" value="0"/></item>
<item id="17" name="wand"><attribute key="weaponType" value="wand"/><attribute key="wandType" value="fire"/><attribute key="fromDamage" value="8"/><attribute key="toDamage" value="18"/><attribute key="mana" value="2"/><attribute key="range" value="4"/><attribute key="shootType" value="fire"/></item>
<item id="19" name="drill arrow"><attribute key="weaponType" value="ammunition"/><attribute key="ammoType" value="arrow"/><attribute key="attack" value="25"/><attribute key="shootType" value="arrow"/><attribute key="level" value="50"/></item>
<item id="18" name="shield"><attribute key="weaponType" value="shield"/><attribute key="defense" value="30"/><attribute key="level" value="50"/></item>
</items>"#;

fn types() -> ItemTypes {
    let plain = ItemType {
        takeable: true,
        ..ItemType::default()
    };
    let holder = ItemType {
        extra: Extra::Container,
        capacity: 10,
        ..plain
    };
    let pile = ItemType {
        extra: Extra::Count,
        ..plain
    };
    let mut types = ItemTypes::default();
    for (id, item) in [
        (
            GRASS,
            ItemType {
                layer: Layer::Ground,
                ground_speed: 150,
                ..ItemType::default()
            },
        ),
        (
            WALL,
            ItemType {
                blocks: true,
                blocks_sight: true,
                fixed: true,
                layer: Layer::Bottom,
                ..ItemType::default()
            },
        ),
        (SWORD, plain),
        (FIRE_BOOTS, plain),
        (CLAYMORE, plain),
        (
            CORPSE,
            ItemType {
                role: Role::Corpse,
                ..holder
            },
        ),
        (
            MALE_CORPSE,
            ItemType {
                role: Role::Corpse,
                ..holder
            },
        ),
        (BACKPACK, holder),
        (BAG, holder),
        (AMULET_OF_LOSS, plain),
        (
            REWARDS,
            // As in the files: nobody can carry it.
            ItemType {
                takeable: false,
                fixed: true,
                ..holder
            },
        ),
        (COIN, pile),
        (
            FIRE,
            ItemType {
                avoided: true,
                fixed: true,
                role: Role::Field,
                ..ItemType::default()
            },
        ),
        (EMBERS, plain),
        (BOW, plain),
        (ARROW, pile),
        (DRILL, pile),
        (FROST, pile),
        (BURST, pile),
        (SPEAR, pile),
        (WAND, plain),
        (SHIELD, plain),
        (QUIVER, holder),
        (
            CRATE,
            ItemType {
                blocks: true,
                ..plain
            },
        ),
        (POOL, plain),
    ] {
        types.insert(id, item);
    }
    types.apply_xml(ITEMS.as_bytes()).unwrap();
    types
}

fn at(x: u16, y: u16) -> Position {
    Position::new(100 + x, 100 + y, 7)
}

/// A meadow with a protection zone in its first column and walls where asked.
fn world(walls: &[Position]) -> World {
    let types = types();
    let mut tiles: Vec<_> = (0..SIZE * SIZE)
        .map(|n| {
            let position = at(n % SIZE, n / SIZE);
            let mut items = vec![GRASS];
            if walls.contains(&position) {
                items.push(WALL);
            }
            RawTile {
                position,
                flags: match position {
                    ARENA => PVP,
                    _ if n % SIZE == 0 => SAFE,
                    _ => 0,
                },
                items: items
                    .into_iter()
                    .map(|type_id| RawItem {
                        type_id,
                        details: None,
                    })
                    .collect(),
                ..RawTile::default()
            }
        })
        .collect();
    tiles.shrink_to_fit();
    let mut map = BaseMap::from_tiles(&tiles, &types).unwrap();
    map.towns.push(Town {
        id: 1,
        name: "Meadow".into(),
        temple: at(0, 0),
    });
    let mut world = World::new(map, types);
    world.choose_luck(1);
    world.set_epoch(1_000_000_000);
    world
}

fn knight(name: &str, character: u32, level: u32, position: Position) -> Creature {
    let vocation = kinetix_game::Vocation::get(4);
    let mut creature = Creature::new(name, position, vocation.max_health(level));
    creature.speed = 200;
    let experience = kinetix_game::experience_for_level(level);
    let mut player = Player::default();
    player.character = character;
    player.level = level;
    player.experience = experience;
    player.vocation = 4;
    player.max_mana = vocation.max_mana(level);
    player.mana = player.max_mana;
    player.town = 1;
    player.is_male = true;
    player.stamina_minutes = 2000;
    player.skills = [Skill {
        level: 60,
        tries: 0,
    }; 7];
    creature.kind = CreatureKind::Player(Box::new(player));
    creature
}

fn item(type_id: u16, slot: u8, count: u16) -> StoredItem {
    StoredItem {
        id: u64::from(type_id) * 100 + u64::from(slot),
        place: kinetix_core::ItemPlace::Body(slot),
        type_id,
        count,
        attributes: Default::default(),
    }
}

fn bite(amount: (u32, u32)) -> Attack {
    Attack {
        every_ms: 1000,
        chance: 100,
        range: 0,
        act: Act::Melee(Strike {
            blow: Blow {
                amount: Some(amount),
                ..Blow::default()
            },
            ..Strike::default()
        }),
    }
}

fn rat() -> MonsterKind {
    MonsterKind {
        name: "Rat".into(),
        description: "a rat".into(),
        max_health: 60,
        experience: 20_000,
        speed: 200,
        corpse: CORPSE,
        loot: vec![Drop {
            type_id: COIN,
            chance: Drop::ALWAYS,
            count: (150, 150),
            inside: Vec::new(),
            action_id: 0,
            text: None,
            unique: false,
        }],
        attacks: vec![bite((5, 10))],
        ..MonsterKind::default()
    }
}

/// Lets time pass, burying the dead as the scripts would. Returns everything
/// that was told.
fn live(world: &mut World, seconds: u64) -> Vec<GameEvent> {
    let end = world.now() + seconds * 1000;
    let mut events = Vec::new();
    loop {
        while let Some(trigger) = world.take_trigger() {
            if let Trigger::Death { id, .. } = trigger {
                world.bury(id);
            }
        }
        events.extend(world.take_events());
        match world.next_due_at().filter(|&when| when <= end) {
            Some(when) => assert!(world.take_due(when)),
            None => {
                world.set_time(end);
                return events;
            }
        }
    }
}

fn told(events: &[GameEvent], kind: MessageKind) -> Vec<&str> {
    let texts = events.iter().filter_map(|event| match event {
        GameEvent::Told { kind: k, text, .. } if *k == kind => Some(&**text),
        _ => None,
    });
    texts.collect()
}

fn type_ids(world: &World, position: Position) -> Vec<u16> {
    let stack = world.stack(position).into_iter().flatten();
    stack.map(|item| item.type_id()).collect()
}

fn hurt(amount: u32) -> Strike {
    Strike {
        blow: Blow {
            amount: Some((amount, amount)),
            ..Blow::default()
        },
        ..Strike::default()
    }
}

#[test]
fn only_two_blows_are_blocked_in_a_round_and_spells_take_no_block() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    live(&mut world, 3);
    let health = |world: &World| world.creature(hero).unwrap().health();
    let mut hit = |defended| {
        let mut strike = hurt(1);
        strike.blow.defended = defended;
        let before = health(&world);
        world.strike(None, Aim::Creature(hero), &strike);
        before - health(&world)
    };
    let spells = [false; 3].map(&mut hit);
    let blows = [true; 3].map(&mut hit);
    assert_eq!((spells, blows), ([1; 3], [0, 0, 1]));
}

#[test]
fn bare_hands_attack_and_defend_as_the_client_tells() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 800, at(5, 5)));
    // The level gives 150; the rest is 7 x 64 / 28 and 20% more.
    assert_eq!(world.weapon_damage(hero), (150, 150 + 2 * 19));
    assert_eq!(world.attack_value(hero), 169);
    assert_eq!(world.defense(hero), 7 * 70 / 40);
    // What is told of each number adds up to it.
    let (held, skill, whole) = world.held_defense(hero);
    assert_eq!((held, skill), (7.0, kinetix_data::gear::FightSkill::Fist));
    assert!((whole - 12.25).abs() < 1e-9);
    let parts = world.mitigation_parts(hero);
    let told = (parts.defense + parts.skill) * parts.gear * parts.wheel;
    assert!(parts.skill > 0.0 && (world.mitigation(hero) - told).abs() <= 0.01);
}

#[test]
fn hunting_gives_experience_and_loot_and_the_monster_comes_back() {
    let mut world = world(&[]);
    world.define_monster(rat());
    let spawn = |name: &str| Spawn {
        name: name.into(),
        position: at(10, 10),
        seconds: 30,
        others: Vec::new(),
    };
    let (born, unknown) = world.populate(&[spawn("Rat"), spawn("Unicorn")]);
    assert_eq!((born, unknown.len()), (1, 1));
    assert_eq!(world.next_due_at(), None, "nobody is there to wake it");

    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 10)));
    world.equip(hero, vec![item(SWORD, slot::LEFT_HAND, 1)]);
    let prey = world.creatures_at(at(10, 10)).next().unwrap();
    world.set_tactics(
        hero,
        Tactics {
            chases: true,
            ..Tactics::default()
        },
    );
    world.attack(hero, Some(prey));
    let events = live(&mut world, 25);

    assert!(world.creature(prey).is_none(), "the rat is dead");
    let player = world.creature(hero).unwrap().player().unwrap();
    assert!(player.level > 20 && player.skills[2].tries > 0);
    assert_eq!(player.stamina_minutes, 1999);
    let levels = told(&events, MessageKind::Event);
    assert!(levels[0].starts_with("You advanced from Level 20 to Level"));
    assert_eq!(
        told(&events, MessageKind::Loot),
        ["Loot of a rat: {5|150 gold coins}."]
    );
    assert_eq!(world.creature(hero).unwrap().target(), None);
    // Nobody waits for it in the place where it is born.
    world.teleport(hero, at(23, 23)).unwrap();
    live(&mut world, 40);
    assert_eq!(world.creatures_at(at(10, 10)).count(), 1);
}

#[test]
fn monsters_return_as_fast_as_the_owner_says_but_bosses_do_not() {
    let returns = |rate: f64, is_boss: bool| {
        let mut world = world(&[]);
        world.rules.rate_spawn = rate;
        let mut kind = rat();
        if is_boss {
            kind.boss = Some(kinetix_game::Boss::default());
        }
        world.define_monster(kind);
        world.populate(&[Spawn {
            name: "Rat".into(),
            position: at(10, 10),
            seconds: 40,
            others: Vec::new(),
        }]);
        let prey = world.creatures_at(at(10, 10)).next().unwrap();
        world.strike(None, Aim::Creature(prey), &hurt(5_000));
        live(&mut world, 1);
        let start = world.now();
        while world.creatures_at(at(10, 10)).next().is_none() {
            live(&mut world, 1);
        }
        (world.now() - start) / 1_000
    };
    let near = |seconds: u64, expected: u64| seconds.abs_diff(expected) <= 2;
    for (rate, is_boss, expected) in [
        (1.0, false, 40),
        (2.0, false, 20),
        (0.5, false, 80),
        (2.0, true, 40),
    ] {
        let seconds = returns(rate, is_boss);
        assert!(near(seconds, expected), "{rate}, {is_boss}: {seconds}");
    }
}

#[test]
fn a_place_gives_someone_else_now_and_then() {
    let mut world = world(&[]);
    let mut wolf = rat();
    (wolf.name, wolf.key) = ("Wolf".into(), "".into());
    world.define_monster(rat());
    world.define_monster(wolf);
    let spawn = |name: &str| Spawn {
        name: "Rat".into(),
        position: at(5, 10),
        seconds: 1,
        others: vec![(name.into(), 4_000)],
    };
    let (born, unknown) = world.populate(&[spawn("Wolf"), spawn("Unicorn")]);
    assert_eq!((born, unknown.len()), (2, 1), "who does not exist is told");
    for unknown in world.creatures_named("Rat").into_iter().skip(1) {
        world.remove_creature(unknown);
    }

    let mut wolves = 0;
    for _ in 0..200 {
        let id = world.creatures_at(at(5, 10)).next().expect("someone");
        wolves += u32::from(&*world.creature(id).unwrap().name == "Wolf");
        world.remove_creature(id);
        live(&mut world, 2);
    }
    assert!((50..110).contains(&wolves), "{wolves} of 200");
}

#[test]
fn places_change_who_is_born_there() {
    let mut world = world(&[]);
    let mut wolf = rat();
    (wolf.name, wolf.key) = ("Wolf".into(), "".into());
    world.define_monster(rat());
    world.define_monster(wolf);
    let spawns = [5, 10, 15].map(|x| Spawn {
        name: "Rat".into(),
        position: at(x, 10),
        seconds: 30,
        others: Vec::new(),
    });
    world.populate(&spawns);
    let region = world.add_region();
    let marked = world.region_mut(region).unwrap();
    marked.mark(at(4, 9), at(11, 11), true);
    let there = |world: &World, name: &str| world.creatures_named(name).len();

    let births = world.births_in(region);
    let names: Vec<_> = births.iter().map(|(_, name)| &**name).collect();
    assert_eq!(names, ["rat", "rat"], "the third is outside");
    let (first, second) = (births[0].0, births[1].0);
    let changes = [
        (first, Some("wolf".into())),
        (second, None),
        (99, Some("wolf".into())),
        (first, Some("unicorn".into())),
    ];
    assert_eq!(world.change_births(&changes), 2);
    assert_eq!((there(&world, "Rat"), there(&world, "Wolf")), (1, 1));
    assert_eq!(&*world.births_in(region)[1].1, "");

    // The place keeps the change once the wolf dies, and the other stays empty.
    let hero = world.add_creature(knight("Hero", 1, 20, at(15, 3)));
    let wolf = world.creatures_at(at(5, 10)).next().unwrap();
    world.strike(Some(hero), Aim::Creature(wolf), &hurt(500));
    live(&mut world, 1);
    assert_eq!(there(&world, "Wolf"), 0);
    // Nobody is left for the others to chase.
    world.remove_creature(hero);
    live(&mut world, 70);
    assert_eq!((there(&world, "Rat"), there(&world, "Wolf")), (1, 1));

    // Back to what the map has: one of each place, never two.
    let rat_again = [first, second].map(|number| (number, Some("rat".into())));
    assert_eq!(world.change_births(&rat_again), 2);
    live(&mut world, 70);
    assert_eq!((there(&world, "Rat"), there(&world, "Wolf")), (3, 0));
}

#[test]
fn events_change_what_everyone_gets() {
    use kinetix_game::Festivity;
    let mut world = world(&[]);
    let mut rat = rat();
    // Only an event makes it certain.
    rat.loot.truncate(1);
    rat.loot[0].chance = 50_000;
    rat.loot[0].count = (1, 1);
    let mut boss = rat.clone();
    (boss.name, boss.key) = ("Rat King".into(), "".into());
    boss.boss = Some(kinetix_game::Boss {
        race: 77,
        rank: kinetix_game::BossRank::Bane,
    });
    world.define_monster(rat);
    world.define_monster(boss);
    let spawn = |name: &str, x| Spawn {
        name: name.into(),
        position: at(x, 10),
        seconds: 60,
        others: Vec::new(),
    };
    world.populate(&[spawn("Rat", 5), spawn("Rat King", 15)]);
    world.celebrate(Festivity {
        skill: 200,
        loot: 200,
        births: 200,
        double_bosstiary: true,
        ..Festivity::default()
    });
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    world.train(hero, 2, 10);
    let player = world.creature(hero).unwrap().player().unwrap();
    assert_eq!(player.skills[2].tries, 20);
    world.take_events();
    for x in [5, 15] {
        let prey = world.creatures_at(at(x, 10)).next().unwrap();
        world.strike(Some(hero), Aim::Creature(prey), &hurt(500));
    }
    assert_eq!(world.hunts(hero).unwrap().kills(77), 2);
    // Nobody sees them come back.
    world.teleport(hero, at(23, 23)).unwrap();
    let events = live(&mut world, 35);
    let loot = told(&events, MessageKind::Loot);
    assert!(
        loot.len() == 2 && loot.iter().all(|it| it.ends_with("|gold coin}.")),
        "{loot:?}"
    );
    let count = |world: &World| [5, 15].map(|x| world.creatures_at(at(x, 10)).count());
    assert_eq!(count(&world), [1, 0], "bosses take as long as always");
    live(&mut world, 30);
    assert_eq!(count(&world), [1, 1]);
}

#[test]
fn the_creature_of_the_day_leaves_its_loot_twice() {
    use kinetix_game::Beast;
    for (experience, coins) in [(20_000, "2 gold coins"), (0, "gold coin")] {
        let mut world = world(&[]);
        let mut rat = rat();
        rat.loot[0].count = (1, 1);
        rat.experience = experience;
        rat.beast = Some(Box::new(Beast {
            race: 21,
            ..Beast::default()
        }));
        world.define_monster(rat);
        world.set_epoch(1_000_000_000);
        world.choose_boosted();
        assert_eq!(world.boosted().beast == 21, experience > 0);
        let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
        let prey = world.create_monster("Rat", at(6, 5), None, true).unwrap();
        world.take_events();
        world.strike(Some(hero), Aim::Creature(prey), &hurt(500));
        let events = live(&mut world, 1);
        let loot = told(&events, MessageKind::Loot);
        let is_told = loot[0].contains("(boosted loot)");
        assert!(loot[0].contains(coins) || is_told, "{loot:?}");
        assert_eq!(is_told, experience > 0, "{loot:?}");
    }
}

/// A world whose only creature of the bestiary is a rat worth a lot.
fn world_of_the_day(races: &[u16]) -> World {
    let mut world = world(&[]);
    for &race in races {
        let mut rat = rat();
        rat.key = format!("rat {race}").into();
        rat.experience = 1_000;
        rat.beast = Some(Box::new(kinetix_game::Beast {
            race,
            ..kinetix_game::Beast::default()
        }));
        world.define_monster(rat);
    }
    world.set_epoch(1_000_000_000);
    world
}

#[test]
fn bonuses_of_experience_are_added_and_the_tired_learn_nothing() {
    let learned = |stamina: u16, party: Option<u16>, boost: u32| {
        let mut world = world_of_the_day(&[21]);
        let hero = world.add_creature(knight("Hero", 1, 200, at(5, 5)));
        let player = world.creature_mut(hero).unwrap().player_mut().unwrap();
        player.stamina_minutes = stamina;
        player.premium_until = u32::MAX;
        for (name, number) in [("percent", boost), ("seconds", 3_600)] {
            let name = format!("store-xp-boost.{name}");
            player.data.set(&name, Some(Data::Whole(number.into())));
        }
        let before = player.experience;
        if let Some(percent) = party {
            world.grant_bounty(kinetix_game::Bounty {
                name: "a party".into(),
                percent,
                premium: false,
                races: Box::new([]),
            });
        }
        let prey = world
            .create_monster("rat 21", at(6, 5), None, true)
            .unwrap();
        world.strike(Some(hero), Aim::Creature(prey), &hurt(5_000));
        live(&mut world, 1);
        let player = world.creature(hero).unwrap().player().unwrap();
        player.experience - before
    };
    assert_eq!(learned(2_000, None, 0), 1_000);
    // The example of the manual: 100% and 50% make 150%.
    assert_eq!(learned(2_000, Some(200), 50), 2_500);
    assert_eq!(learned(40 * 60, Some(200), 50), 3_750);
    // The boost waits while there is little stamina.
    assert_eq!(learned(14 * 60, None, 50), 500);
    assert_eq!(learned(1, None, 0), 500);
    assert_eq!(learned(0, None, 0), 0);
}

#[test]
fn the_creature_of_the_day_waits_a_month_for_the_next_one() {
    let races: Vec<u16> = (1..=40).collect();
    let mut world = world_of_the_day(&races);
    let mut seen = Vec::new();
    for day in 0..60_u64 {
        world.set_time(day * 24 * 3_600_000);
        world.choose_boosted();
        let today = world.boosted().beast;
        // Starting again on the same day changes nothing.
        world.choose_boosted();
        assert_eq!(world.boosted().beast, today);
        assert!(
            !seen.iter().rev().take(30).any(|&it| it == today),
            "{seen:?}"
        );
        seen.push(today);
    }
    // Where there is only one it is always that one.
    let mut world = world_of_the_day(&[21]);
    for day in 0..3 {
        world.set_time(day * 24 * 3_600_000);
        world.choose_boosted();
        assert_eq!(world.boosted().beast, 21);
    }
}

#[test]
fn the_creature_of_the_day_returns_twice_as_fast() {
    for (is_todays, seconds) in [(false, 30), (true, 15)] {
        let mut world = world_of_the_day(&[21]);
        world.populate(&[Spawn {
            name: "rat 21".into(),
            position: at(10, 10),
            seconds: 30,
            others: Vec::new(),
        }]);
        if is_todays {
            world.choose_boosted();
        }
        let hero = world.add_creature(knight("Hero", 1, 200, at(9, 10)));
        let prey = world.creatures_at(at(10, 10)).next().unwrap();
        world.strike(Some(hero), Aim::Creature(prey), &hurt(5_000));
        world.teleport(hero, at(23, 23)).unwrap();
        live(&mut world, seconds - 2);
        assert_eq!(world.creatures_at(at(10, 10)).count(), 0);
        live(&mut world, 8);
        assert_eq!(world.creatures_at(at(10, 10)).count(), 1, "{seconds}");
    }
}

#[test]
fn stances_change_dodges_and_healing() {
    use kinetix_game::Poise;
    let mut world = world(&[]);
    world.choose_luck(3);
    let [druid, friend, other] = [(1, 5), (2, 6), (3, 7)].map(|(number, x)| {
        let hero = knight(&format!("Hero {number}"), number, 20, at(x, 5));
        world.add_creature(hero)
    });
    for guest in [friend, other] {
        world.invite(druid, guest);
        world.join_party(guest, druid);
    }
    let heal = |spell| Strike {
        blow: Blow {
            amount: Some((100, 100)),
            heals: true,
            aggressive: false,
            spell,
            ..Blow::default()
        },
        ..Strike::default()
    };
    let gained = |world: &mut World, target, spell| {
        for id in [druid, friend, other] {
            world.set_health(id, 10);
        }
        world.strike(Some(druid), Aim::Creature(target), &heal(spell));
        [druid, friend, other].map(|id| world.creature(id).unwrap().health() - 10)
    };
    assert_eq!(gained(&mut world, friend, 84), [0, 100, 0]);
    world.set_poise(druid, Poise::SHARES, true);
    assert_eq!(gained(&mut world, friend, 84), [0, 100, 30]);
    assert_eq!(gained(&mut world, druid, 84), [110, 0, 0]);
    assert_eq!(gained(&mut world, druid, 0), [100, 0, 0]);
    // The other has to be within the game window: less far down than aside.
    for (x, y, part) in [(5, 10, 30), (5, 11, 0), (12, 5, 30), (13, 5, 0)] {
        world.teleport(other, at(x, y)).unwrap();
        assert_eq!(world.creature(other).unwrap().position(), at(x, y));
        assert_eq!(gained(&mut world, friend, 84), [0, 100, part], "{x} {y}");
    }
    world.teleport(other, at(7, 5)).unwrap();
    world.set_poise(druid, Poise::SHARES, false);
    assert_eq!(gained(&mut world, druid, 84), [100, 0, 0]);

    // About one in eight attacks from afar, and none from beside.
    world.set_poise(druid, Poise::DODGES, true);
    world.define_monster(rat());
    for (place, dodged) in [(at(5, 9), 70..=170), (at(5, 6), 0..=0)] {
        let rat = world.create_monster("Rat", place, None, true).unwrap();
        world.take_events();
        for _ in 0..1_000 {
            world.set_health(druid, 100);
            world.strike(Some(rat), Aim::Creature(druid), &hurt(1));
        }
        let events = world.take_events();
        let told = told(&events, MessageKind::Attention);
        assert!(dodged.contains(&told.len()), "{} from {place}", told.len());
        world.remove_creature(rat);
    }

    // What an aura does to a monster ends ten seconds after the last hit.
    world.set_poise(druid, Poise::SAPS, true);
    let rat = world.create_monster("Rat", at(5, 9), None, true).unwrap();
    world.strike(Some(druid), Aim::Creature(rat), &hurt(1));
    let weak = |world: &World| world.creature(rat).unwrap().conditions().len();
    assert_eq!(weak(&world), 1);
    live(&mut world, 9);
    assert_eq!(weak(&world), 1);
    live(&mut world, 2);
    assert_eq!(weak(&world), 0);
}

#[test]
fn a_corpse_belongs_to_who_earned_it_and_rots() {
    let mut world = world(&[]);
    world.define_monster(rat());
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let other = world.add_creature(knight("Other", 2, 20, at(7, 5)));
    let rat = world.create_monster("rat", at(6, 5), None, true).unwrap();
    world.take_trigger();
    world.strike(Some(hero), Aim::Creature(rat), &hurt(500));
    live(&mut world, 1);
    let open = |world: &mut World, id| {
        use kinetix_core::Spot;
        let order = kinetix_game::UseOrder {
            spot: Spot::Tile(at(6, 5)),
            stack: 1,
            type_id: CORPSE,
            on: kinetix_game::UseOn::Itself { window: 0 },
        };
        world.use_by_default(id, order);
        world.window(id, 0).is_some()
    };
    assert!(type_ids(&world, at(6, 5)).contains(&CORPSE));
    // It is only marked for who may open it.
    let marked = |world: &World, id| {
        let looks: Vec<_> = world.stack(at(6, 5)).unwrap().map(|it| it.look()).collect();
        let inside = looks.iter().filter_map(|look| look.inside);
        inside
            .map(|it| world.marks_seen(id, it))
            .any(|it| it.has_loot)
    };
    assert!(marked(&world, hero) && !marked(&world, other));
    assert!(!open(&mut world, other));
    assert!(open(&mut world, hero));
    // For ten seconds nobody moves it, not even its owner.
    let push = |world: &mut World, id| {
        let order = kinetix_game::MoveOrder {
            from: kinetix_core::Spot::Tile(at(6, 5)),
            stack: 1,
            type_id: CORPSE,
            to: kinetix_core::Spot::Tile(at(6, 6)),
            count: 1,
        };
        let now = world.now();
        world.move_item(id, order, now);
        type_ids(world, at(6, 6)).contains(&CORPSE)
    };
    assert!(!push(&mut world, other));
    assert!(!push(&mut world, hero));
    // Then it is of anyone, who is told so.
    let events = live(&mut world, 9);
    assert!(marked(&world, other));
    assert!(events.iter().any(|event| matches!(
        event,
        GameEvent::GroundChanged { position, change: kinetix_game::Change::Changed(..), .. }
            if *position == at(6, 5)
    )));
    live(&mut world, 2);
    assert!(!type_ids(&world, at(6, 5)).contains(&CORPSE));
    assert_eq!(world.window(hero, 0), None);
}

#[test]
fn monsters_wake_chase_around_walls_and_kill() {
    let walls: Vec<_> = (5..15).map(|y| at(12, y)).collect();
    let mut world = world(&walls);
    world.define_monster(MonsterKind {
        attacks: vec![bite((400, 400))],
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 30, at(8, 10)));
    world.equip(hero, vec![item(BACKPACK, 3, 1)]);
    let rat = world.create_monster("Rat", at(14, 10), None, true).unwrap();
    let experience = world.creature(hero).unwrap().player().unwrap().experience;

    let mut events = Vec::new();
    for _ in 0..40 {
        events.extend(live(&mut world, 1));
        if world.creature(hero).unwrap().health() == 0 {
            break;
        }
    }
    assert_eq!(world.creature(hero).unwrap().health(), 0);
    assert!(events.contains(&GameEvent::Died { id: hero }));
    let messages = told(&events, MessageKind::Event);
    assert_eq!(messages[0], "You are dead.");
    // The backpack always falls without a blessing.
    assert_eq!(world.worn(hero, 3).map(|look| look.type_id), Some(BAG));
    assert!(type_ids(&world, at(8, 10)).contains(&MALE_CORPSE));

    assert_eq!(world.take_fallen(), [hero]);
    let creature = world.creature(hero).unwrap();
    assert_eq!(creature.health(), creature.max_health());
    assert!(creature.player().unwrap().experience < experience);
    assert_eq!(world.return_place(hero), Some(at(0, 0)));
    world.remove_creature(hero);
    live(&mut world, 15);
    assert_eq!(world.next_due_at(), None, "alone, the rat sleeps");
    assert!(world.creature(rat).is_some());
}

/// A world where one rat was born at a place, with a hero beside it.
fn lair(walls: &[Position], home: Position, hero: Position) -> (World, CreatureId, CreatureId) {
    let mut world = world(walls);
    world.define_monster(MonsterKind {
        attacks: Vec::new(),
        ..rat()
    });
    let spawn = Spawn {
        name: "Rat".into(),
        position: home,
        seconds: 60,
        others: Vec::new(),
    };
    assert_eq!(world.populate(&[spawn]).0, 1);
    let hero = world.add_creature(knight("Hero", 1, 30, hero));
    let mut around = world.creatures_around(home, 0, 7..=7);
    let rat = around.next().unwrap();
    drop(around);
    (world, hero, rat)
}

/// Where a creature is each time something happens, for some seconds.
fn trail(world: &mut World, id: CreatureId, seconds: u64) -> Vec<Position> {
    let end = world.now() + seconds * 1000;
    let mut trail = vec![world.creature(id).unwrap().position()];
    while let Some(when) = world.next_due_at().filter(|&when| when <= end) {
        world.take_due(when);
        world.take_events();
        let here = world.creature(id).unwrap().position();
        if trail.last() != Some(&here) {
            trail.push(here);
        }
    }
    world.set_time(end);
    trail
}

fn is_walked(trail: &[Position]) -> bool {
    let steps = trail.iter().zip(trail.iter().skip(1));
    steps
        .map(|(one, next)| (one.x.abs_diff(next.x), one.y.abs_diff(next.y)))
        .all(|(x, y)| x <= 1 && y <= 1)
}

/// Leads whoever follows along some places.
fn lead(world: &mut World, hero: CreatureId, places: &[Position]) {
    for &place in places {
        let path = world.way_of(hero, place, 0, 0, false).unwrap();
        let now = world.now();
        world.follow_path(hero, path, now);
        live(world, 6);
        assert_eq!(world.creature(hero).unwrap().position(), place);
    }
}

#[test]
fn a_lured_monster_walks_home_the_way_it_came() {
    // The way goes around a long wall, far more than a path looks ahead.
    let walls: Vec<_> = (0..22).map(|y| at(12, y)).collect();
    let home = at(3, 2);
    let (mut world, hero, rat) = lair(&walls, home, at(5, 2));
    let places = [at(5, 12), at(8, 22), at(16, 22), at(20, 14), at(20, 4)];
    lead(&mut world, hero, &places);
    let lured = world.creature(rat).unwrap().position();
    assert!(lured.x > 112 && lured.y < 112, "it followed to {lured:?}");

    world.remove_creature(hero);
    let trail = trail(&mut world, rat, 120);
    assert!(is_walked(&trail), "{trail:?}");
    assert_eq!(trail.last(), Some(&home));
    assert_eq!(world.next_due_at(), None, "at home, it sleeps");
}

/// A monster far from a hero and already on its way to it.
fn hunt(rat: Position, hero: Position) -> (World, CreatureId, CreatureId) {
    let (mut world, hero, rat) = lair(&[], rat, hero);
    let start = world.creature(rat).unwrap().position();
    while world.creature(rat).unwrap().position() == start {
        let when = world.next_due_at().filter(|&when| when < 3000).unwrap();
        world.take_due(when);
    }
    (world, hero, rat)
}

#[test]
fn a_monster_turns_at_once_to_where_its_target_went() {
    let (mut world, hero, rat) = hunt(at(12, 10), at(20, 10));
    let turned = world.creature(rat).unwrap().position();
    // To the other side of it, while it is in the middle of a step.
    world.teleport(hero, at(5, 10)).unwrap();
    let trail = trail(&mut world, rat, 5);
    assert!(
        trail.iter().all(|place| place.x <= turned.x),
        "it went on to where the hero was: {trail:?}"
    );
    assert_eq!(trail.last(), Some(&at(6, 10)));
}

#[test]
fn a_monster_does_not_stop_while_its_target_runs() {
    let (mut world, hero, rat) = hunt(at(3, 3), at(12, 3));
    let path = world.way_of(hero, at(12, 21), 0, 0, false);
    assert!(path.is_none(), "too far for a single path");
    let now = world.now();
    let path = std::iter::repeat_n(Direction::South, 18);
    world.follow_path(hero, path, now);

    let mut here = world.creature(rat).unwrap().position();
    let (mut moved_at, mut longest) = (now, 0);
    while let Some(when) = world.next_due_at().filter(|&when| when <= now + 20_000) {
        world.take_due(when);
        let (rat, hero) = (world.creature(rat).unwrap(), world.creature(hero).unwrap());
        if rat.position() != here {
            here = rat.position();
            longest = longest.max(when - moved_at);
            moved_at = when;
        }
        let (hero, rat) = (hero.position(), rat.position());
        if hero == at(12, 21) && hero.x.abs_diff(rat.x) <= 1 && hero.y.abs_diff(rat.y) <= 1 {
            // One straight step of a rat on grass, and no wait in between.
            let step = kinetix_game::step_duration(200, 150);
            assert_eq!(longest, step, "it stood still on the way");
            return;
        }
    }
    panic!("it never got there: {here:?}");
}

#[test]
fn a_monster_that_loses_its_target_goes_home_in_front_of_players() {
    let home = at(20, 10);
    let (mut world, hero, rat) = lair(&[], home, at(18, 10));
    lead(&mut world, hero, &[at(10, 10), at(4, 10)]);
    assert!(world.creature(rat).unwrap().position().x < 107);

    // Nobody it could attack any more, but the player still sees it.
    let watcher = world.add_creature(knight("Watcher", 2, 30, at(0, 10)));
    world.remove_creature(hero);
    let trail = trail(&mut world, rat, 20);
    assert!(is_walked(&trail), "{trail:?}");
    assert!(trail.last().unwrap().x >= home.x - 6, "{trail:?}");
    assert!(world.creature(watcher).is_some());
}

#[test]
fn a_monster_going_home_turns_on_who_it_meets() {
    let (mut world, hero, rat) = lair(&[], at(3, 10), at(5, 10));
    lead(&mut world, hero, &[at(14, 10), at(20, 10)]);
    world.remove_creature(hero);
    live(&mut world, 2);
    let other = world.add_creature(knight("Other", 2, 30, at(16, 14)));
    live(&mut world, 5);
    let rat = world.creature(rat).unwrap();
    assert_eq!(rat.target(), Some(other));
}

#[test]
fn a_monster_that_cannot_walk_home_is_taken_there_unseen() {
    let home = at(3, 10);
    let (mut world, hero, rat) = lair(
        &(0..24).map(|y| at(12, y)).collect::<Vec<_>>(),
        home,
        at(1, 1),
    );
    world.teleport(rat, at(20, 10)).unwrap();
    world.remove_creature(hero);
    live(&mut world, 60);
    assert_eq!(world.creature(rat).unwrap().position(), home);
    assert_eq!(world.next_due_at(), None);
}

#[test]
fn a_monster_leaves_who_it_cannot_reach_for_who_it_can() {
    let ring = [
        (9, 9),
        (10, 9),
        (11, 9),
        (9, 10),
        (11, 10),
        (9, 11),
        (10, 11),
        (11, 11),
    ];
    let walls = ring.map(|(x, y)| at(x, y));
    let (mut world, shut, rat) = lair(&walls, at(7, 10), at(10, 10));
    live(&mut world, 3);
    assert_eq!(world.creature(rat).unwrap().target(), Some(shut));
    let free = world.add_creature(knight("Free", 2, 30, at(8, 15)));
    live(&mut world, 5);
    assert_eq!(world.creature(rat).unwrap().target(), Some(free));
}

#[test]
fn what_a_dead_player_left_is_no_loot() {
    let (mut world, one, other) = duel();
    for (id, number) in [(one, 1), (other, 2)] {
        let own = StoredItem {
            id: number,
            ..item(BACKPACK, 3, 1)
        };
        world.equip(id, vec![own]);
    }
    let whole = world.creature(other).unwrap().health();
    let hurt = [(Element::Physical, whole), (Element::Physical, 0)];
    world.finish_wound(other, hurt, None, kinetix_game::Mark::default());
    live(&mut world, 1);
    let place = at(6, 5);
    let stack = type_ids(&world, place)
        .iter()
        .position(|&it| it == MALE_CORPSE);
    let order = kinetix_game::UseOrder {
        spot: Spot::Tile(place),
        stack: u8::try_from(stack.unwrap()).unwrap(),
        type_id: MALE_CORPSE,
        on: kinetix_game::UseOn::Itself { window: 0 },
    };
    world.use_by_default(one, order);
    let order = kinetix_game::MoveOrder {
        from: Spot::Window {
            window: 0,
            index: 0,
        },
        stack: 0,
        type_id: BACKPACK,
        to: Spot::Body(3),
        count: 1,
    };
    let before = world.belongings(one).len();
    world.take_events();
    world.move_item(one, order, 60_000);
    let events = world.take_events();
    let after = world.belongings(one).len();
    assert_eq!(after, before + 1, "{events:?}");
    let gathered = |it: &GameEvent| matches!(it, GameEvent::Gathered { .. });
    assert!(!events.iter().any(gathered));
}

#[test]
fn protection_zones_are_safe() {
    let mut world = world(&[]);
    world.define_monster(rat());
    let hero = world.add_creature(knight("Hero", 1, 20, at(0, 5)));
    let rat = world.create_monster("Rat", at(1, 5), None, true).unwrap();
    live(&mut world, 10);
    let creature = world.creature(hero).unwrap();
    assert_eq!(creature.health(), creature.max_health());
    assert_eq!(
        world.may_harm(hero, rat),
        Err(Refusal::AttackFromProtectionZone)
    );
    assert_ne!(world.creature(rat).unwrap().position().x, 100);
}

#[test]
fn an_area_reaches_what_it_sees() {
    let mut world = world(&[at(11, 10)]);
    world.define_monster(rat());
    let mut there = Vec::new();
    for place in [at(8, 10), at(12, 10), at(10, 8), at(15, 15)] {
        there.push(world.create_monster("Rat", place, None, true).unwrap());
    }
    let hero = world.add_creature(knight("Hero", 1, 20, at(10, 10)));
    let strike = Strike {
        area: Some(Arc::new(Area::circle(4))),
        ..hurt(10)
    };
    let struck = world.strike(Some(hero), Aim::Tile(at(10, 10)), &strike);
    let mut creatures = struck.creatures;
    creatures.sort();
    // One is behind the wall, another too far, and nobody hurts itself.
    assert_eq!(creatures, [there[0], there[2]]);
}

#[test]
fn elements_and_immunities_count() {
    let mut world = world(&[]);
    let mut resistances = Resistances::default();
    resistances.set(Element::Fire, 50);
    resistances.set(Element::Ice, -10);
    resistances.set(Element::Earth, 100);
    world.define_monster(MonsterKind {
        max_health: 1000,
        resistances,
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 20, at(10, 10)));
    let rat = world.create_monster("Rat", at(11, 10), None, true).unwrap();
    let mut lost = |element| {
        let before = world.creature(rat).unwrap().health();
        let mut strike = hurt(100);
        strike.blow.element = element;
        world.strike(Some(hero), Aim::Creature(rat), &strike);
        before - world.creature(rat).unwrap().health()
    };
    assert_eq!(lost(Element::Fire), 50);
    assert_eq!(lost(Element::Ice), 110);
    assert_eq!(lost(Element::Earth), 0);
    let poison = Affliction {
        work: Work::Damage {
            dose: Dose::Rounds(vec![5; 3]),
            every_ms: 1000,
            delayed: false,
        },
        ..Affliction::simple(Ailment::Poison, None)
    };
    assert!(!world.afflict(rat, &poison, None));
    assert!(world.afflict(hero, &poison, None));
    let before = world.creature(hero).unwrap().health();
    world.remove_creature(rat);
    live(&mut world, 6);
    assert_eq!(world.creature(hero).unwrap().health(), before - 15);
    assert!(!world.has_condition(hero, Ailment::Poison));
}

#[test]
fn whoever_sees_the_invisible_may_hide_too() {
    let mut world = world(&[]);
    world.define_monster(MonsterKind {
        immunities: vec![Ailment::Invisible, Ailment::Outfit],
        ..rat()
    });
    let rat = world.create_monster("Rat", at(11, 10), None, true).unwrap();
    let hidden = Affliction::simple(Ailment::Invisible, Some(3_000));
    assert!(world.afflict(rat, &hidden, Some(rat)));
    assert!(world.creature(rat).unwrap().is_invisible());
    let disguise = Affliction::simple(Ailment::Outfit, Some(3_000));
    assert!(!world.afflict(rat, &disguise, None));
    assert!(world.afflict(rat, &disguise, Some(rat)));
}

#[test]
fn haste_wears_off() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 20, at(10, 10)));
    let speed = |low, high, kind| Affliction {
        work: Work::Speed { low, high },
        ..Affliction::simple(kind, Some(5000))
    };
    let haste = speed((1.3, 40.0), (1.3, 40.0), Ailment::Haste);
    world.afflict(hero, &haste, None);
    // 160 above the least, thirty percent more.
    assert_eq!(world.creature(hero).unwrap().pace(), 248);
    let slow = speed((0.0, 40.0), (0.0, 40.0), Ailment::Paralyze);
    world.afflict(hero, &slow, None);
    assert_eq!(world.creature(hero).unwrap().pace(), 40);
    assert!(!world.has_condition(hero, Ailment::Haste));
    live(&mut world, 7);
    assert_eq!(world.creature(hero).unwrap().pace(), 200);
}

#[test]
fn fields_burn_and_turn_into_something_else() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let field = Strike {
        leaves: Some(FIRE),
        ..Strike::default()
    };
    world.strike(None, Aim::Tile(at(6, 5)), &field);
    assert_eq!(type_ids(&world, at(6, 5)), [GRASS, FIRE]);
    world.follow_path(hero, [Direction::East], 0);
    assert!(world.has_condition(hero, Ailment::Fire));
    let before = world.creature(hero).unwrap().health();
    live(&mut world, 10);
    assert_eq!(world.creature(hero).unwrap().health(), before - 60);
    live(&mut world, 11);
    assert_eq!(type_ids(&world, at(6, 5)), [GRASS, EMBERS]);
}

#[test]
fn boots_that_take_the_heat_count_each_step_on_fire() {
    let mut world = world(&[]);
    world.add_achievement(Achievement {
        id: 71,
        name: "Firewalker".into(),
        description: "".into(),
        grade: 1,
        points: 1,
        secret: false,
    });
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let field = Strike {
        leaves: Some(FIRE),
        ..Strike::default()
    };
    world.strike(None, Aim::Tile(at(6, 5)), &field);
    let steps = |world: &World| {
        let player = world.creature(hero).unwrap().player().unwrap();
        player.data.get("achievements.Firewalker-progress").cloned()
    };
    world.follow_path(hero, [Direction::East, Direction::West], 0);
    live(&mut world, 3);
    assert_eq!(steps(&world), None);
    world.equip(hero, vec![item(FIRE_BOOTS, 8, 1)]);
    world.follow_path(hero, [Direction::East], 3_000);
    live(&mut world, 5);
    assert_eq!(steps(&world), Some(Data::Whole(1)));
}

/// A bow in one hand and a quiver with this ammunition in the other.
fn archery(ammunition: u16, count: u16) -> Vec<StoredItem> {
    let quiver = item(QUIVER, slot::RIGHT_HAND, 1);
    let inside = StoredItem {
        place: kinetix_core::ItemPlace::Inside(quiver.id),
        ..item(ammunition, 0, count)
    };
    vec![item(BOW, slot::LEFT_HAND, 1), quiver, inside]
}

#[test]
fn bows_shoot_only_what_is_in_the_quiver() {
    let mut world = world(&[]);
    world.define_monster(MonsterKind {
        max_health: 10_000,
        speed: 0,
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let items = vec![item(BOW, slot::LEFT_HAND, 1), item(ARROW, slot::EXTRA, 20)];
    world.equip(hero, items);
    let rat = world.create_monster("Rat", at(9, 5), None, true).unwrap();
    world.attack(hero, Some(rat));
    let events = live(&mut world, 10);
    let shot = |event: &GameEvent| matches!(event, GameEvent::Missile { .. });
    assert!(!events.iter().any(shot));
    assert_eq!(world.count_carried(hero, ARROW, None), 20);
}

#[test]
fn a_quiver_in_use_tells_what_can_be_shot_from_it() {
    let mut world = world(&[]);
    world.define_monster(MonsterKind {
        max_health: 10_000,
        speed: 0,
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let other = world.add_creature(knight("Other", 2, 20, at(5, 9)));
    world.set_vocation(hero, 3);
    let mut items = archery(ARROW, 20);
    items.push(StoredItem {
        place: items[2].place,
        ..item(DRILL, 1, 5)
    });
    world.equip(hero, items);
    let quiver = world.worn(hero, slot::RIGHT_HAND).unwrap().inside.unwrap();
    let left = |world: &World, viewer| world.marks_seen(viewer, quiver).ammunition;
    let shown = |events: &[GameEvent]| {
        let worn = GameEvent::WornChanged {
            id: hero,
            slot: slot::RIGHT_HAND,
        };
        events.contains(&worn)
    };
    // What asks for a higher level is not counted, and nobody else sees it.
    assert_eq!((left(&world, hero), left(&world, other)), (Some(20), None));
    let rat = world.create_monster("Rat", at(9, 5), None, true).unwrap();
    world.attack(hero, Some(rat));
    let events = live(&mut world, 10);
    let kept = world.count_carried(hero, ARROW, None);
    assert!(kept < 20 && shown(&events));
    assert_eq!(left(&world, hero), Some(kept));
    world.attack(hero, None);
    world.take_events();
    world.add_experience(hero, kinetix_game::experience_for_level(50));
    assert!(shown(&world.take_events()));
    assert_eq!(left(&world, hero), Some(kept + 5));
}

#[test]
fn a_party_sees_at_once_which_corpses_are_its_own() {
    let mut world = world(&[]);
    world.define_monster(rat());
    let [hero, bia, eva] = [(1, 5), (2, 7), (3, 9)]
        .map(|(number, y)| world.add_creature(knight(&format!("P{number}"), number, 20, at(5, y))));
    let rat = world.create_monster("rat", at(6, 5), None, true).unwrap();
    world.strike(Some(hero), Aim::Creature(rat), &hurt(500));
    live(&mut world, 1);
    let marked = |world: &World, id| {
        let looks: Vec<_> = world.stack(at(6, 5)).unwrap().map(|it| it.look()).collect();
        let mut inside = looks.iter().filter_map(|look| look.inside);
        inside.any(|it| world.marks_seen(id, it).has_loot)
    };
    let who = |world: &World| [hero, bia, eva].map(|id| marked(world, id));
    let shown = |world: &mut World| {
        let events = world.take_events().into_iter();
        let changed = |event: &GameEvent| {
            matches!(event, GameEvent::GroundChanged { position, change: kinetix_game::Change::Changed(..), .. }
                if *position == at(6, 5))
        };
        events.filter(changed).count()
    };
    assert_eq!(who(&world), [true, false, false]);
    for guest in [bia, eva] {
        world.invite(hero, guest);
        world.take_events();
        world.join_party(guest, hero);
        assert!(marked(&world, guest));
        assert_eq!(shown(&mut world), 1);
    }
    world.part_from_party(eva);
    assert_eq!((who(&world), shown(&mut world)), ([true, true, false], 1));
    // The owner leaves, which ends a party of two.
    world.part_from_party(hero);
    assert_eq!((who(&world), shown(&mut world)), ([true, false, false], 1));
    // One that is of anyone does not change with a party.
    live(&mut world, 9);
    world.invite(hero, bia);
    world.take_events();
    world.join_party(bia, hero);
    assert_eq!((who(&world), shown(&mut world)), ([true; 3], 0));
}

#[test]
fn spears_that_do_not_break_stay_in_the_hand() {
    let mut world = world(&[]);
    world.define_monster(MonsterKind {
        max_health: 10_000,
        speed: 0,
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    world.equip(hero, vec![item(SPEAR, slot::LEFT_HAND, 3)]);
    let rat = world.create_monster("Rat", at(8, 5), None, true).unwrap();
    world.attack(hero, Some(rat));
    live(&mut world, 20);
    assert!(world.creature(rat).unwrap().health() < 10_000);
    assert_eq!(world.count_carried(hero, SPEAR, None), 3);
}

#[test]
fn wands_give_mana_and_teach_nothing() {
    let mut world = world(&[]);
    world.define_monster(MonsterKind {
        max_health: 10_000,
        speed: 0,
        ..rat()
    });
    let mut hero = knight("Hero", 1, 100, at(5, 5));
    if let CreatureKind::Player(player) = &mut hero.kind {
        player.mana = 0;
    }
    let hero = world.add_creature(hero);
    world.equip(hero, vec![item(WAND, slot::LEFT_HAND, 1)]);
    let rat = world.create_monster("Rat", at(9, 5), None, true).unwrap();
    let before = world.creature(hero).unwrap().player().unwrap().skills;
    world.attack(hero, Some(rat));
    let events = live(&mut world, 20);
    let shots = events
        .iter()
        .filter(|event| matches!(event, GameEvent::Missile { .. }))
        .count();
    let player = world.creature(hero).unwrap().player().unwrap();
    assert!(
        shots > 5 && u64::from(player.mana) >= shots as u64 * 2,
        "{shots}"
    );
    assert_eq!(player.skills, before);
}

#[test]
fn a_shield_defends_one_less_for_each_level_missing() {
    let defense = [50, 40, 10].map(|level| {
        let mut world = world(&[]);
        let hero = world.add_creature(knight("Hero", 1, level, at(5, 5)));
        world.equip(hero, vec![item(SHIELD, slot::RIGHT_HAND, 1)]);
        world.defense(hero)
    });
    assert!(
        defense[0] > defense[1] && defense[1] > defense[2],
        "{defense:?}"
    );
}

#[test]
fn a_shield_stops_arrows_for_characters_only() {
    // The skill to defend, whether it wears a shield, and the ammunition.
    let hurt = |shielding, shield: bool, arrow| {
        let mut world = world(&[]);
        let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
        world.set_vocation(hero, 3);
        world.equip(hero, archery(arrow, 100));
        let mut other = knight("Other", 2, 100, at(9, 5));
        let CreatureKind::Player(player) = &mut other.kind else {
            unreachable!()
        };
        player.skills[5].level = shielding;
        let other = world.add_creature(other);
        let items = shield.then(|| item(SHIELD, slot::RIGHT_HAND, 1));
        world.equip(other, items.into_iter().collect());
        world.set_health(other, u32::MAX);
        let before = world.creature(other).unwrap().health();
        world.attack(hero, Some(other));
        live(&mut world, 10);
        before - world.creature(other).unwrap().health()
    };
    assert!(hurt(10, false, ARROW) > 0);
    assert_eq!(hurt(2_000, true, ARROW), 0);
    // Ice is not physical.
    assert!(hurt(2_000, true, FROST) > 0);

    let mut world = world(&[]);
    world.define_monster(MonsterKind {
        max_health: 10_000,
        speed: 0,
        defense: 10_000,
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    world.set_vocation(hero, 3);
    world.equip(hero, archery(ARROW, 100));
    let rat = world.create_monster("Rat", at(9, 5), None, true).unwrap();
    world.attack(hero, Some(rat));
    live(&mut world, 20);
    assert!(world.creature(rat).unwrap().health() < 10_000);
}

#[test]
fn an_arrow_of_ice_hurts_with_ice_alone() {
    for (arrow, hurt) in [(FROST, false), (ARROW, true)] {
        let mut world = world(&[]);
        let mut resistances = Resistances::default();
        resistances.set(Element::Ice, 100);
        world.define_monster(MonsterKind {
            max_health: 10_000,
            speed: 0,
            resistances,
            ..rat()
        });
        let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
        world.set_vocation(hero, 3);
        world.equip(hero, archery(arrow, 20));
        let rat = world.create_monster("Rat", at(8, 5), None, true).unwrap();
        world.attack(hero, Some(rat));
        live(&mut world, 20);
        assert_eq!(world.creature(rat).unwrap().health() < 10_000, hurt);
        assert!(world.count_carried(hero, arrow, None) < 20);
    }
}

#[test]
fn shooting_spends_arrows() {
    let mut world = world(&[]);
    world.define_monster(MonsterKind {
        max_health: 10_000,
        speed: 0,
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    world.set_vocation(hero, 3);
    world.equip(hero, archery(ARROW, 20));
    let rat = world.create_monster("Rat", at(9, 5), None, true).unwrap();
    world.attack(hero, Some(rat));
    let events = live(&mut world, 20);
    let shots = events
        .iter()
        .filter(|event| matches!(event, GameEvent::Missile { .. }))
        .count();
    assert!((9..=11).contains(&shots), "{shots}");
    let left = world.count_carried(hero, ARROW, None);
    assert_eq!(left as usize, 20 - shots);
    assert!(world.creature(rat).unwrap().health() < 10_000);
}

#[test]
fn without_quiver_a_refill_hotkey_leaves_legacy_ammo_untouched() {
    let mut world = world(&[]);
    world.define_monster(MonsterKind {
        max_health: 100_000,
        speed: 0,
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 150, at(5, 5)));
    world.set_vocation(hero, 3);
    world.equip(
        hero,
        vec![item(BOW, slot::LEFT_HAND, 1), item(ARROW, slot::EXTRA, 20)],
    );
    world.equip_by_key(hero, ARROW, None);
    let rat = world.create_monster("Rat", at(8, 5), None, true).unwrap();
    world.attack(hero, Some(rat));
    assert!(
        !live(&mut world, 5)
            .iter()
            .any(|e| matches!(e, GameEvent::Missile { .. }))
    );
    assert_eq!(world.count_carried(hero, ARROW, None), 20);
    assert!(
        world
            .belongings(hero)
            .iter()
            .any(|it| it.type_id == ARROW && it.place == kinetix_core::ItemPlace::Body(slot::EXTRA))
    );
}

#[test]
fn a_refill_moves_legacy_ammunition_into_an_eligible_quiver() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 150, at(5, 5)));
    world.set_vocation(hero, 3);
    let mut items = archery(DRILL, 5);
    items.push(item(ARROW, slot::EXTRA, 20));
    world.equip(hero, items);
    let inside = world.worn(hero, slot::RIGHT_HAND).unwrap().inside.unwrap();
    world.equip_by_key(hero, ARROW, None);
    let saved = world.belongings(hero);
    let quiver = saved.iter().find(|it| it.type_id == QUIVER).unwrap();
    let arrow = saved.iter().find(|it| it.type_id == ARROW).unwrap();
    assert_eq!(arrow.place, kinetix_core::ItemPlace::Inside(quiver.id));
    assert_eq!(world.marks_seen(hero, inside).ammunition, Some(25));
    world.take_events();
    world.set_vocation(hero, 4);
    assert_eq!(world.marks_seen(hero, inside).ammunition, None);
    assert!(world.take_events().contains(&GameEvent::WornChanged {
        id: hero,
        slot: slot::RIGHT_HAND
    }));
}

fn duel() -> (World, CreatureId, CreatureId) {
    let mut world = world(&[]);
    let one = world.add_creature(knight("One", 1, 50, at(5, 5)));
    let other = world.add_creature(knight("Other", 2, 50, at(6, 5)));
    (world, one, other)
}

#[test]
fn attacking_a_player_leaves_a_mark() {
    let (mut world, one, other) = duel();
    world.set_tactics(
        one,
        Tactics {
            secure: true,
            ..Tactics::default()
        },
    );
    world.attack(one, Some(other));
    assert_eq!(world.creature(one).unwrap().target(), None);
    world.set_tactics(one, Tactics::default());
    world.attack(one, Some(other));
    live(&mut world, 5);
    assert_eq!(world.skull_seen(other, one), Skull::White);
    assert_eq!(world.skull_seen(one, other), Skull::None);
    assert_eq!(world.may_leave(one), Err(Refusal::CannotLogoutFighting));
    // Answering is fair, and only the first one sees the yellow mark.
    world.attack(other, Some(one));
    live(&mut world, 5);
    assert_eq!(world.skull_seen(one, other), Skull::None);

    // It cannot hide while the fight lasts.
    world.attack(one, None);
    world.attack(other, None);
    world.teleport(one, at(1, 5)).unwrap();
    world.follow_path(one, [Direction::West], world.now() + 5000);
    assert_eq!(world.creature(one).unwrap().position(), at(1, 5));
    live(&mut world, 70);
    assert_eq!(world.skull_seen(other, one), Skull::None);
    assert_eq!(world.may_leave(one), Ok(()));
}

#[test]
fn killing_without_reason_ends_in_a_red_skull() {
    let (mut world, one, other) = duel();
    for kill in 1..=3 {
        world.strike(Some(one), Aim::Creature(other), &hurt(100_000));
        live(&mut world, 1);
        assert_eq!(world.creature(other).unwrap().health(), 0, "kill {kill}");
        world.take_fallen();
        live(&mut world, 1);
    }
    let player = world.creature(one).unwrap().player().unwrap();
    assert_eq!((player.kills.len(), player.skull), (3, Skull::Red));
    assert!(player.skull_until > world.unix_time());
}

#[test]
fn the_owner_says_how_many_kills_give_a_red_skull() {
    let (mut world, one, other) = duel();
    world.rules.day_kills_to_red_skull = 2;
    assert_eq!(world.unjustified(one).map(|it| it.1), [2, 5, 10]);
    for expected in [Skull::White, Skull::Red, Skull::Red, Skull::Black] {
        world.strike(Some(one), Aim::Creature(other), &hurt(100_000));
        live(&mut world, 1);
        world.take_fallen();
        live(&mut world, 1);
        let player = world.creature(one).unwrap().player().unwrap();
        assert_eq!(player.skull, expected, "{} kills", player.kills.len());
    }
}

#[test]
fn the_owner_says_from_which_level_players_fight() {
    let (mut world, one, other) = duel();
    assert!(world.may_harm(one, other).is_ok());
    world.rules.protection_level = 50;
    assert!(world.may_harm(one, other).is_ok(), "both are of this level");
    world.rules.protection_level = 51;
    let refused = world.may_harm(one, other);
    assert_eq!(refused, Err(Refusal::CannotAttackPlayer));
}

#[test]
fn premium_accounts_get_more_only_if_the_owner_says_so() {
    let hunted = |premium_until: u32, percent: u16| {
        let mut world = world(&[]);
        world.rules.premium_bonus_exp = percent;
        world.rules.premium_bonus_loot = percent;
        world.rules.premium_bonus_skill = percent;
        let mut prey = rat();
        // Always there with twice the chance, and never as it is.
        prey.loot[0].chance = Drop::ALWAYS / 2;
        world.define_monster(prey);
        let hero = world.add_creature(knight("Hero", 1, 200, at(5, 5)));
        let player = world.creature_mut(hero).unwrap().player_mut().unwrap();
        player.premium_until = premium_until;
        player.stamina_minutes = 2_000;
        let (exp, tries) = (player.experience, player.skills[2].tries);
        world.train(hero, 2, 10);
        let mut found = 0;
        for _ in 0..40 {
            let prey = world.create_monster("rat", at(6, 5), None, true).unwrap();
            world.strike(Some(hero), Aim::Creature(prey), &hurt(5_000));
            let events = live(&mut world, 1);
            let told = told(&events, MessageKind::Loot);
            found += told.iter().filter(|it| it.contains("150 gold")).count();
        }
        let player = world.creature(hero).unwrap().player().unwrap();
        let learned = (player.experience - exp) / 40;
        (learned, player.skills[2].tries - tries, found)
    };
    let usual = hunted(u32::MAX, 0);
    assert_eq!((usual.0, usual.1), (20_000, 10));
    assert!((8..=32).contains(&usual.2), "{usual:?}");
    let without = hunted(0, 100);
    assert_eq!((without.0, without.1), (20_000, 10));
    assert!((8..=32).contains(&without.2), "{without:?}");
    assert_eq!(hunted(u32::MAX, 100), (40_000, 20, 40));
}

#[test]
fn casting_costs_and_has_to_wait() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let spell = SpellRules {
        number: 1,
        level: 8,
        mana: 20,
        cooldown: 1000,
        groups: [(2, 1000), (0, 0)],
        ..SpellRules::default()
    };
    let mana = world.creature(hero).unwrap().player().unwrap().mana;
    assert!(world.may_cast(hero, &spell));
    world.pay_cast(hero, &spell);
    let player = world.creature(hero).unwrap().player().unwrap();
    assert_eq!((player.mana, player.magic.tries), (mana - 20, 20));
    assert!(!world.may_cast(hero, &spell));
    let related = SpellRules { number: 2, ..spell };
    assert!(!world.may_cast(hero, &related));
    live(&mut world, 1);
    assert!(world.may_cast(hero, &spell));
    let hard = SpellRules { level: 21, ..spell };
    world.take_events();
    assert!(!world.may_cast(hero, &hard));
    assert!(world.take_events().contains(&GameEvent::Refused {
        id: hero,
        reason: Refusal::NotEnoughLevel
    }));
}

#[test]
fn food_gives_strength() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    world.strike(None, Aim::Creature(hero), &hurt(100));
    let before = world.creature(hero).unwrap().health();
    assert!(world.feed(hero, 60));
    assert!(!world.feed(hero, 1200), "full");
    live(&mut world, 61);
    assert_eq!(world.creature(hero).unwrap().health(), before + 10);
}

#[test]
fn strong_monsters_push_what_is_in_their_way() {
    let mut walls: Vec<_> = (0..SIZE).map(|y| at(12, y)).collect();
    walls.retain(|&wall| wall != at(12, 10));
    let mut world = world(&walls);
    let crate_ = world.create_item(CRATE, 1).unwrap();
    world.lay_down(at(12, 10), crate_).unwrap();
    world.define_monster(rat());
    world.define_monster(MonsterKind {
        name: "Bear".into(),
        pushes_items: true,
        ..rat()
    });
    let hero = world.add_creature(knight("Hero", 1, 200, at(10, 10)));
    let rat = world.create_monster("Rat", at(14, 10), None, true).unwrap();
    live(&mut world, 10);
    assert!(world.creature(rat).unwrap().position().x > at(12, 0).x);
    let bear = world.create_monster("Bear", at(14, 9), None, true).unwrap();
    live(&mut world, 10);
    assert!(world.creature(bear).unwrap().position().x < at(12, 0).x);
    let hero = world.creature(hero).unwrap();
    assert!(hero.health() < hero.max_health());
}

#[test]
fn monsters_that_take_sides_fight_each_other() {
    const DEEP: u8 = 6;
    const DEAD: u8 = 7;
    const LION: u8 = 2;
    let sided = |name: &str, side, foes: &[u8]| MonsterKind {
        name: name.into(),
        max_health: 5_000,
        allegiance: Allegiance::new(side, foes).unwrap(),
        ..rat()
    };
    let mut world = world(&[]);
    world.define_monster(rat());
    world.define_monster(sided("Deepling", DEEP, &[Allegiance::PLAYERS, DEAD]));
    world.define_monster(sided("Deathling", DEAD, &[Allegiance::PLAYERS, DEEP]));
    world.define_monster(sided("Lion", LION, &[3]));
    // Someone watches from where they do not come.
    let hero = world.add_creature(knight("Hero", 1, 200, at(10, 0)));
    let mut born = |name: &str, x, y| world.create_monster(name, at(x, y), None, true).unwrap();
    let deep = born("Deepling", 9, 9);
    let dead = born("Deathling", 11, 9);
    let (rat, lion) = (born("Rat", 10, 10), born("Lion", 10, 8));
    let health = |world: &World, id| world.creature(id).unwrap().health();
    assert!(world.may_harm(deep, dead).is_ok() && world.may_harm(dead, deep).is_ok());
    for (by, target) in [
        (deep, rat),
        (rat, deep),
        (lion, deep),
        (lion, hero),
        (deep, deep),
    ] {
        assert_eq!(world.may_harm(by, target).is_ok(), by == target);
    }
    // Players may hurt all of them, and most of them players.
    assert!(world.may_harm(hero, lion).is_ok() && world.may_harm(deep, hero).is_ok());
    // Without a player near them they fight each other.
    world.set_target(deep, Some(dead));
    world.set_target(dead, Some(deep));
    live(&mut world, 3);
    assert!(health(&world, deep) < 5_000 && health(&world, dead) < 5_000);
    assert_eq!((health(&world, rat), health(&world, lion)), (60, 5_000));
}

#[test]
fn a_cleaving_weapon_reaches_who_stands_beside_the_target() {
    for (weapon, cleaves) in [(SWORD, false), (CLAYMORE, true)] {
        let mut world = world(&[]);
        world.define_monster(MonsterKind {
            max_health: 100_000,
            speed: 0,
            attacks: Vec::new(),
            ..rat()
        });
        let hero = world.add_creature(knight("Hero", 1, 200, at(10, 10)));
        let mut rat = |x, y| world.create_monster("Rat", at(x, y), None, true).unwrap();
        // Three in a row, one behind and one at the side of the hero.
        let row = [rat(10, 9), rat(9, 9), rat(11, 9), rat(10, 8), rat(9, 10)];
        let lost = |world: &World| row.map(|id| 100_000 - world.creature(id).unwrap().health());
        world.equip(hero, vec![item(weapon, slot::LEFT_HAND, 1)]);
        assert_eq!(world.cleave_part(hero), if cleaves { 50 } else { 0 });
        assert!(world.hit_chances(hero).is_empty());
        world.attack(hero, Some(row[0]));
        live(&mut world, 60);
        let first = lost(&world);
        assert!(first[0] > 0);
        if !cleaves {
            assert_eq!(first[1..], [0; 4]);
            continue;
        }
        // Half of each blow, but for what rounding changes.
        for side in [first[1], first[2]] {
            let half = first[0] / 2;
            assert!(side.abs_diff(half) < 60, "{side} of {half}");
        }
        assert_eq!(first[3..], [0; 2]);
        // From a corner, those between both.
        world.attack(hero, Some(row[1]));
        live(&mut world, 20);
        let after = lost(&world);
        assert!(after[0] > first[0] && after[4] > 0);
        assert_eq!((after[2], after[3]), (first[2], 0));
    }
}

#[test]
fn summons_serve_their_master() {
    let mut world = world(&[]);
    world.define_monster(rat());
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let wild = world.create_monster("Rat", at(9, 5), None, true).unwrap();
    let tame = world
        .create_monster("Rat", at(5, 6), Some(hero), true)
        .unwrap();
    assert!(world.may_harm(tame, hero).is_err());
    world.attack(hero, Some(wild));
    live(&mut world, 30);
    assert!(world.creature(wild).is_none());
    let player = world.creature(hero).unwrap().player().unwrap();
    assert!(player.level > 20, "what the summon does is for its master");
    world.teleport(hero, at(23, 23)).unwrap();
    live(&mut world, 3);
    assert!(world.creature(tame).is_none());
}

#[test]
fn players_wear_and_ride_only_what_they_have() {
    use kinetix_game::Dress;
    let mut world = world(&[]);
    world
        .wardrobe
        .read(
            "male = [{ look = 136, name = 'Citizen', free = true }, { look = 138, name = 'Mage', from = 'store' }]
            mount = [{ id = 4, look = 371, name = 'Black Sheep', speed = 10 }]",
        )
        .unwrap();
    let hero = world.add_creature(knight("Hero", 1, 20, at(3, 5)));
    let mut dress = Dress::default();
    dress.outfit.look = 138;
    assert_eq!(world.dress(hero, dress), Err(Refusal::NotPossible));
    dress.outfit.look = 136;
    dress.outfit.colors = [200, 1, 2, 3];
    dress.outfit.mount = 371;
    dress.rides = true;
    assert_eq!(world.dress(hero, dress), Err(Refusal::NotPossible));
    assert!(world.give_mount(hero, 4) && !world.give_mount(hero, 4));
    assert!(!world.give_mount(hero, 5));
    assert_eq!(world.dress(hero, dress), Ok(()));
    let creature = world.creature(hero).unwrap();
    assert_eq!(creature.outfit.colors, [132, 1, 2, 3]);
    assert_eq!((creature.outfit.mount, creature.pace()), (371, 210));

    // Into the protection zone on foot, and riding again out of it.
    world.teleport(hero, at(0, 5)).unwrap();
    let creature = world.creature(hero).unwrap();
    assert_eq!((creature.outfit.mount, creature.pace()), (0, 200));
    assert_eq!(world.ride(hero, true), Err(Refusal::ProtectionZone));
    world.teleport(hero, at(3, 5)).unwrap();
    assert!(world.is_riding(hero));
    assert!(world.take_mount(hero, 4) && !world.is_riding(hero));

    world.take_events();
    assert!(world.give_outfit(hero, 138, 1) && world.give_outfit(hero, 138, 3));
    let kinds = feats(&mut world).into_iter().map(|feat| match feat {
        Feat::Look {
            look: 138, kind, ..
        } => kind,
        other => panic!("{other:?}"),
    });
    assert_eq!(
        kinds.collect::<Vec<_>>(),
        [0, 2],
        "the first addon came with it"
    );
    assert!(world.has_outfit(hero, 138, 3));
    assert!(world.take_outfit(hero, 138, Some(1)));
    assert!(world.has_outfit(hero, 138, 2) && !world.has_outfit(hero, 138, 3));
    assert!(!world.give_outfit(hero, 999, 0));
}

/// A rat with much health that is known after two kills.
fn known_rat(race: u16) -> MonsterKind {
    let mut kind = rat();
    kind.key = format!("rat {race}").into();
    kind.max_health = 1000;
    kind.beast = Some(Box::new(Beast {
        race,
        steps: [1, 2, 3],
        points: 5000,
        ..Beast::default()
    }));
    kind
}

#[test]
fn kills_fill_the_bestiary_and_pay_for_charms() {
    let mut world = world(&[]);
    world.define_monster(known_rat(21));
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let kind = Arc::clone(world.beast(21).unwrap());
    world.track_beast(hero, 21, true);
    assert!(world.hunts(hero).unwrap().tallies.is_empty());
    for (kills, stage) in [(1, 2), (2, 3)] {
        world.count_kills(hero, &kind, 1);
        assert_eq!(world.hunts(hero).unwrap().kills(21), kills);
        assert_eq!(world.beast_stage(hero, 21), stage);
    }
    let improve = |charm| CharmOrder::Improve(charm);
    world.order_charm(hero, improve(Charm::Wound));
    assert_eq!(
        world.hunts(hero).unwrap().charms[0].tier,
        0,
        "no points yet"
    );
    world.count_kills(hero, &kind, 1);
    world.take_events();
    for _ in 0..4 {
        world.order_charm(hero, improve(Charm::Wound));
    }
    let refused = |event: &GameEvent| matches!(event, GameEvent::Refused { .. });
    let events = world.take_events();
    assert_eq!(events.iter().filter(|it| refused(it)).count(), 1);
    let hunts = world.hunts(hero).unwrap();
    assert_eq!(
        (
            hunts.charms[0].tier,
            hunts.charm_points(&world.charm_rules).left
        ),
        (3, 3200)
    );
    assert_eq!(
        (
            hunts.charm_echoes(&world.charm_rules).left,
            hunts.charm_echoes(&world.charm_rules).earned
        ),
        (350, 350)
    );

    // One that was not bought cannot be used, and a race takes only one.
    let assign = |charm| CharmOrder::Assign { charm, race: 21 };
    world.order_charm(hero, assign(Charm::Zap));
    world.order_charm(hero, assign(Charm::Wound));
    world.order_charm(hero, improve(Charm::Zap));
    world.order_charm(hero, assign(Charm::Zap));
    let hunts = world.hunts(hero).unwrap();
    assert_eq!((hunts.charms[0].race, hunts.charms[4].race), (21, 0));
    // Without gold it stays where it is.
    let hunts = |world: &mut World, was_reset| {
        let player = world.creature_mut(hero).unwrap().player_mut().unwrap();
        player.hunts.was_reset = was_reset;
    };
    hunts(&mut world, true);
    world.order_charm(hero, CharmOrder::Remove(Charm::Wound));
    world.order_charm(hero, CharmOrder::ResetAll);
    assert_eq!(world.hunts(hero).unwrap().charms[0].race, 21);
    world.set_bank(hero, 1_000_000);
    world.order_charm(hero, CharmOrder::ResetAll);
    let hunts = world.hunts(hero).unwrap();
    assert_eq!(
        (
            hunts.charms[0].tier,
            hunts.charm_points(&world.charm_rules).left
        ),
        (0, 5000)
    );
    assert_eq!(world.bank(hero), 900_000);

    // What the staff opens takes no points.
    world.open_charms(hero);
    let hunts = world.hunts(hero).unwrap();
    assert!(hunts.charms.iter().all(|own| own.tier == 1));
    assert_eq!(hunts.charm_points(&world.charm_rules).left, 5000);
}

#[test]
fn taking_all_charms_back_costs_more_above_level_100() {
    let mut world = world(&[]);
    // The examples of the official game.
    let told = [
        (20, 100_000),
        (100, 100_000),
        (500, 4_500_000),
        (1000, 10_000_000),
        (2000, 21_000_000),
    ];
    for (number, (level, price)) in (1..).zip(told) {
        let hero = world.add_creature(knight("Hero", number, level, at(5, 5)));
        assert_eq!(world.charm_reset_price(hero), 0, "the first time");
        world.open_charms(hero);
        world.order_charm(hero, CharmOrder::ResetAll);
        let charms = world.hunts(hero).unwrap().charms;
        assert!(charms.iter().all(|own| own.tier == 0));
        assert_eq!(world.charm_reset_price(hero), price, "level {level}");
    }
}

#[test]
fn the_expansion_frees_charms_even_without_premium() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    assert_eq!(world.free_charm_places(hero), Some(2));
    world.expand_charms(hero);
    assert_eq!(world.free_charm_places(hero), None);
}

#[test]
fn preys_are_bought_one_at_a_time() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    let open = |world: &World| [0, 1, 2].map(|slot| world.is_prey_open(hero, slot));
    assert_eq!(open(&world), [true, false, false]);
    world.buy_prey(hero);
    assert_eq!(open(&world), [true, true, false]);
    world.buy_prey(hero);
    world.buy_prey(hero);
    assert_eq!(open(&world), [true; 3]);

    // Premium time already opens the second, but only while it lasts.
    let rich = world.add_creature(knight("Rich", 2, 100, at(6, 5)));
    let premium = |world: &mut World, until| {
        let player = world.creature_mut(rich).unwrap().player_mut().unwrap();
        player.premium_until = until;
    };
    let open = |world: &World| [0, 1, 2].map(|slot| world.is_prey_open(rich, slot));
    premium(&mut world, u32::MAX);
    world.buy_prey(rich);
    assert_eq!(open(&world), [true; 3]);
    assert_eq!(world.prey_for_sale(rich), None);
    premium(&mut world, 0);
    assert_eq!(open(&world), [true, false, true]);
}

/// The banners shown since the last time.
fn feats(world: &mut World) -> Vec<Feat> {
    let events = world.take_events().into_iter();
    let feats = events.filter_map(|event| match event {
        GameEvent::Feat { feat, .. } => Some(feat),
        _ => None,
    });
    feats.collect()
}

#[test]
fn what_a_player_achieves_is_shown_to_it() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 20, at(5, 5)));
    let foe = world.add_creature(knight("Foe", 2, 20, at(6, 5)));
    world.take_events();
    world.add_experience(hero, 100_000);
    let level = world.creature(hero).unwrap().player().unwrap().level;
    assert!(feats(&mut world).contains(&Feat::Level(level)));

    // Advice comes once; what stops a spell comes each time.
    for _ in 0..2 {
        world.refuse(hero, Refusal::TooHeavy);
        world.refuse(hero, Refusal::NotEnoughSoul);
    }
    let moment = Feat::Moment;
    let (heavy, soul) = (moment(Moment::TooHeavy), moment(Moment::NoSoul));
    assert_eq!(feats(&mut world), [heavy, soul.clone(), soul]);

    let health = world.creature(foe).unwrap().health();
    let parts = [(Element::Physical, health), Default::default()];
    world.finish_wound(foe, parts, Some(hero), Mark::default());
    world.take_fallen();
    let seen = feats(&mut world);
    assert!(seen.contains(&moment(Moment::KilledByPlayer)), "{seen:?}");
    assert!(seen.contains(&moment(Moment::KilledPlayer)), "{seen:?}");
}

/// How often something that was drawn many times came out.
#[test]
fn charms_work_as_often_as_they_say() {
    const TIMES: usize = 2000;
    let mut world = world(&[]);
    world.define_monster(known_rat(21));
    let mut knight = knight("Hero", 1, 500, at(5, 5));
    if let CreatureKind::Player(player) = &mut knight.kind {
        let hunts = &mut player.hunts;
        hunts.tallies.insert(
            21,
            Tally {
                kills: 9,
                ..Tally::default()
            },
        );
        for charm in [Charm::Wound, Charm::Numb] {
            hunts.charms[charm as usize] = OwnCharm { tier: 2, race: 21 };
        }
    }
    let hero = world.add_creature(knight);
    let near = |chance: usize, count: usize| {
        let expected = TIMES * chance / 100;
        count > expected * 7 / 10 && count < expected * 13 / 10
    };
    let mut stings = 0;
    for _ in 0..TIMES {
        let rat = world
            .create_monster("rat 21", at(6, 5), None, true)
            .unwrap();
        world.strike(Some(hero), Aim::Creature(rat), &hurt(1));
        let lost = 1000 - world.creature(rat).unwrap().health();
        // Five hundredths of its health.
        assert!(lost < 10 || (50..60).contains(&lost), "{lost}");
        stings += usize::from(lost >= 50);
        world.remove_creature(rat);
        world.take_events();
    }
    assert!(near(10, stings), "{stings}");

    let dodge = &mut world.creature_mut(hero).unwrap();
    let CreatureKind::Player(player) = &mut dodge.kind else {
        panic!("a player")
    };
    player.hunts.charms[Charm::Wound as usize].race = 0;
    player.hunts.charms[Charm::Dodge as usize] = OwnCharm { tier: 2, race: 21 };
    let rat = world
        .create_monster("rat 21", at(6, 5), None, true)
        .unwrap();
    let mut texts = Vec::new();
    for _ in 0..TIMES {
        world.strike(Some(rat), Aim::Creature(hero), &hurt(1));
        world.heal(hero, 10, None, kinetix_game::Origin::Spell);
        let events = world.take_events();
        texts.extend(
            told(&events, MessageKind::Failure)
                .iter()
                .map(|&it| it.to_owned()),
        );
        while world.take_trigger().is_some() {}
    }
    let count = |what: &str| texts.iter().filter(|text| text.contains(what)).count();
    assert!(near(10, count("dodge")), "{}", count("dodge"));
    assert!(near(9, count("numb")), "{}", count("numb"));
}

#[test]
fn a_prey_is_chosen_paid_for_and_ends() {
    let mut world = world(&[]);
    for race in 1..=40_u8 {
        let mut kind = known_rat(race.into());
        kind.beast.as_mut().unwrap().stars = race % 5;
        world.define_monster(kind);
    }
    let hero = world.add_creature(knight("Hero", 1, 150, at(5, 5)));
    world.fill_preys(hero);
    let prey = |world: &World, slot: usize| {
        let player = world.creature(hero).unwrap().player().unwrap();
        player.preys.slots[slot].clone()
    };
    let choices = prey(&world, 0).choices;
    assert_eq!(choices.len(), 9);
    assert!(prey(&world, 1).choices.is_empty(), "only for premium");
    let mut different = choices.clone();
    different.sort_unstable();
    different.dedup();
    assert_eq!(different.len(), 9);

    world.order_prey(hero, 1, PreyOrder::NewList);
    world.order_prey(hero, 0, PreyOrder::Choose(9));
    assert!(!prey(&world, 0).is_active());
    world.order_prey(hero, 0, PreyOrder::Choose(0));
    let chosen = prey(&world, 0);
    assert_eq!((chosen.race, chosen.seconds), (choices[0], 7200));
    let (kind, stars) = chosen.bonus.unwrap();
    assert_eq!(
        world.prey_bonus(hero, choices[0], kind),
        kind.percent(stars)
    );
    assert_eq!(world.prey_bonus(hero, choices[1], kind), 0);

    // Without cards nothing changes; with them the stars only grow.
    world.order_prey(hero, 0, PreyOrder::NewBonus);
    assert_eq!(prey(&world, 0), chosen);
    world.add_prey_cards(hero, 6);
    world.order_prey(hero, 0, PreyOrder::NewBonus);
    let (_, more) = prey(&world, 0).bonus.unwrap();
    assert!(more > stars || more == 10);
    // Any monster, once paid for and only once.
    world.order_prey(hero, 0, PreyOrder::ChooseAny(5));
    assert_eq!(prey(&world, 0).race, choices[0]);
    world.order_prey(hero, 0, PreyOrder::PayForAny);
    world.order_prey(hero, 0, PreyOrder::PayForAny);
    world.order_prey(hero, 0, PreyOrder::ChooseAny(999));
    assert!(prey(&world, 0).any);
    world.order_prey(hero, 0, PreyOrder::ChooseAny(5));
    assert_eq!(prey(&world, 0).race, 5);
    let cards = |world: &World| {
        let player = world.creature(hero).unwrap().player().unwrap();
        player.preys.cards
    };
    assert_eq!(cards(&world), 0);
    world.add_prey_cards(hero, 50);
    world.add_prey_cards(hero, 5);
    assert_eq!(cards(&world), 52, "no more than that");
    assert_eq!(world.prey_list_price(hero), 150 * 150);
    world.take_events();
    world.raise_level(hero, 1);
    assert_eq!(world.prey_list_price(hero), 151 * 150);
    let told = GameEvent::PreysChanged { id: hero };
    assert!(world.take_events().contains(&told));
}

#[test]
fn a_prey_that_ended_needs_another_list() {
    let mut world = world(&[]);
    for race in 1..=40_u8 {
        world.define_monster(known_rat(race.into()));
    }
    let hero = world.add_creature(knight("Hero", 1, 150, at(5, 5)));
    let prey = |world: &World| {
        let player = world.creature(hero).unwrap().player().unwrap();
        player.preys.slots[0].clone()
    };
    world.fill_preys(hero);
    world.order_prey(hero, 0, PreyOrder::Choose(0));
    assert!(prey(&world).is_active());
    let player = world.creature_mut(hero).unwrap().player_mut().unwrap();
    player.preys.slots[0].seconds = 1;
    let rat = Spawn {
        name: "Rat 1".into(),
        position: at(6, 5),
        seconds: 30,
        others: Vec::new(),
    };
    assert_eq!(world.populate(&[rat]).0, 1);
    let rat = world.creatures_at(at(6, 5)).next().unwrap();
    let parts = [(Element::Physical, 10_000), Default::default()];
    world.finish_wound(rat, parts, Some(hero), Mark::default());
    live(&mut world, 1);
    assert_eq!(prey(&world).race, 0);
    // Coming back does not give one either.
    world.fill_preys(hero);
    assert!(prey(&world).choices.is_empty());
    world.order_prey(hero, 0, PreyOrder::NewList);
    assert_eq!(prey(&world).choices.len(), 9);
    // The free one is spent, and there is no gold for another.
    let choices = prey(&world).choices;
    world.order_prey(hero, 0, PreyOrder::NewList);
    assert_eq!(prey(&world).choices, choices);

    // Who did not choose a vocation yet chooses no prey.
    let player = world.creature_mut(hero).unwrap().player_mut().unwrap();
    player.vocation = 0;
    world.order_prey(hero, 0, PreyOrder::Choose(0));
    assert!(!prey(&world).is_active());
}

#[test]
fn bosses_give_points_and_take_places() {
    let mut world = world(&[]);
    for race in [500, 501, 502] {
        let mut boss = rat();
        boss.key = format!("boss {race}").into();
        boss.boss = Some(Boss {
            race,
            rank: BossRank::Nemesis,
        });
        world.define_monster(boss);
    }
    let hero = world.add_creature(knight("Hero", 1, 150, at(5, 5)));
    let kill = |world: &mut World, race, times| {
        let kind = Arc::clone(world.boss(race).unwrap());
        world.count_kills(hero, &kind, times);
    };
    assert!(world.place_boss(hero, 0, 500).is_err(), "never killed");
    world.take_events();
    kill(&mut world, 500, 1);
    kill(&mut world, 501, 5);
    let boss = |race, stage| Feat::Boss { race, stage };
    let beaten = Feat::Moment(Moment::BossDefeated);
    assert_eq!(
        feats(&mut world),
        [beaten.clone(), boss(500, 1), beaten.clone(), boss(501, 1)]
    );
    assert_eq!(world.boss_points(hero), 10 + 100);
    world.place_boss(hero, 0, 500).unwrap();
    assert!(world.place_boss(hero, 0, 501).is_err(), "taken");
    assert!(world.place_boss(hero, 1, 501).is_err(), "still closed");
    assert!(world.place_boss(hero, 7, 501).is_err());
    assert_eq!(world.boss_place_bonus(hero, 500), 36);
    assert_eq!(world.boss_place_bonus(hero, 501), 36 + 25);
    // The first time costs nothing, the next one does.
    world.place_boss(hero, 0, 0).unwrap();
    world.place_boss(hero, 0, 501).unwrap();
    assert_eq!(world.boss_removal_price(hero), 100_000);
    assert!(world.place_boss(hero, 0, 0).is_err(), "no gold");
    // The server save makes the first time free again.
    world.renew_boss_places(hero);
    assert_eq!(world.boss_removal_price(hero), 0);

    // Known better by the third one, and no better by the fourth.
    feats(&mut world);
    kill(&mut world, 500, 2);
    kill(&mut world, 500, 1);
    assert_eq!(feats(&mut world), [beaten.clone(), boss(500, 3), beaten]);
}

#[test]
fn the_boss_of_the_day_counts_three_times_and_changes_at_the_server_save() {
    const HOUR: u64 = 60 * 60 * 1000;
    let mut world = world(&[]);
    world.set_epoch(1_798_000_000);
    let mut boss = rat();
    boss.key = "archfoe".into();
    boss.boss = Some(Boss {
        race: 500,
        rank: BossRank::Archfoe,
    });
    world.define_monster(boss);
    let hero = world.add_creature(knight("Hero", 1, 150, at(5, 5)));
    let kind = Arc::clone(world.boss(500).unwrap());
    world.count_kills(hero, &kind, 1);
    assert_eq!(world.hunts(hero).unwrap().kills(500), 1);
    world.choose_boosted();
    world.count_kills(hero, &kind, 1);
    assert_eq!(world.hunts(hero).unwrap().kills(500), 1 + 3);

    // The day begins at the hour of the save, not at midnight.
    let save = (world.unix_time() + 60 * 60) % (24 * 60 * 60);
    world.set_server_save(save);
    world.choose_boosted();
    let day = world.boosted().day;
    let start = world.now();
    world.set_time(start + HOUR - 2_000);
    world.choose_boosted();
    assert_eq!(world.boosted().day, day);
    world.set_time(start + HOUR);
    world.choose_boosted();
    assert_eq!(world.boosted().day, day + 1);
    // The website reads there which ones they are.
    let race = |place: &str| match world.data.get(place) {
        Some(Data::Map(told)) => told.get("race").and_then(Data::whole),
        _ => None,
    };
    let today = world.boosted();
    assert_eq!(
        race("boosted.creature").unwrap_or(0),
        i64::from(today.beast)
    );
    assert_eq!(race("boosted.boss").unwrap_or(0), i64::from(today.boss));
    assert!(race("boosted.creature").is_some() || race("boosted.boss").is_some());
}

#[test]
fn scripts_decide_what_a_boss_leaves() {
    let mut world = world(&[]);
    let mut boss = rat();
    boss.reward_boss = true;
    boss.loot[0].chance = Drop::ALWAYS;
    world.define_monster(boss);
    let one = world.add_creature(knight("One", 1, 100, at(5, 5)));
    world.equip(one, Vec::new());
    let fallen = |world: &mut World, barren| {
        let boss = world.create_monster("rat", at(6, 5), None, true).unwrap();
        world.set_barren(boss, barren);
        assert!(world.share_spoils(boss, 1.0, &[]).is_empty(), "it lives");
        world.strike(Some(one), Aim::Creature(boss), &hurt(500));
        assert_eq!(world.fighters(boss), [one]);
        boss
    };
    // What has no chance for a player never comes, and it is shared once.
    let boss = fallen(&mut world, false);
    let none = vec![(one, vec![(COIN, 0.0)])];
    assert_eq!(world.share_spoils(boss, 1.0, &none), [(one, Vec::new())]);
    assert!(world.share_spoils(boss, 1.0, &[]).is_empty());
    live(&mut world, 1);
    assert_eq!(world.rewards(one), 0);
    let boss = fallen(&mut world, false);
    assert_eq!(world.share_spoils(boss, 1.0, &[]), [(one, vec![COIN])]);
    live(&mut world, 1);
    assert_eq!(world.rewards(one), 1);
    // One that leaves nothing gives nothing either.
    fallen(&mut world, true);
    live(&mut world, 1);
    assert_eq!(world.rewards(one), 1);
}

#[test]
fn a_corpse_is_of_the_character_who_did_the_most_damage() {
    let mut world = world(&[]);
    world.define_monster(rat());
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    let other = world.add_creature(knight("Other", 2, 100, at(7, 5)));
    let helper = world.create_monster("rat", at(5, 6), None, true).unwrap();
    world.set_master(helper, Some(hero));
    let rat = world.create_monster("rat", at(6, 5), None, true).unwrap();
    // More than what each of the two others did, but not than both.
    world.strike(Some(hero), Aim::Creature(rat), &hurt(6));
    world.strike(Some(other), Aim::Creature(rat), &hurt(8));
    world.strike(Some(helper), Aim::Creature(rat), &hurt(6));
    world.strike(None, Aim::Creature(rat), &hurt(500));
    live(&mut world, 1);
    let inside = world
        .stack(at(6, 5))
        .into_iter()
        .flatten()
        .find_map(|item| match item {
            kinetix_game::ItemRef::Own(item) => item.contents(),
            kinetix_game::ItemRef::Map(_) => None,
        });
    let corpse = world.holder_of(inside.unwrap()).unwrap();
    assert_eq!(world.corpse_owner(corpse), Some(1));
}

/// A boss that rewards all who fight it, with much health.
fn big_boss(world: &mut World) -> CreatureId {
    let mut loot = rat().loot;
    for drop in &mut loot {
        drop.count = (50, 50);
    }
    world.define_monster(MonsterKind {
        reward_boss: true,
        max_health: 1_000,
        loot,
        ..rat()
    });
    world.create_monster("rat", at(6, 5), None, true).unwrap()
}

#[test]
fn healing_counts_against_a_boss_for_who_also_hurt_it() {
    let mut world = world(&[]);
    let boss = big_boss(&mut world);
    let [front, healer, idle] = [("Front", 1, 5), ("Healer", 2, 7), ("Idle", 3, 9)]
        .map(|(name, number, x)| world.add_creature(knight(name, number, 500, at(x, 5))));
    for id in [front, healer, idle] {
        world.equip(id, Vec::new());
    }
    world.strike(Some(front), Aim::Creature(boss), &hurt(400));
    world.strike(Some(boss), Aim::Creature(front), &hurt(300));
    for by in [healer, idle] {
        world.heal(front, 100, Some(by), kinetix_game::Origin::Script);
    }
    // One point is enough, even after the healing.
    world.strike(Some(healer), Aim::Creature(boss), &hurt(1));
    world.strike(None, Aim::Creature(boss), &hurt(5_000));
    let given = world.share_spoils(boss, 1.0, &[]);
    let who: Vec<_> = given.iter().map(|it| it.0).collect();
    assert_eq!(
        who,
        [front, healer],
        "the best first, and not who only healed"
    );
}

#[test]
fn who_dies_against_a_boss_and_comes_back_keeps_what_it_did() {
    let mut world = world(&[]);
    let boss = big_boss(&mut world);
    let one = world.add_creature(knight("One", 1, 100, at(5, 5)));
    let gone = world.add_creature(knight("Gone", 2, 100, at(7, 5)));
    for by in [one, gone] {
        world.strike(Some(by), Aim::Creature(boss), &hurt(100));
        world.remove_creature(by);
    }
    // One of them is in the game again, as another creature.
    let back = world.add_creature(knight("One", 1, 100, at(9, 9)));
    assert_ne!(back, one);
    world.equip(back, Vec::new());
    world.strike(None, Aim::Creature(boss), &hurt(5_000));
    assert_eq!(world.fighters(boss), [back]);
    assert_eq!(world.share_spoils(boss, 1.0, &[]).len(), 1);
    live(&mut world, 1);
    assert_eq!(world.rewards(back), 1);
}

#[test]
fn a_boss_that_is_taken_away_rewards_nobody() {
    let mut world = world(&[]);
    let boss = big_boss(&mut world);
    let one = world.add_creature(knight("One", 1, 100, at(5, 5)));
    world.equip(one, Vec::new());
    world.strike(Some(one), Aim::Creature(boss), &hurt(100));
    // As when someone else starts a fight in the room where the last one died.
    world.remove_creature(boss);
    assert_eq!(world.rewards(one), 0);
}

#[test]
fn the_corpse_of_a_boss_shows_each_one_its_own_share() {
    use kinetix_core::Spot;
    let mut world = world(&[]);
    let boss = big_boss(&mut world);
    let [one, two, other] = [("One", 1, 5), ("Two", 2, 7), ("Other", 3, 6)].map(|(name, id, x)| {
        let y = if x == 6 { 4 } else { 5 };
        world.add_creature(knight(name, id, 100, at(x, y)))
    });
    for id in [two, other] {
        world.equip(id, Vec::new());
    }
    world.equip(one, vec![item(BACKPACK, 3, 1)]);
    for by in [one, two] {
        world.strike(Some(by), Aim::Creature(boss), &hurt(100));
    }
    world.strike(None, Aim::Creature(boss), &hurt(5_000));
    live(&mut world, 1);
    let open = |world: &mut World, id, spot, type_id| {
        let order = kinetix_game::UseOrder {
            spot,
            stack: 1,
            type_id,
            on: kinetix_game::UseOn::Itself { window: 0 },
        };
        world.use_by_default(id, order);
        world.window(id, 0)
    };
    let within = Spot::Window {
        window: 0,
        index: 0,
    };
    let types = |world: &World, id| -> Vec<u16> {
        let shown = world.window(id, 0).and_then(|it| world.container(it));
        let items = shown.into_iter().flat_map(|it| it.items());
        items.map(|item| item.type_id()).collect()
    };
    let marked = |world: &World, id| {
        let looks: Vec<_> = world.stack(at(6, 5)).unwrap().map(|it| it.look()).collect();
        let inside = looks.iter().filter_map(|look| look.inside);
        inside
            .map(|it| world.marks_seen(id, it))
            .any(|it| it.has_loot)
    };
    assert_eq!(
        [one, two, other].map(|id| marked(&world, id)),
        [true, true, false]
    );
    // Who did not fight sees nothing.
    assert_eq!(open(&mut world, other, Spot::Tile(at(6, 5)), CORPSE), None);
    let mut bags = Vec::new();
    for id in [one, two] {
        let corpse = open(&mut world, id, Spot::Tile(at(6, 5)), CORPSE);
        assert_eq!(types(&world, id), [REWARDS]);
        bags.push(open(&mut world, id, within, REWARDS).unwrap());
        assert_eq!(types(&world, id), [COIN]);
        // From the bag one goes back to the corpse, not to the reward chest.
        world.open_parent(id, 0);
        assert_eq!(world.window(id, 0), corpse);
        open(&mut world, id, within, REWARDS);
    }
    assert_ne!(bags[0], bags[1]);
    // What one takes there is no longer in its chest, and the other keeps its.
    let left = |world: &World, bag| world.container(bag).unwrap().items().count();
    let order = kinetix_game::MoveOrder {
        from: within,
        stack: 0,
        type_id: COIN,
        to: Spot::Body(3),
        count: 50,
    };
    let now = world.now();
    world.move_item(one, order, now);
    assert_eq!((left(&world, bags[0]), left(&world, bags[1])), (0, 1));
    // Far from the corpse the window closes.
    world.teleport(two, at(12, 12)).unwrap();
    assert_eq!(world.window(two, 0), None);
    // Once the corpse is gone, so is the window, but the share waits.
    live(&mut world, 60);
    assert!(!type_ids(&world, at(6, 5)).contains(&CORPSE));
    assert_eq!(world.window(one, 0), None);
    assert_eq!(world.rewards(two), 1);
}

#[test]
fn quick_loot_takes_only_the_own_share_of_a_boss() {
    let mut world = world(&[]);
    let mut loot = rat().loot;
    for drop in &mut loot {
        drop.count = (50, 50);
    }
    world.define_monster(MonsterKind {
        reward_boss: true,
        corpse: MALE_CORPSE,
        loot,
        ..rat()
    });
    let boss = world.create_monster("rat", at(6, 5), None, true).unwrap();
    let [one, two, other] = [("One", 1, 5, 5), ("Two", 2, 7, 5), ("Other", 3, 6, 4)]
        .map(|(name, number, x, y)| world.add_creature(knight(name, number, 100, at(x, y))));
    for id in [one, two, other] {
        let mut own = item(BACKPACK, 3, 1);
        own.id += u64::from(id == two) + 2 * u64::from(id == other);
        world.equip(id, vec![own]);
        world.set_gathering_fallback(id, true);
    }
    for by in [one, two] {
        world.strike(Some(by), Aim::Creature(boss), &hurt(1));
    }
    world.strike(None, Aim::Creature(boss), &hurt(5_000));
    live(&mut world, 1);
    for _ in 0..2 {
        // The second time there is nothing left to take.
        for id in [other, one] {
            let now = world.now();
            world.quick_loot(id, false, (Spot::Tile(at(6, 5)), 1, MALE_CORPSE), now);
        }
        assert_eq!(world.count_carried(one, COIN, None), 50);
        assert_eq!(world.count_carried(other, COIN, None), 0);
        live(&mut world, 2);
    }
    assert_eq!(world.count_carried(two, COIN, None), 0);
    assert_eq!(world.rewards(two), 1);
}

#[test]
fn a_boss_leaves_something_in_the_chest_of_everyone_who_fought() {
    let mut world = world(&[]);
    let mut boss = rat();
    boss.reward_boss = true;
    let coin = boss.loot[0].clone();
    boss.loot.push(Drop {
        type_id: SWORD,
        count: (1, 1),
        unique: true,
        ..coin
    });
    world.define_monster(boss);
    let one = world.add_creature(knight("One", 1, 100, at(5, 5)));
    let two = world.add_creature(knight("Two", 2, 100, at(7, 5)));
    let none = world.add_creature(knight("None", 3, 100, at(9, 5)));
    for id in [one, two, none] {
        world.equip(id, Vec::new());
    }
    let boss = world.create_monster("rat", at(6, 5), None, true).unwrap();
    world.strike(Some(two), Aim::Creature(boss), &hurt(10));
    world.strike(Some(one), Aim::Creature(boss), &hurt(500));
    live(&mut world, 1);
    let kept = |world: &World, id| -> Vec<u16> {
        let mut types: Vec<_> = world
            .belongings(id)
            .iter()
            .map(|item| item.type_id)
            .collect();
        types.retain(|&id| id == SWORD || id == COIN);
        types
    };
    // Each draw is less likely than for one alone, but surely not unique for
    // whoever did little.
    assert!(!kept(&world, two).contains(&SWORD));
    assert!(kept(&world, none).is_empty());
    let mut found = kept(&world, one).len();
    for _ in 0..20 {
        let boss = world.create_monster("rat", at(6, 5), None, true).unwrap();
        world.strike(Some(one), Aim::Creature(boss), &hurt(500));
        live(&mut world, 1);
        found = found.max(kept(&world, one).len());
    }
    assert!(found >= 2, "coins and a sword");
    let types = |world: &World| world.stack(at(6, 5)).into_iter().flatten().count();
    assert!(types(&world) > 1, "the corpse lies there, empty");
    // What was given survives being saved, and old rewards do not wait.
    let saved = world.belongings(one);
    let later = world.add_creature(knight("One", 1, 100, at(5, 6)));
    assert_eq!(world.equip(later, saved.clone()), 0);
    assert_eq!(world.belongings(later).len(), saved.len());
}

/// The experience a player lost with the last blow, which comes from `by`.
fn dies(world: &mut World, id: CreatureId, by: CreatureId) -> u64 {
    let known = |world: &World| world.creature(id).unwrap().player().unwrap().experience;
    let before = known(world);
    world.strike(Some(by), Aim::Creature(id), &hurt(100_000));
    live(world, 1);
    assert_eq!(world.creature(id).unwrap().health(), 0);
    let lost = before - known(world);
    assert_eq!(world.take_fallen(), [id]);
    lost
}

#[test]
fn an_unfair_fight_costs_less() {
    let (mut world, one, other) = duel();
    let usual = dies(&mut world, other, one);
    assert_eq!(world.last_toll(other), Toll::Part(100));

    let (mut world, one, other) = duel();
    let third = world.add_creature(knight("Third", 3, 75, at(5, 6)));
    world.strike(Some(third), Aim::Creature(other), &hurt(20));
    let lost = dies(&mut world, other, one);
    // 50 against 125.
    assert_eq!(world.last_toll(other), Toll::Part(40));
    let expected = usual * 40 / 100;
    assert!(
        lost.abs_diff(expected) <= expected / 50,
        "{lost} {expected}"
    );

    // A monster does not make it unfair.
    let (mut world, _, other) = duel();
    world.define_monster(rat());
    let rat = world.create_monster("rat", at(7, 5), None, true).unwrap();
    assert_eq!(dies(&mut world, other, rat), usual);
    assert_eq!(world.last_toll(other), Toll::Part(100));
}

fn young() -> (World, CreatureId, CreatureId) {
    let mut world = world(&[]);
    let killer = world.add_creature(knight("Killer", 1, 50, at(5, 5)));
    let young = world.add_creature(knight("Young", 2, 20, at(6, 5)));
    (world, killer, young)
}

#[test]
fn who_just_came_into_the_world_only_answers_other_players() {
    let mut world = world(&[]);
    let there = world.add_creature(knight("There", 1, 50, at(5, 5)));
    let rat = world.add_creature(Creature::new("Rat", at(5, 6), 20));
    let mut come = |number, name, x| {
        let who = knight(name, number, 50, at(x, 5));
        world.enter(who, [at(x, 5)]).unwrap()
    };
    let (came, other) = (come(2, "Came", 6), come(3, "Other", 4));
    let too_soon = Err(Refusal::CannotAttackYet);
    assert_eq!(world.may_harm(came, there), too_soon);
    world.attack(came, Some(there));
    assert_eq!(world.creature(came).unwrap().target(), None);
    assert_ne!(world.may_harm(came, rat), too_soon);
    // It may defend itself, only against who attacked it.
    world.strike(Some(there), Aim::Creature(came), &hurt(5));
    assert_eq!(world.may_harm(came, there), Ok(()));
    assert_eq!(world.may_harm(came, other), too_soon);
    let now = world.now();
    world.set_time(now + 9_999);
    assert_eq!(world.may_harm(other, there), too_soon);
    world.set_time(now + 10_000);
    assert_eq!(world.may_harm(other, there), Ok(()));
}

#[test]
fn players_cannot_harm_an_adventurer_until_it_attacks_first() {
    let (mut world, killer, young) = young();
    world.equip(young, vec![item(BACKPACK, 3, 1)]);
    world.set_blessing(young, 3, 1);
    // Answering an attack is not attacking first.
    world.strike(Some(killer), Aim::Creature(young), &hurt(20));
    world.strike(Some(young), Aim::Creature(killer), &hurt(5));
    assert!(world.has_adventurers_blessing(young));
    assert_eq!(dies(&mut world, young, killer), 0);
    assert_eq!(world.last_toll(young), Toll::Blessed);
    assert!(world.worn(young, 3).is_some());
    let player = world.creature(young).unwrap().player().unwrap();
    assert_eq!(player.blessings[2], 1);
    assert!(!world.can_redeem(young));
    // Nor does it protect the others.
    assert!(!world.has_adventurers_blessing(killer));

    live(&mut world, 70);
    let third = world.add_creature(knight("Third", 3, 20, at(7, 5)));
    world.strike(Some(young), Aim::Creature(third), &hurt(5));
    assert!(!world.has_adventurers_blessing(young));
    assert!(dies(&mut world, young, killer) > 0);
}

#[test]
fn the_adventurers_blessing_does_not_come_back() {
    let (mut world, killer, young) = young();
    let next = kinetix_game::experience_for_level(21);
    world.add_experience(young, next);
    assert!(!world.has_adventurers_blessing(young));
    world.take_experience(young, next);
    assert!(!world.has_adventurers_blessing(young));

    // Monsters respect nobody, and in optional PvP nobody has it.
    let other = world.add_creature(knight("Other", 3, 20, at(8, 5)));
    world.define_monster(rat());
    let rat = world.create_monster("rat", at(9, 5), None, true).unwrap();
    assert!(world.has_adventurers_blessing(other));
    assert!(dies(&mut world, other, rat) > 0);
    world.realm = kinetix_game::Realm::Optional;
    assert!(!world.has_adventurers_blessing(other));
    let _ = killer;
}

/// Dies with these blessings and an amulet of loss, killed by a player or a
/// rat. Whether the amulet, the twist and the others are still there.
fn keeps(twist: u8, others: u8, by_player: bool) -> (bool, u8, u8) {
    let (mut world, one, other) = duel();
    world.define_monster(rat());
    let rat = world.create_monster("rat", at(7, 5), None, true).unwrap();
    world.equip(
        other,
        vec![item(AMULET_OF_LOSS, 2, 1), item(BACKPACK, 3, 1)],
    );
    world.set_blessing(other, 1, twist);
    world.set_blessing(other, 2, others);
    dies(&mut world, other, if by_player { one } else { rat });
    let backpack = world.worn(other, 3).map(|look| look.type_id);
    assert_eq!(backpack, Some(BACKPACK), "the amulet saves it");
    let player = world.creature(other).unwrap().player().unwrap();
    let blessings = (player.blessings[0], player.blessings[1]);
    (world.worn(other, 2).is_some(), blessings.0, blessings.1)
}

#[test]
fn the_twist_of_fate_saves_the_blessings_and_the_amulet_from_players() {
    assert_eq!(keeps(1, 1, true), (true, 0, 1));
    assert_eq!(keeps(1, 0, true), (true, 0, 0));
    assert_eq!(keeps(1, 1, false), (false, 1, 0));
    assert_eq!(keeps(0, 1, true), (false, 0, 0));
    // With nothing to save it stays.
    let (mut world, one, other) = duel();
    world.set_blessing(other, 1, 1);
    dies(&mut world, other, one);
    let player = world.creature(other).unwrap().player().unwrap();
    assert_eq!(player.blessings[0], 1);
}

#[test]
fn a_bag_replaces_a_lost_backpack_and_the_young_lose_nothing_worn() {
    for (level, left) in [(8, BACKPACK), (9, BAG)] {
        let mut world = world(&[]);
        world.define_monster(rat());
        let rat = world.create_monster("rat", at(7, 5), None, true).unwrap();
        let hero = world.add_creature(knight("Hero", 1, level, at(6, 5)));
        world.equip(hero, vec![item(BACKPACK, 3, 1)]);
        // The experience is lost all the same.
        assert!(dies(&mut world, hero, rat) > 0);
        assert_eq!(world.worn(hero, 3).map(|look| look.type_id), Some(left));
    }
}

#[test]
fn each_blessing_spares_the_same_at_any_level() {
    for (level, blessings, loss) in [
        (20, 0, 1000),
        (20, 5, 600),
        (20, 7, 440),
        (7, 0, 1000),
        (6, 0, 0),
    ] {
        let mut world = world(&[]);
        let hero = world.add_creature(knight("Hero", 1, level, at(6, 5)));
        for blessing in 2..2 + blessings {
            world.set_blessing(hero, blessing, 1);
        }
        assert_eq!(world.death_loss(hero), loss, "{level} {blessings}");
    }
    // By the manual a level and a half at level 100.
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 100, at(6, 5)));
    let of = kinetix_game::experience_for_level;
    let expected = (of(100) - of(99)) * 15_000 / of(100);
    assert!(u64::from(world.death_loss(hero)).abs_diff(expected) <= 1);
}

#[test]
fn nothing_is_lost_in_an_arena() {
    let (mut world, one, other) = duel();
    world.equip(other, vec![item(BACKPACK, 3, 1)]);
    for id in [one, other] {
        world.teleport(id, ARENA).unwrap();
    }
    assert_eq!(dies(&mut world, other, one), 0);
    assert_eq!(world.last_toll(other), Toll::Free);
    assert!(world.worn(other, 3).is_some());
    assert!(!type_ids(&world, ARENA).contains(&MALE_CORPSE));
}

/// Drinks something with this strength for a minute.
fn drink(world: &mut World, id: CreatureId, item: u32, strength: Strength) {
    let concoction = Affliction {
        variant: item,
        work: Work::Strength(Box::new(strength)),
        ..Affliction::simple(Ailment::Concoction, Some(60_000))
    };
    assert!(world.afflict(id, &concoction, None));
}

#[test]
fn what_amplifies_an_element_makes_only_monsters_more_sensitive() {
    let mut world = world(&[]);
    let mut kind = rat();
    kind.max_health = 10_000;
    kind.resistances.set(Element::Fire, 20);
    world.define_monster(kind);
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    let other = world.add_creature(knight("Other", 2, 100, ARENA));
    let prey = world.create_monster("Rat", at(6, 5), None, true).unwrap();
    let burn = |world: &mut World, target: CreatureId| {
        let before = world.creature(target).unwrap().health();
        let mut fire = hurt(100);
        fire.blow.element = Element::Fire;
        world.strike(Some(hero), Aim::Creature(target), &fire);
        before - world.creature(target).unwrap().health()
    };
    assert_eq!(burn(&mut world, prey), 80);
    let mut strength = Strength::default();
    strength.pierces.set(Element::Fire, 8);
    drink(&mut world, hero, 36_736, strength);
    // 20 less 8, not 80 and 8 in a hundred of it.
    assert_eq!(burn(&mut world, prey), 88);
    world
        .teleport(hero, Position::new(ARENA.x - 1, ARENA.y, 7))
        .unwrap();
    assert_eq!(burn(&mut world, other), 50);
}

#[test]
fn a_concoction_outlives_its_drinker_and_tells_when_it_is_over() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    drink(&mut world, hero, 5, Strength::default());
    drink(&mut world, hero, 3, Strength::default());
    live(&mut world, 10);
    assert_eq!(world.concoctions(hero), [(5, 50), (3, 50)]);
    // The same again starts it over.
    drink(&mut world, hero, 5, Strength::default());
    let mut known = world.concoctions(hero);
    known.sort_unstable();
    assert_eq!(known, [(3, 50), (5, 60)]);
    let saved = world.lasting_conditions(hero);
    assert_eq!(saved.len(), 2, "kept for when the player comes back");
    let events = live(&mut world, 51);
    let told = told(&events, MessageKind::Event);
    assert_eq!(told, ["Your concoction sword has worn off."]);
    assert_eq!(world.concoctions(hero), [(5, 9)]);
}

#[test]
fn common_monsters_leave_twice_as_much_to_who_drank_for_it() {
    use kinetix_game::BossRank;
    for (boss, extra) in [(None, true), (Some(BossRank::Bane), false)] {
        let mut world = world(&[]);
        let mut rat = rat();
        rat.boss = boss.map(|rank| kinetix_game::Boss { race: 9, rank });
        world.define_monster(rat);
        let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
        let strength = Strength {
            doubles_loot: true,
            ..Strength::default()
        };
        drink(&mut world, hero, 5, strength);
        let prey = world.create_monster("Rat", at(6, 5), None, true).unwrap();
        world.take_events();
        world.strike(Some(hero), Aim::Creature(prey), &hurt(500));
        let events = live(&mut world, 1);
        let loot = told(&events, MessageKind::Loot);
        assert_eq!(loot[0].contains("active wealth duplex"), extra, "{loot:?}");
    }
}

#[test]
fn practice_teaches_nothing_and_spends_no_arrows() {
    let mut world = world(&[]);
    let mut kind = rat();
    kind.max_health = 100_000;
    world.define_monster(kind);
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    world.set_vocation(hero, 3);
    world.equip(hero, archery(ARROW, 20));
    let prey = world.create_monster("Rat", at(8, 5), None, true).unwrap();
    let skills = |world: &World| world.creature(hero).unwrap().player().unwrap().skills;
    let before = skills(&world);
    world.practise(hero, true);
    world.attack(hero, Some(prey));
    live(&mut world, 20);
    world.study(hero, 10_000);
    assert_eq!(world.count_carried(hero, ARROW, None), 20);
    assert_eq!(skills(&world), before);
    world.practise(hero, false);
    live(&mut world, 20);
    assert!(world.count_carried(hero, ARROW, None) < 20);
    assert_ne!(skills(&world), before);
}

#[test]
fn a_server_sets_the_price_and_the_strength_of_charms() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 100, at(5, 5)));
    let rule = CharmRule {
        costs: [10, 20, 30],
        strength: [100, 200, 300],
    };
    world.charm_rules.set(Charm::Zap, rule);
    world.add_charm_points(hero, 35, 0);
    for _ in 0..3 {
        world.order_charm(hero, CharmOrder::Improve(Charm::Zap));
    }
    let hunts = world.hunts(hero).unwrap();
    assert_eq!(hunts.charms[4].tier, 2);
    assert_eq!(hunts.charm_points(&world.charm_rules).left, 5);
    assert_eq!(world.charm_rules.strength(Charm::Zap, 2), 200);
    assert_eq!(world.charm_rules.strength(Charm::Zap, 0), 0);
}

#[test]
fn the_chance_to_hit_is_told_for_each_distance_reached() {
    let mut world = world(&[]);
    let hero = world.add_creature(knight("Hero", 1, 200, at(10, 10)));
    world.equip(hero, vec![item(SPEAR, slot::LEFT_HAND, 1)]);
    let told = world.hit_chances(hero);
    assert_eq!(told.iter().map(|it| it.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
    assert!(told.iter().all(|&(_, chance)| (1..=75).contains(&chance)));
    // Thrown things hit best at two tiles.
    assert!(told.iter().all(|it| it.1 <= told[1].1));
}
