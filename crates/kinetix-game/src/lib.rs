// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! World state and game rules. Knows nothing about sockets, SQL or Lua.

mod agenda;
mod anniversary;
mod area;
mod atlas;
mod awaited;
mod barter;
mod bazaar;
mod bestiary;
mod blame;
mod blessings;
mod bonus;
mod boost;
mod bosstiary;
mod browse;
mod chance;
mod changes;
mod charm;
mod chat;
mod closeness;
mod coins;
mod combat;
mod condition;
mod creature;
mod daily;
mod daylight;
mod death;
mod decay;
mod depot;
mod describe;
mod digging;
mod dossier;
mod draws;
mod echo;
mod event;
mod exchange;
mod exiva;
mod faction;
mod feat;
mod festival;
mod forge;
mod fray;
mod friends;
mod gathering;
mod grid;
mod ground;
mod growth;
mod guild;
mod handling;
mod hazard;
mod heed;
mod hireling;
mod homecoming;
mod homing;
mod honors;
mod house;
mod hunt;
mod imbuing;
mod influence;
mod instance;
mod inventory;
mod item;
mod loyalty;
mod mail;
mod map_marks;
mod market;
mod marking;
mod money;
mod monk;
mod monster;
mod moving;
mod npc;
mod own_channel;
mod paper;
mod party;
mod pass;
mod patch;
mod path;
mod player;
mod podium;
mod poise;
mod pouch;
mod powers;
mod presence;
mod prey;
mod proficiency;
mod provision;
mod pvp;
mod quarry;
mod quest_log;
mod quirk;
mod raid;
mod realm;
mod redemption;
mod refusal;
mod region;
mod rest;
mod reward;
mod search;
mod shop;
mod soul;
mod spawn;
mod spell;
mod spoils;
mod staff;
mod stance;
mod stash;
mod store;
mod storefront;
mod swing;
mod tasks;
mod team;
mod think;
mod tier;
mod toll;
mod trial;
mod tuning;
mod using;
mod visit;
mod vocation;
mod walk;
mod wardrobe;
mod wearing;
mod wheel;
mod windows;
mod world;

pub use anniversary::{CalendarDay, DayState, MountState};
pub use area::Area;
pub use atlas::{MapNews, MapRaid, Occurrence, PartView};
pub use awaited::Awaited;
pub use bazaar::{Announcement, Argument, Arguments, Proposal, SaleTimes, SellerFacts};
pub use bestiary::{Beast, CharmOrder, Funds, Hunts, OwnCharm, Tally};
pub use blame::Murder;
pub use blessings::{BlessingChange, BlessingNote};
pub use bonus::{Bonus, BonusKind, WaitKind};
pub use boost::{Boosts, Favor};
pub use bosstiary::{
    BOOSTED_BOSS_BONUS, BOOSTED_BOSS_KILLS, Boosted, Boss, BossPlaces, BossRank, SECOND_PLACE,
    boss_bonus, points_for_bonus,
};
pub use browse::FIELD_PAGE;
pub use changes::ItemHandle;
pub use charm::{Charm, CharmRule, CharmRules};
pub use chat::{Channel, Voice};
pub use closeness::Request as ClosenessRequest;
pub use coins::{Order, Reply, Wanted};
pub use combat::{Aim, Blow, Strike, Struck};
pub use condition::{Affliction, Ailment, Condition, Dose, Strength, Work};
pub use creature::{Creature, CreatureId, CreatureKind};
pub use daily::{RewardNews, RewardTaken, RewardWall, StreakState};
pub use daylight::Period;
pub use depot::locker;
pub use describe::{Examined, RuneNeeds, Sheet};
pub use dossier::{Detail, Dossier};
pub use echo::{EchoMark, Formation};
pub use event::{Change, Dealt, GameEvent, Mark, MessageKind, Named};
pub use exchange::Overflow;
pub use exiva::{ExivaRules, MOST_NAMED};
pub use faction::Allegiance;
pub use feat::{Feat, Moment};
pub use festival::Bounty;
pub use forge::{
    Forge, ForgeOrder, ForgeStock, Forging, Luck, TierCost, Work as ForgeWork, forge_costs,
};
pub use friends::{COMMON_GROUPS, Friend, Friends, Presence};
pub use gathering::{Gathering, MOST_LISTED, Purpose};
pub use growth::{MitigationParts, Prized, Rates};
pub use guild::{
    Emblem, GuildProblem, LONGEST_APPLICATION, LONGEST_COMMENT, LONGEST_DESCRIPTION, LONGEST_NAME,
};
pub use handling::{SortKey, Sorting};
pub use heed::{Heeds, Hurt, Origin};
pub use hireling::{
    DRESSES, Dress as HirelingDress, HIRELING_LAMP, Hireling, Job, MOST_HIRELINGS, OwnHireling,
};
pub use honors::{
    Achievement, Amounts, Belongings, Chronicle, Fall, Ranking, TITLES, Title, Victim,
};
pub use house::{
    AcceptAnswer, BidAnswer, House, HouseAccess, HouseList, MOST_GUILDHALLS, MOST_HOUSES, Payment,
    TransferAnswer,
};
pub use hunt::{HuntView, HunterView, Impact, MOST_HUNTERS, Slain};
pub use imbuing::{BLANK_SCROLL, Imbuing};
pub use instance::{Ground, InstanceId, InstanceRefusal, InstanceShift};
pub use inventory::slot;
pub use item::{Container, ContainerId, Item, ItemRef, Look, Place};
pub use kinetix_data::{
    festivals::Changes as Festivity,
    quests::{Mission, Quest},
};
pub use loyalty::{BADGES, Badge, Standing};
pub use mail::Posted;
pub use market::{CoinSale, MarketDay, MarketOrder, MarketSum, Step, market_fee};
pub use marking::Highlights;
pub use monk::{Virtue, flat_bonus};
pub use monster::{Act, Attack, Calling, Drop, Monster, MonsterKind, Preference, Race, Voices};
pub use moving::MoveOrder;
pub use npc::{Good, Npc, NpcKind, Profession, TALK_RANGE};
pub use own_channel::{ChannelNews, OwnChannel};
pub use paper::Page;
pub use party::{Party, PartyId, Sharing, Shield};
pub use pass::{BattlePass, PassMission, PassTime, PastSeason, PrizeView};
pub use player::{
    Player, STAFF, Skill, TUTOR, experience_for_level, level_for_experience, level_progress,
};
pub use podium::{Display, PodiumKind, Shown, podium_name, podium_outfit};
pub use poise::Poise;
pub use pouch::{MOST_IN_POUCH, PouchMode};
pub use powers::{Leech, Power, PowerUse};
pub use prey::{
    ANY_CARDS, BONUS_CARDS, MOST_CARDS, PREYS, Prey, PreyBonus, PreyOrder, PreyRenewal, Preys,
};
pub use proficiency::{
    MOST_SHAPED, Masteries, Mastery, Offer as PerkOffer, Shape, ShapeAct, ShapeOrder,
};
pub use pvp::{Skull, Tactics};
pub use quarry::{Elite, Quarry, Talisman};
pub use quest_log::{MissionPlace, QuestBook, ShownMission};
pub use quirk::{Blight, Icon};
pub use raid::{RaidNews, RaidRefusal};
pub use realm::Realm;
pub use refusal::Refusal;
pub use region::Region;
pub use reward::Odds;
pub use search::Findings;
pub use shop::{Bought, Deal, Shop};
pub use soul::Might;
pub use spell::SpellRules;
pub use staff::{Demand, Gate, Silence, StaffDeed, Verdict};
pub use stance::{Frame, Stance};
pub use stash::Stow;
pub use store::{Changes, Store};
pub use storefront::{Choice, hireling_name_problem, tidy_name};
pub use swing::{SpecialAttack, WeaponFacts, most_melee_damage};
pub use tasks::{
    BountyTask, DeliveryTask, EliteOffer, KillTask, OfferState, Place as TaskPlace, Reroll, Stage,
    TaskBoard, TaskDone, TaskFund, TaskOrder, TaskStall, TaskWindow, Week,
};
pub use team::{Team, TeamGoal, TeamMember, TeamOrder, TeamStatus};
pub use tier::TierPower;
pub use toll::Toll;
pub use trial::Trial;
pub use using::{Marks, Pointed, Service, Trigger, UseOn, UseOrder};
pub use visit::{InstanceGood, InstanceTime, InstanceView};
pub use vocation::Vocation;
pub use walk::{MAX_PATH, step_duration};
pub use wardrobe::{Closet, Dress, Offer};
pub use wheel::{
    BASIC_MODS, Boost, Domain, Gem, GemOrder, LAST_GRADE, MOST_GEMS, Path as WheelPath, Points,
    Powers, Quality, SCROLLS, SLICES, SUPREME_MODS, SpellChange, SpellFacts, VESSELS, Wheel,
    basic_mods, supreme_mods,
};
pub use windows::MAX_WINDOWS;
pub use world::World;
