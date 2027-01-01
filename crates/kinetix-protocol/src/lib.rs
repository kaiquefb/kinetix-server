// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! Wire format of the 15.40 client protocol: bytes in, typed messages out.
//! No sockets and no game rules here.

mod atlas;
mod banner;
mod bazaar;
mod bestiary;
mod bosstiary;
mod calendar;
mod chat;
mod client;
mod combat;
mod dialog;
mod effects;
mod exiva;
mod extended;
mod forge;
mod frame;
mod friends;
mod guilds;
mod handling;
mod house;
mod hunt;
mod imbuing;
mod inspect;
mod instances;
mod items;
mod login;
mod map;
mod market;
mod passes;
mod podium;
mod prey;
mod proficiency;
mod profile;
mod quests;
mod report;
mod rewards;
mod rsa;
mod sales;
mod server;
mod social;
mod storefront;
mod tasks;
mod team;
mod thing;
mod trade;
mod wardrobe;
mod wheel;
mod window;
mod wire;
mod xtea;

pub use atlas::{
    AreaShare, Dweller, MapRequest, area_raids, map_creature_met, map_creatures, map_discovered,
    map_donations, map_here, map_part, map_passage, map_raid, map_speed, part_raids,
};
pub use banner::{Banner, banner};
pub use bazaar::{
    ArgumentGroup, BazaarRequest, BazaarSetup, BazaarView, RawSetup, bazaar, bazaar_arguments,
    bazaar_checked, bazaar_items,
};
pub use bestiary::{
    BeastView, BestiaryAction, CharmTarget, CharmView, LootView, RaceView, TrackedView,
    beast_learned, bestiary_classes, bestiary_page, bestiary_races, charm_funds, charms,
    tracked_beasts,
};
pub use bosstiary::{
    BossPoints, BossView, BosstiaryAction, ChosenBoss, PlaceView, boss_learned, boss_places,
    bosstiary, bosstiary_rules,
};
pub use calendar::{CalendarGift, ShownDay, ShownGift, ShownState, calendar};
pub use chat::{
    Heard, Message, channel_closed, channel_news, channel_opened, channels, message, motto_editor,
    private_opened, talk,
};
pub use client::{ClientMessage, Speech, Stowed};
pub use combat::{
    Companion, Counted, DeathWindow, Monk, companion, counted, creature_again, creature_blocks,
    creature_echo, creature_frame, creature_health, creature_icons, creature_kind, creature_outfit,
    creature_shield, creature_skull, creature_speed, dead, experience_changed, group_waits, monk,
    open_fights, resting, spell_waits, target_lost, unjustified, use_waits,
};
pub use dialog::{Dialog, DialogAnswer, dialog};
pub use effects::{Maker, effect, effect_ended, missile, sound};
pub use exiva::{ExivaView, exiva_options, exiva_suppressed};
pub use extended::{
    BonusLine, BonusLineKind, ExtendedRequest, PowerKind, PowerLine, bonuses, extended_allowed,
    powers_used,
};
pub use forge::{
    ForgeEntry, ForgeGroup, ForgeItem, ForgeRequest, ForgeResult, ForgeView, TierPrice, forge,
    forge_closed, forge_history, forge_prices, forge_result,
};
pub use frame::{
    Cipher, FrameError, HEADER_LENGTH, MAX_PAYLOAD, Opener, Sealer, body_length, open_plain,
    seal_plain,
};
pub use friends::{FriendRequest, FriendStatus, FriendView, friend, friend_groups, friend_moved};
pub use guilds::{GuildRequest, MemberOrder, guild_answer};
pub use handling::{
    Assigned, FoundView, Handling, assigned_containers, depot_list, depot_search_closed,
    found_in_depot, looted,
};
pub use house::{
    BestBid, HouseAction, HouseLimits, HouseResult, HouseStatus, HouseView, Plans, house_limits,
    house_result, houses, list_editor,
};
pub use hunt::{
    HuntRequest, HunterLine, damage_done, damage_taken, healing_done, monster_slain, party_hunt,
    supply_used,
};
pub use imbuing::{
    ImbuementView, ImbuingRequest, ImbuingView, Outcome, WornImbuement, imbuing, imbuing_closed,
    outcome, worn_imbuements,
};
pub use inspect::{
    BlessingsView, Closeness, InspectWindow, Inspected, blessings, blessings_dialog, inspection,
    inspection_state, type_names,
};
pub use instances::{
    InstanceDay, InstanceHunt, InstanceOffer, InstanceRequest, InstanceWindow, instance_area,
    instance_crossed, instance_day, instance_hunts, instance_rooms, instance_window,
};
pub use items::{
    ContainerView, PageView, added_to_container, belongings, changed_in_container, container,
    container_closed, empty_slot, item_added, item_changed, page, places_at_hand, raw,
    removed_from_container, stash, whole_tile, worn_item,
};
pub use login::{Challenge, GameLogin, LoginError, SessionToken, login_refused, login_wait};
pub use map::{Area, MAX_THINGS, VIEW, sees, visible_floors};
pub use market::{
    MARKET_DETAILS, MarketAction, MarketDayView, MarketPage, OfferId, OfferState, OfferView, Ware,
    market, market_details, market_left, market_offers, market_prices,
};
pub use passes::{PassRequest, pass_answer};
pub use podium::{CreaturePodium, CreaturePodiumView, Races, creature_podium};
pub use prey::{
    BonusView, PreyAction, PreyRequest, PreyState, Quarry, prey, prey_cards, prey_prices, prey_time,
};
pub use proficiency::{
    PerkAct, ProficiencyRequest, ShapeView, perk_offers, weapon_experience, weapon_level_opened,
    weapon_proficiency,
};
pub use profile::{
    AchievementView, AmountView, CLIENT_MAGIC, CLIENT_SKILLS, CloseView, DefencePage, GeneralPage,
    LookOrigin, LookView, MasteryPage, MiscPage, NoProfile, OffencePage, ProfilePage,
    ProfileRequest, RankedView, RankingRequest, RankingView, StorePage, TitleView, WornView,
    no_profile, no_profile_badges, no_ranking, player_inspection, profile_achievements,
    profile_badges, profile_base, profile_belongings, profile_deaths, profile_defence,
    profile_general, profile_inspection, profile_looks, profile_misc, profile_offence,
    profile_store, profile_titles, profile_victims, ranking,
};
pub use quests::{MissionLine, TrackRequest, quest_line, quest_log, tracked_missions};
pub use report::{Flaw, Offence, ReportRequest, text_to_report};
pub use rewards::{
    RewardBundle, RewardStreak, reward_balance, reward_days, reward_history, reward_today,
    reward_wall,
};
pub use rsa::{RsaError, RsaKey};
pub use sales::{SaleRequest, sale_answer};
pub use server::{
    Basics, BoostView, ClientSetup, Farewell, Skill, Skills, Stats, basic_data, creature_light,
    creature_moved, creature_turned, enter_world, full_map, map_after_step, ping, ping_back,
    player_states, session_ended, skills, snap_back, stats, tactics, thing_added, thing_removed,
    tibia_time, training_choice, world_light,
};
pub use social::{
    AccountView, FoundAccount, InvitationView, MemberView, SocialProblem, SocialRequest,
    social_badges, social_blocked, social_found, social_friends, social_invitations, social_notice,
    social_problem, social_rules,
};
pub use storefront::{
    StoreAmount, StoreAnswer, StoreBanner, StoreEnd, StoreLine, StoreLook, StoreProduct,
    StoreQuestion, StoreRequest, StoreSection, StoreShelf, StoreSibling, StoreTarget, StoreTrade,
    StoreTrouble, ask_hireling_name, cosmetic_tokens, store_bought, store_button, store_coins,
    store_description, store_featured, store_history, store_question, store_refusal,
    store_sections, store_shelf, store_trade,
};
pub use tasks::{
    BountyView, BountyWindow, DeliveryView, KillView, TaskFunds, TaskGoods, TaskOfferView,
    TaskPraise, TaskRequest, TaskShopWindow, WeeklyWindow, bounty_window, pit_window, task_done,
    task_funds, task_shop, weekly_window,
};
pub use team::{
    Goal, LeaderRequest, MemberRequest, TeamMemberView, TeamTerms, TeamView, own_team, teams,
};
pub use thing::{
    ContainerMarks, CreatureKind, CreatureView, EchoView, IconView, ItemExtra, ItemView, Knowledge,
    PodiumView,
};
pub use trade::{
    Button, Offer, Resource, conversation, map_mark, resource, sellable, shop, shop_closed,
    trade_closed, trade_offer,
};
pub use wardrobe::{Choice, Chosen, WardrobeUse, WardrobeView, wardrobe};
pub use wheel::{
    GemRequest, GemView, WHEEL_SLICES, WHEEL_VESSELS, WheelAccess, WheelSetup, WheelView,
    altered_spells, gem_offered, gem_revealed, gift_of_life, known_spells, wheel,
};
pub use window::WindowAnswer;
pub use wire::{Reader, Shift, WireError, Writer};
pub use xtea::XteaKey;
