// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! Drives the game as the network does and looks at what each client gets.

use kinetix_core::{
    Attribute, Attributes, Coins, Data, Direction, GuildBook, GuildChange, GuildMember, GuildRank,
    GuildRecord, ItemPlace, Position, Price, StoredItem, Tenant,
};
use kinetix_data::{
    catalog::Catalog,
    gear::{Arm, FightSkill, Gear},
    houses::HousePlan,
    items::{Extra, ItemType, ItemTypes, Layer, Role, Wear},
    map::BaseMap,
    otbm::{RawItem, RawTile, Town},
};
use kinetix_db::{
    Answer, Bill, Character, CharacterSave, Charge, Goods, Known, Present, Progress, Ranked,
    Request, Ruling, StoredFall, StoredPerk, StoredWeapon,
};
use kinetix_protocol::{
    Assigned, Closeness, ExivaView, ForgeRequest, FriendRequest, Handling, HouseAction, Inspected,
    MarketAction, Offence, OfferId, ProfilePage, ProfileRequest, RankingRequest, ReportRequest,
    SocialRequest, Speech, StoreAnswer, StoreRequest, StoreTarget, Ware,
};
use tokio::sync::mpsc::{Receiver, UnboundedReceiver};

use kinetix_game::{Choice, CoinSale, MarketOrder, Order, Verdict, Wanted};

use super::*;

mod guilds;
mod sales;
mod watching;

const GRASS: u16 = 100;
const COIN: u16 = 101;
const TIBIA_COIN: u16 = 22118;
const BAG: u16 = 102;
const BLADE: u16 = 109;
const BACK: u8 = 3;
const MAILBOX: u16 = 3501;
const LETTER: u16 = 3505;
const INBOX: u16 = 12902;
const MAILBOX_AT: Position = Position::new(1000, 1019, 7);
const LOCKER: u16 = 3497;
const LOCKER_AT: Position = Position::new(1020, 1005, 7);
const HOUSE: u32 = 4;
const HOUSE_IN_CLIENT: u32 = 40;
const BEGINNINGS_AT: Position = Position::new(1005, 1035, 7);
const HOUSE_AT: Position = Position::new(1039, 1039, 7);

const LOGIN: u8 = 0x17;
const ADDED: u8 = 0x6A;
const REMOVED: u8 = 0x6C;
const MOVED: u8 = 0x6D;
const SNAP_BACK: u8 = 0xB5;
const SESSION_END: u8 = 0x18;
const REFUSED: u8 = 0x14;
const WAIT: u8 = 0x16;
const TALK: u8 = 0xAA;
const NOTICE: u8 = 0xB4;
const WINDOW: u8 = 0x6E;
const WINDOW_CLOSED: u8 = 0x6F;
const PUT_IN_WINDOW: u8 = 0x70;

type Requests = UnboundedReceiver<Request>;

/// A meadow of 40 x 40 tiles from (1000, 1000), and a tiny one far away.
fn game() -> (Game, Requests) {
    let mut types = ItemTypes::default();
    types.insert(
        GRASS,
        ItemType {
            layer: Layer::Ground,
            ground_speed: 150,
            ..ItemType::default()
        },
    );
    let light = ItemType {
        takeable: true,
        weight: 10,
        ..ItemType::default()
    };
    types.insert(
        COIN,
        ItemType {
            extra: Extra::Count,
            ware: COIN,
            ..light
        },
    );
    types.insert(
        TIBIA_COIN,
        ItemType {
            extra: Extra::Count,
            ware: TIBIA_COIN,
            ..light
        },
    );
    types.insert(
        BAG,
        ItemType {
            extra: Extra::Container,
            capacity: 8,
            wear: Some(Wear::Slot(BACK)),
            ..light
        },
    );
    let mailbox = ItemType {
        role: Role::Mailbox,
        fixed: true,
        ..ItemType::default()
    };
    types.insert(MAILBOX, mailbox);
    let locker = ItemType {
        role: Role::Depot,
        ..mailbox
    };
    types.insert(LOCKER, locker);
    types.insert(BLADE, light);
    let sharp = Gear {
        arm: Arm::Melee(FightSkill::Sword),
        ..Gear::default()
    };
    types.set_gear(BLADE, sharp);
    types.set_proficiency(BLADE, 1);
    types.insert(LETTER, light);
    types.insert(LETTER + 1, light);
    let inbox = ItemType {
        extra: Extra::Container,
        capacity: 30,
        ..ItemType::default()
    };
    types.insert(INBOX, inbox);
    let raw = |type_id| RawItem {
        type_id,
        details: None,
    };
    let tiles: Vec<_> = (0..40 * 40)
        .map(|n| Position::new(1000 + n % 40, 1000 + n / 40, 7))
        .map(|position| RawTile {
            position,
            items: match position {
                MAILBOX_AT => vec![raw(GRASS), raw(MAILBOX)],
                LOCKER_AT => vec![raw(GRASS), raw(LOCKER)],
                _ => vec![raw(GRASS)],
            },
            house_id: if position == HOUSE_AT { HOUSE } else { 0 },
            // A protection zone around the locker.
            flags: u32::from(position.y < 1010),
            ..RawTile::default()
        })
        .collect();
    let mut map = BaseMap::from_tiles(&tiles, &types).unwrap();
    map.towns.push(Town {
        id: 33,
        name: "Beginnings".into(),
        temple: BEGINNINGS_AT,
    });
    let mut world = World::new(map, types);
    world.load_houses(vec![HousePlan {
        id: HOUSE,
        client_id: HOUSE_IN_CLIENT,
        name: "Small Hut".into(),
        entry: Position::new(1038, 1038, 7),
        rent: 10,
        ..HousePlan::default()
    }]);
    let (storage, requests) = Storage::queue(1_000);
    world.number_items_from(storage.first_item());
    (Game::new(world, storage).unwrap(), requests)
}

fn character(id: u32, x: u16) -> Character {
    let skill = kinetix_db::Skill {
        level: 10,
        tries: 0,
    };
    Character {
        id,
        account: id,
        name: format!("Tester {id}"),
        premium_until: 0,
        rank: 1,
        last_login: 0,
        last_logout: 0,
        progress: Progress {
            sex: 1,
            experience: 4200,
            health: 150,
            mana: 5,
            soul: 100,
            position: Position::new(x, 1020, 7),
            town: 1,
            stamina_minutes: 2520,
            offline_training_seconds: 43200,
            magic: skill,
            skills: [skill; 7],
            ..Progress::default()
        },
        homecoming: None,
        facts: kinetix_db::AccountFacts::default(),
        circle: kinetix_db::Circle {
            account: id,
            ..kinetix_db::Circle::default()
        },
        items: vec![
            item(id, 1, ItemPlace::Body(BACK), BAG, 1),
            item(id, 2, ItemPlace::Inside(number(id, 1)), COIN, 50),
        ],
        data: Vec::new(),
    }
}

fn number(character: u32, item: u64) -> u64 {
    u64::from(character) * 10 + item
}

fn item(character: u32, id: u64, place: ItemPlace, type_id: u16, count: u16) -> StoredItem {
    StoredItem {
        id: number(character, id),
        place,
        type_id,
        count,
        attributes: None,
    }
}

fn pass(character: &Character) -> Pass {
    Pass {
        character: character.id,
        account: character.account,
        name: character.name.clone(),
        premium_until: 0,
        rank: character.rank,
        address: IpAddr::from([127, 0, 0, 1]),
    }
}

fn arrive(game: &mut Game, session: u64, character: &Character) -> Receiver<Vec<u8>> {
    let (outbox, inbox) = mpsc::channel(16);
    game.handle(Command::Enter {
        session: SessionId(session),
        pass: pass(character),
        outbox,
    });
    game.flush();
    inbox
}

/// Answers the next load, skipping the saves asked before it.
async fn answer(game: &mut Game, requests: &mut Requests, character: Character) {
    loop {
        if let Request::Load { reply, .. } = requests.recv().await.unwrap() {
            reply.send(Ok(character)).unwrap();
            break;
        }
    }
    let loaded = game.loads.join_next().await.unwrap();
    game.finish_load(loaded);
    game.flush();
}

async fn enter(
    (game, requests): (&mut Game, &mut Requests),
    session: u64,
    character: Character,
) -> Receiver<Vec<u8>> {
    let inbox = arrive(game, session, &character);
    answer(game, requests, character).await;
    inbox
}

/// The saves asked so far, each one with the characters saved together.
fn saves(requests: &mut Requests) -> Vec<Vec<CharacterSave>> {
    let asked = std::iter::from_fn(|| requests.try_recv().ok());
    asked
        .filter_map(|request| match request {
            Request::Save(save) => Some(save.characters),
            Request::Load { .. }
            | Request::Find { .. }
            | Request::Rank { .. }
            | Request::Report { .. }
            | Request::Reports { .. }
            | Request::SettleReport { .. }
            | Request::Ban { .. }
            | Request::Pardon { .. }
            | Request::NoteDeed(_)
            | Request::Barred { .. }
            | Request::Coins { .. }
            | Request::Charge { .. }
            | Request::GiveBack { .. }
            | Request::Gift { .. }
            | Request::StoreHistory { .. }
            | Request::CoinDetails { .. }
            | Request::Siblings { .. }
            | Request::SaleOutlook { .. }
            | Request::List { .. }
            | Request::CloseSales { .. }
            | Request::Bid { .. }
            | Request::Withdraw { .. }
            | Request::OpenSales { .. }
            | Request::SaleShelf { .. }
            | Request::SaleCharacter { .. }
            | Request::WatchedSales { .. }
            | Request::WatchSale { .. }
            | Request::Befriend { .. }
            | Request::GuildNews { .. }
            | Request::PastWars { .. }
            | Request::NoteAddress { .. }
            | Request::NoteInStore { .. } => None,
        })
        .collect()
}

fn coins(save: &CharacterSave) -> u16 {
    let coins = save.items.iter().filter(|item| item.type_id == COIN);
    coins.map(|item| item.count).sum()
}

fn say(game: &mut Game, session: u64, message: ClientMessage) {
    game.handle(Command::Input {
        session: SessionId(session),
        message,
    });
    game.flush();
}

fn first_byte(inbox: &mut Receiver<Vec<u8>>) -> Option<u8> {
    inbox.try_recv().ok().map(|frame| frame[0])
}

#[tokio::test]
async fn players_see_each_other_arrive_walk_and_leave() {
    let (mut game, mut requests) = game();
    let mut first = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    assert_eq!(first_byte(&mut first), Some(LOGIN));
    let mut second = enter((&mut game, &mut requests), 2, character(2, 1022)).await;
    assert_eq!(first_byte(&mut second), Some(LOGIN));
    assert_eq!(first_byte(&mut first), Some(ADDED));

    say(&mut game, 2, ClientMessage::Walk(Direction::East));
    assert_eq!(first_byte(&mut first), Some(MOVED));
    assert_eq!(first_byte(&mut second), Some(MOVED));

    say(&mut game, 2, ClientMessage::Quit);
    assert_eq!(first_byte(&mut second), Some(SESSION_END));
    assert!(second.is_closed());
    assert_eq!(first_byte(&mut first), Some(REMOVED));
    assert!(first.try_recv().is_err());
}

#[tokio::test]
async fn nobody_hears_of_what_happens_out_of_sight() {
    let (mut game, mut requests) = game();
    let mut near = enter((&mut game, &mut requests), 1, character(1, 1005)).await;
    let mut far = enter((&mut game, &mut requests), 2, character(2, 1035)).await;
    near.try_recv().unwrap();
    far.try_recv().unwrap();
    say(&mut game, 2, ClientMessage::Walk(Direction::North));
    assert!(near.try_recv().is_err());
}

#[tokio::test]
async fn a_new_login_takes_the_character_over() {
    let (mut game, mut requests) = game();
    let mut old = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    old.try_recv().unwrap();
    say(&mut game, 1, ClientMessage::Walk(Direction::East));
    old.try_recv().unwrap();
    let mut new = arrive(&mut game, 2, &character(1, 1020));
    assert_eq!(first_byte(&mut old), Some(SESSION_END));
    // The website is told from where the new one comes.
    let mut asked = std::iter::from_fn(|| requests.try_recv().ok());
    let home = IpAddr::from([127, 0, 0, 1]);
    assert!(asked.any(|request| matches!(
        request,
        Request::NoteAddress { character: 1, address } if address == home
    )));
    assert!(old.is_closed());
    assert_eq!(first_byte(&mut new), Some(LOGIN));

    // The end of the old connection must not take the character away.
    game.handle(Command::Leave {
        session: SessionId(1),
    });
    assert_eq!(game.clients.get().by_player.len(), 1);
    let id = game.players[&SessionId(2)];
    let place = game.world.borrow().creature(id).unwrap().position();
    assert_eq!(place, Position::new(1021, 1020, 7));
}

#[tokio::test]
async fn one_character_per_account_and_only_where_there_is_ground() {
    let (mut game, mut requests) = game();
    let mut first = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    first.try_recv().unwrap();
    let mut other = character(2, 1022);
    other.account = 1;
    let mut refused = arrive(&mut game, 2, &other);
    assert_eq!(first_byte(&mut refused), Some(REFUSED));
    assert!(refused.is_closed());

    let mut lost = enter((&mut game, &mut requests), 3, character(3, 50)).await;
    assert_eq!(first_byte(&mut lost), Some(REFUSED));
    assert_eq!(game.clients.get().by_player.len(), 1);
}

#[tokio::test]
async fn a_full_world_makes_clients_wait_in_line() {
    let (mut game, mut requests) = game();
    game.line = Line::new(Room::new(2, 1));
    let mut first = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    assert_eq!(first_byte(&mut first), Some(LOGIN));

    let mut waits = arrive(&mut game, 2, &character(2, 1022));
    let told = waits.try_recv().unwrap();
    assert_eq!((told[0], told.last()), (WAIT, Some(&5)));
    assert!(String::from_utf8_lossy(&told).contains("place 1 on the waiting list"));
    assert!(waits.is_closed());
    assert!(game.loads.is_empty() && game.arrivals.is_empty());

    // The last place is for premium accounts, and is taken as soon as the
    // character is on its way.
    let mut noble = pass(&character(3, 1024));
    noble.premium_until = u32::MAX;
    let (outbox, mut third) = mpsc::channel(16);
    game.handle(Command::Enter {
        session: SessionId(3),
        pass: noble.clone(),
        outbox,
    });
    noble.account = 4;
    noble.character = 4;
    assert_eq!(game.find_room(&noble).unwrap_err().place, 1);
    answer(&mut game, &mut requests, character(3, 1024)).await;
    assert_eq!(first_byte(&mut third), Some(LOGIN));

    // Staff always comes in, and so does who only takes over its character.
    noble.rank = kinetix_game::STAFF;
    assert!(game.find_room(&noble).is_ok());
    let mut again = arrive(&mut game, 5, &character(1, 1020));
    assert_eq!(first_byte(&mut again), Some(LOGIN));

    // Two leave: the premium account that waits has the first place.
    say(&mut game, 5, ClientMessage::Quit);
    say(&mut game, 3, ClientMessage::Quit);
    let mut waits = arrive(&mut game, 6, &character(2, 1022));
    assert_eq!(first_byte(&mut waits), Some(WAIT));
    noble.rank = 1;
    assert!(game.find_room(&noble).is_ok());
    let mut comes = enter((&mut game, &mut requests), 7, character(2, 1022)).await;
    assert_eq!(first_byte(&mut comes), Some(LOGIN));
}

#[tokio::test]
async fn a_rush_makes_clients_come_back() {
    let (mut game, mut requests) = game();
    game.started -= std::time::Duration::from_secs(60);
    let most = u32::try_from(FEW_ARRIVALS).unwrap();
    let mut coming: Vec<_> = (1..=most)
        .map(|id| arrive(&mut game, id.into(), &character(id, 1020)))
        .collect();
    assert!(coming.iter_mut().all(|inbox| inbox.try_recv().is_err()));

    // One of them waits for too long: the server cannot keep up.
    assert!(!game.is_rushed());
    let now = game.now();
    let first = game.arrivals.values_mut().next().unwrap();
    first.since = now - LATE - 1000;
    let late = character(most + 1, 1020);
    let mut waits = arrive(&mut game, 1001, &late);
    let told = waits.try_recv().unwrap();
    assert_eq!(told[0], WAIT);
    assert!((3..=8).contains(told.last().unwrap()));
    assert!(String::from_utf8_lossy(&told).contains(RUSH));
    assert!(waits.is_closed());
    assert_eq!(game.arrivals.len(), FEW_ARRIVALS);

    // Who is on the way already may connect again, and staff always comes in.
    let mut again = arrive(&mut game, 1002, &character(1, 1020));
    assert!(again.try_recv().is_err() && !again.is_closed());
    let mut staff = pass(&character(most + 2, 1020));
    staff.rank = kinetix_game::STAFF;
    let (outbox, _inbox) = mpsc::channel(16);
    game.handle(Command::Enter {
        session: SessionId(1003),
        pass: staff,
        outbox,
    });
    assert_eq!(game.arrivals.len(), FEW_ARRIVALS + 1);

    // Two came in: there is room for one more.
    answer(&mut game, &mut requests, character(1, 1020)).await;
    answer(&mut game, &mut requests, character(2, 1020)).await;
    let mut comes = arrive(&mut game, 1004, &late);
    assert!(comes.try_recv().is_err() && !comes.is_closed());

    // However fast they are read, there is a most.
    for id in 3000.. {
        if game.arrivals.len() == MOST_ARRIVALS {
            break;
        }
        for reading in game.arrivals.values_mut() {
            reading.since = u64::MAX;
        }
        arrive(&mut game, id.into(), &character(id, 1020));
    }
    let mut waits = arrive(&mut game, 9999, &character(9999, 1020));
    assert_eq!(first_byte(&mut waits), Some(WAIT));
}

#[tokio::test]
async fn a_client_that_stops_reading_is_let_go() {
    let (mut game, mut requests) = game();
    let slow = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let mut witness = enter((&mut game, &mut requests), 2, character(2, 1022)).await;
    witness.try_recv().unwrap();
    for _ in 0..16 {
        say(&mut game, 1, ClientMessage::Ping);
    }
    assert!(slow.is_closed());
    assert_eq!(game.clients.get().by_player.len(), 1);
    assert_eq!(first_byte(&mut witness), Some(REMOVED));
}

#[tokio::test]
async fn a_refused_step_puts_the_client_back() {
    let (mut game, mut requests) = game();
    let mut inbox = enter((&mut game, &mut requests), 1, character(1, 1039)).await;
    inbox.try_recv().unwrap();
    say(&mut game, 1, ClientMessage::Walk(Direction::East));
    assert_eq!(first_byte(&mut inbox), Some(SNAP_BACK));
}

const FROM_BAG: Spot = Spot::Window {
    window: 0,
    index: 0,
};

fn open_bag(session: u64, game: &mut Game) {
    let open = ClientMessage::UseItem {
        spot: Spot::Body(BACK),
        type_id: BAG,
        stack: 0,
        window: 0,
    };
    say(game, session, open);
}

fn move_coins(game: &mut Game, session: u64, from: Spot, to: Spot, count: u8) {
    let order = ClientMessage::MoveItem {
        from,
        type_id: COIN,
        stack: 1,
        to,
        count,
    };
    say(game, session, order);
}

fn drain(inbox: &mut Receiver<Vec<u8>>) -> Vec<u8> {
    std::iter::from_fn(|| inbox.try_recv().ok())
        .flatten()
        .collect()
}

#[tokio::test]
async fn players_exchange_items_and_are_saved_together() {
    let (mut game, mut requests) = game();
    let both = (&mut game, &mut requests);
    let mut first = enter(both, 1, character(1, 1020)).await;
    let mut second = enter((&mut game, &mut requests), 2, character(2, 1022)).await;
    drain(&mut first);
    drain(&mut second);

    open_bag(1, &mut game);
    assert_eq!(first_byte(&mut first), Some(WINDOW));
    let middle = Spot::Tile(Position::new(1021, 1020, 7));
    move_coins(&mut game, 1, FROM_BAG, middle, 20);
    assert_eq!(first_byte(&mut second), Some(ADDED));
    drain(&mut first);

    open_bag(2, &mut game);
    drain(&mut second);
    move_coins(&mut game, 2, middle, Spot::Body(0), 20);
    assert_eq!(first_byte(&mut first), Some(REMOVED));

    // One of them leaves: both are saved, in the same group.
    say(&mut game, 1, ClientMessage::Quit);
    let groups = saves(&mut requests);
    assert_eq!(groups.len(), 1);
    let kept: Vec<_> = groups[0]
        .iter()
        .map(|save| (save.character, coins(save), save.leaving))
        .collect();
    assert_eq!(kept, [(1, 30, true), (2, 70, false)]);

    // Afterwards the other has nothing pending with anyone.
    say(&mut game, 2, ClientMessage::Quit);
    let groups = saves(&mut requests);
    assert_eq!((groups.len(), groups[0].len()), (1, 1));
}

#[tokio::test]
async fn everyone_is_saved_from_time_to_time_and_at_the_end() {
    let (mut game, mut requests) = game();
    let both = (&mut game, &mut requests);
    let _first = enter(both, 1, character(1, 1020)).await;
    let _second = enter((&mut game, &mut requests), 2, character(2, 1022)).await;
    game.save_due(game.now());
    assert!(saves(&mut requests).is_empty());
    let later = game.now() + SAVE_EVERY;
    game.save_due(later);
    assert_eq!(saves(&mut requests).len(), 2);
    game.save_due(later);
    assert!(saves(&mut requests).is_empty());

    let (commands, inbox) = mpsc::channel(1);
    commands.send(Command::Shutdown).await.unwrap();
    game.run(inbox).await;
    let last = saves(&mut requests);
    assert_eq!(last.len(), 2);
    assert!(last.iter().flatten().all(|save| save.leaving));
}

/// Reading a character twice at once could bring back what it had before
/// playing in between.
#[tokio::test]
async fn two_logins_at_once_read_the_character_once() {
    let (mut game, mut requests) = game();
    let mut old = arrive(&mut game, 1, &character(1, 1020));
    let mut new = arrive(&mut game, 2, &character(1, 1020));
    assert!(old.try_recv().is_err() && old.is_closed());
    answer(&mut game, &mut requests, character(1, 1020)).await;
    assert_eq!(first_byte(&mut new), Some(LOGIN));
    assert!(requests.try_recv().is_err());
    assert!(game.loads.is_empty() && game.arrivals.is_empty());

    // What it is owed waits for it, even if nobody waited for a while.
    let mut away = arrive(&mut game, 4, &character(4, 1026));
    game.handle(Command::Leave {
        session: SessionId(4),
    });
    let owed = kinetix_game::Payment {
        character: 4,
        gold: 9,
        items: Vec::new(),
    };
    game.world.borrow_mut().keep_payment(owed);
    game.save_world();
    let Ok(Request::Load { reply, .. }) = requests.try_recv() else {
        panic!("a character is expected to be read");
    };
    while let Ok(request) = requests.try_recv() {
        let Request::Save(save) = request else {
            panic!("only a save is expected");
        };
        assert!(save.deliveries.is_empty());
    }
    assert_eq!(game.world.borrow_mut().take_payments().len(), 1);
    drop((away.try_recv(), reply));
    let lost = game.loads.join_next().await.unwrap();
    game.finish_load(lost);

    // Whoever leaves before the answer never enters.
    let _gone = arrive(&mut game, 3, &character(3, 1024));
    game.handle(Command::Leave {
        session: SessionId(3),
    });
    answer(&mut game, &mut requests, character(3, 1024)).await;
    assert_eq!(game.clients.get().by_player.len(), 1);
}

fn talk(speech: Speech, text: &str) -> ClientMessage {
    ClientMessage::Talk {
        speech,
        text: text.into(),
        aim: kinetix_core::SpellAim::Unsaid,
    }
}

/// Whether the text of the message appears in what a client got.
fn heard(inbox: &mut Receiver<Vec<u8>>, text: &str) -> bool {
    let bytes = drain(inbox);
    bytes
        .windows(text.len())
        .any(|part| part == text.as_bytes())
}

#[tokio::test]
async fn voices_reach_who_should_hear_them() {
    let (mut game, mut requests) = game();
    let mut inboxes = Vec::new();
    for (id, x) in [(1, 1005), (2, 1007), (3, 1036), (4, 1037)] {
        let mut character = character(id, x);
        character.premium_until = u32::MAX;
        let both = (&mut game, &mut requests);
        inboxes.push(enter(both, u64::from(id), character).await);
    }
    let mut who = |game: &mut Game, speech: Speech, text: &str| {
        for inbox in &mut inboxes {
            drain(inbox);
        }
        say(game, 1, talk(speech, text));
        let hears = |inbox: &mut Receiver<Vec<u8>>| heard(inbox, text);
        inboxes.iter_mut().map(hears).collect::<Vec<_>>()
    };
    let near = [true, true, false, false];
    assert_eq!(who(&mut game, Speech::Say, "hello"), near);
    let alone = [true, false, false, false];
    assert_eq!(who(&mut game, Speech::Whisper, "secret"), alone);
    let far = [true, true, true, false];
    assert_eq!(who(&mut game, Speech::Yell, "HELP"), far);

    // One more is allowed, then the player has to calm down.
    let private = Speech::Private("tester 4".into());
    let told = [false, false, false, true];
    assert_eq!(who(&mut game, private, "psst"), told);
    let nobody = [false; 4];
    assert_eq!(who(&mut game, Speech::Say, "again"), nobody);
}

/// The client warns of who came from another account not long ago.
#[tokio::test]
async fn what_a_sold_character_says_and_writes_tells_so() {
    let (mut game, mut requests) = game();
    let mut inbox = enter((&mut game, &mut requests), 1, character(1, 1005)).await;
    let mut said = |game: &mut Game, text: &str| {
        drain(&mut inbox);
        say(game, 1, talk(Speech::Say, text));
        let bytes = drain(&mut inbox);
        let name = b"Tester 1";
        let at = bytes.windows(name.len()).position(|part| part == name);
        bytes[at.unwrap() + name.len()]
    };
    assert_eq!(said(&mut game, "one"), 0);
    let lately = vec!["Tester 1".into()];
    game.world.borrow_mut().set_sold_lately(lately);
    assert_eq!(said(&mut game, "two"), 1);
    let world = game.world.borrow();
    assert!(world.was_sold_lately("Tester 1") && !world.was_sold_lately(""));
}

/// Each one is told whose an effect is, to fade those of others.
#[tokio::test]
async fn effects_tell_who_caused_them() {
    use kinetix_game::{Aim, Blow, Strike};
    let (mut game, mut requests) = game();
    let mut own = enter((&mut game, &mut requests), 1, character(1, 1005)).await;
    let mut other = enter((&mut game, &mut requests), 2, character(2, 1007)).await;
    drain(&mut own);
    drain(&mut other);
    let id = player(&game, 1);
    let place = Position::new(1006, 1020, 7);
    let strike = Strike {
        blow: Blow {
            effect: 7,
            ..Blow::default()
        },
        missile: 5,
        ..Strike::default()
    };
    let mut strikes = |game: &mut Game, by| {
        let mut world = game.world.borrow_mut();
        world.strike(by, Aim::Tile(place), &strike);
        drop(world);
        game.scripts.settle(game.now());
        game.let_go();
        game.flush();
        [&mut own, &mut other].map(|inbox| {
            let bytes = drain(inbox);
            let effect = bytes.windows(4).find(|part| part[..3] == [3, 7, 0]);
            effect.unwrap()[3]
        })
    };
    assert_eq!(strikes(&mut game, Some(id)), [1, 2]);
    assert_eq!(strikes(&mut game, None), [0, 0]);
}

#[tokio::test]
async fn free_accounts_and_beginners_speak_to_fewer() {
    let (mut game, mut requests) = game();
    let mut beginner = character(2, 1006);
    beginner.progress.experience = 0;
    let mut lapsed = character(1, 1005);
    lapsed.premium_until = 1;
    let mut free = enter((&mut game, &mut requests), 1, lapsed).await;
    let mut beginner = enter((&mut game, &mut requests), 2, beginner).await;
    for channel in [3, 7] {
        say(&mut game, 1, ClientMessage::OpenChannel(channel));
    }
    say(&mut game, 1, talk(Speech::Channel(3), "anyone?"));
    assert!(heard(&mut free, "level 20"));
    say(&mut game, 1, talk(Speech::Channel(7), "help me"));
    assert!(heard(&mut free, "help me"));
    say(&mut game, 1, talk(Speech::Yell, "hey"));
    assert!(heard(&mut free, "level 20"));
    drain(&mut beginner);
    say(&mut game, 2, talk(Speech::Private("Tester 1".into()), "hi"));
    assert!(heard(&mut beginner, "level 3") && !heard(&mut free, "hi"));
    say(&mut game, 2, ClientMessage::OpenPrivate("Tester 1".into()));
    assert!(heard(&mut beginner, "level 3"));
}

#[tokio::test]
async fn offers_are_told_among_those_with_a_vocation_or_without() {
    let (mut game, mut requests) = game();
    let mut knight = character(2, 1006);
    knight.progress.vocation = 4;
    let mut inboxes = Vec::new();
    for (session, mut who) in [(1, character(1, 1005)), (2, knight)] {
        who.premium_until = u32::MAX;
        inboxes.push(enter((&mut game, &mut requests), session, who).await);
        for channel in [5, 6] {
            say(&mut game, session, ClientMessage::OpenChannel(channel));
        }
    }
    let [beginner, knight] = &mut inboxes[..] else {
        unreachable!()
    };
    say(&mut game, 1, talk(Speech::Channel(5), "a club"));
    assert!(!heard(beginner, "a club") && !heard(knight, "a club"));
    say(&mut game, 1, talk(Speech::Channel(6), "a torch"));
    assert!(heard(beginner, "a torch") && !heard(knight, "a torch"));
    say(&mut game, 2, talk(Speech::Channel(5), "a sword"));
    assert!(heard(knight, "a sword") && !heard(beginner, "a sword"));

    // The channel of the beginners is over with the vocation.
    let id = player(&game, 1);
    let mut world = game.world.borrow_mut();
    let beginner_now = world.creature_mut(id).unwrap().player_mut().unwrap();
    beginner_now.vocation = 1;
    drop(world);
    say(&mut game, 1, talk(Speech::Channel(6), "a rope"));
    assert!(!heard(beginner, "a rope"));
}

#[tokio::test]
async fn leaving_does_not_end_being_muted() {
    let (mut game, mut requests) = game();
    let _inbox = enter((&mut game, &mut requests), 1, character(1, 1005)).await;
    for _ in 0..5 {
        say(&mut game, 1, talk(Speech::Say, "buy my sword"));
    }
    let id = player(&game, 1);
    let mut world = game.world.borrow_mut();
    let mut again = world.remove_creature(id).unwrap();
    again.player_mut().unwrap().voice = kinetix_game::Voice::default();
    let id = world.add_creature(again);
    drop(world);
    let now = game.now();
    let mut world = game.world.borrow_mut();
    assert!(world.voice_mut(id).unwrap().muted_for(now) > 0);
}

#[tokio::test]
async fn channels_are_for_who_opened_them() {
    let (mut game, mut requests) = game();
    let both = (&mut game, &mut requests);
    let mut speaker = character(1, 1005);
    speaker.premium_until = u32::MAX;
    let mut first = enter(both, 1, speaker).await;
    let mut second = enter((&mut game, &mut requests), 2, character(2, 1035)).await;
    let channel = Speech::Channel(3);
    say(&mut game, 1, ClientMessage::OpenChannel(3));
    drain(&mut first);
    drain(&mut second);
    say(&mut game, 1, talk(channel.clone(), "anyone?"));
    assert_eq!(first_byte(&mut first), Some(TALK));
    assert!(second.try_recv().is_err());

    say(&mut game, 2, ClientMessage::OpenChannel(3));
    drain(&mut second);
    say(&mut game, 1, talk(channel, "and now?"));
    assert_eq!(first_byte(&mut second), Some(TALK));

    say(&mut game, 1, talk(Speech::Private("Nobody".into()), "hi"));
    drain(&mut first);
    say(&mut game, 1, ClientMessage::OpenPrivate("Nobody".into()));
    assert_eq!(first_byte(&mut first), Some(NOTICE));
}

#[tokio::test]
async fn players_do_not_notice_who_of_the_staff_hides() {
    const TILE: u8 = 0x69;
    let (mut game, mut requests) = game();
    let mut keeper = character(1, 1020);
    keeper.rank = 4;
    let mut inboxes = Vec::new();
    for character in [keeper, character(2, 1022)] {
        let both = (&mut game, &mut requests);
        inboxes.push(enter(both, character.id.into(), character).await);
    }
    let [keeper, guest] = &mut inboxes[..] else {
        unreachable!()
    };
    let hide = |game: &Game, hidden| {
        let id = player(game, 1);
        game.world.borrow_mut().hide(id, hidden);
        game.scripts.settle(game.now());
    };
    drain(guest);
    hide(&game, true);
    game.flush();
    assert_eq!(first_byte(guest), Some(REMOVED));
    drain(keeper);

    // It walks and speaks, and nobody knows.
    say(&mut game, 1, ClientMessage::Walk(Direction::East));
    assert_eq!(first_byte(keeper), Some(MOVED));
    say(&mut game, 1, talk(Speech::Say, "boo"));
    say(&mut game, 1, ClientMessage::Turn(Direction::North));
    assert!(drain(guest).is_empty());
    let here = Speech::Private("Tester 1".into());
    say(&mut game, 2, talk(here, "are you there?"));
    assert!(heard(guest, "is not online"));
    assert!(!heard(keeper, "are you there?"));

    // What falls where it stands is counted by each as each sees it.
    let place = Position::new(1021, 1020, 7);
    let mut world = game.world.borrow_mut();
    let coin = world.create_item(COIN, 1).unwrap();
    world.lay_down(place, coin).unwrap();
    drop(world);
    game.scripts.settle(game.now());
    game.flush();
    assert_eq!(first_byte(guest), Some(TILE));
    assert_eq!(first_byte(keeper), Some(TILE));

    hide(&game, false);
    game.flush();
    assert_eq!(first_byte(guest), Some(ADDED));
}

#[tokio::test]
async fn tutors_keep_order_in_the_channel_of_help() {
    let (mut game, mut requests) = game();
    let mut tutor = character(1, 1005);
    tutor.rank = 2;
    let mut inboxes = Vec::new();
    for character in [tutor, character(2, 1035)] {
        let both = (&mut game, &mut requests);
        let session = character.id.into();
        inboxes.push(enter(both, session, character).await);
        say(&mut game, session, ClientMessage::OpenChannel(7));
    }
    let [tutor, guest] = &mut inboxes[..] else {
        unreachable!()
    };
    let help = Speech::Channel(7);
    say(&mut game, 2, talk(help.clone(), "!mute Tester 1"));
    assert!(heard(tutor, "!mute Tester 1"), "only words for a player");
    say(&mut game, 1, talk(help.clone(), "!mute tester 2"));
    let news = "Tester 2 has been muted by Tester 1";
    assert!(heard(tutor, news) && heard(guest, news));
    say(&mut game, 2, talk(help.clone(), "why?"));
    assert!(!heard(tutor, "why?") && heard(guest, "You are muted from the Help channel"));
    say(&mut game, 1, talk(help.clone(), "!unmute Tester 2"));
    say(&mut game, 2, talk(help, "thank you"));
    assert!(heard(tutor, "thank you"));
}

/// Any client can ask for red letters, and nobody loses the game over it.
#[tokio::test]
async fn only_the_staff_speaks_in_red() {
    const TO_ALL: u8 = 13;
    const IN_CHANNEL: u8 = 7;
    const RED_IN_CHANNEL: u8 = 14;
    let (mut game, mut requests) = game();
    let mut keeper = character(1, 1005);
    keeper.rank = 4;
    let mut keeper = enter((&mut game, &mut requests), 1, keeper).await;
    let mut guest = enter((&mut game, &mut requests), 2, character(2, 1035)).await;
    for session in [1, 2] {
        say(&mut game, session, ClientMessage::OpenChannel(7));
    }
    let said = |inbox: &mut Receiver<Vec<u8>>, name: &str, how: &[u8], text: &str| {
        let bytes = drain(inbox);
        let size = |text: &str| u16::try_from(text.len()).unwrap().to_le_bytes();
        // Who, that it is no trial, the level, how and what.
        let start = [&size(name)[..], name.as_bytes(), &[0]].concat();
        let end = [how, &size(text), text.as_bytes()].concat();
        let long = start.len() + 2 + end.len();
        bytes
            .windows(long)
            .any(|part| part.starts_with(&start) && part.ends_with(&end))
    };
    drain(&mut keeper);
    drain(&mut guest);
    say(&mut game, 1, talk(Speech::Broadcast, "restart soon"));
    for inbox in [&mut keeper, &mut guest] {
        assert!(said(inbox, "Tester 1", &[TO_ALL], "restart soon"));
    }
    say(&mut game, 1, talk(Speech::RedChannel(7), "be kind"));
    for inbox in [&mut keeper, &mut guest] {
        assert!(said(inbox, "Tester 1", &[RED_IN_CHANNEL, 7, 0], "be kind"));
    }

    say(&mut game, 2, talk(Speech::Broadcast, "free coins"));
    assert!(!heard(&mut keeper, "free coins") && !heard(&mut guest, "free coins"));
    say(&mut game, 2, talk(Speech::RedChannel(7), "hello"));
    for inbox in [&mut keeper, &mut guest] {
        assert!(said(inbox, "Tester 2", &[IN_CHANNEL, 7, 0], "hello"));
    }
    // A channel that is not open stays closed.
    say(&mut game, 2, talk(Speech::RedChannel(3), "psst"));
    assert!(!heard(&mut guest, "psst") && !guest.is_closed());
}

#[tokio::test]
async fn silence_and_closing_reach_the_clients() {
    let (mut game, mut requests) = game();
    let mut keeper = character(1, 1020);
    keeper.rank = 4;
    let mut keeper = enter((&mut game, &mut requests), 1, keeper).await;
    let mut guest = enter((&mut game, &mut requests), 2, character(2, 1022)).await;
    let id = player(&game, 2);
    let mut world = game.world.borrow_mut();
    assert!(world.silence(id, kinetix_game::Silence::Everywhere, 60));
    drop(world);
    say(&mut game, 2, talk(Speech::Say, "listen"));
    assert!(!heard(&mut keeper, "listen") && heard(&mut guest, "You are muted for"));
    // It may still ask the staff why.
    let private = Speech::Private("Tester 1".into());
    say(&mut game, 2, talk(private, "why me?"));
    assert!(heard(&mut keeper, "why me?"));

    let mut world = game.world.borrow_mut();
    world.set_gate(kinetix_game::Gate::Closed);
    drop(world);
    assert!(game.meet_demands());
    game.flush();
    drain(&mut guest);
    assert!(guest.is_closed() && !keeper.is_closed());
    // The silence goes with the character.
    let saved = saves(&mut requests).concat();
    let saved = saved.iter().find(|save| save.character == 2).unwrap();
    assert!(!saved.data.is_empty());
    let mut late = arrive(&mut game, 3, &character(3, 1025));
    assert_eq!(first_byte(&mut late), Some(REFUSED));

    game.world.borrow_mut().demand(Demand::Shutdown);
    assert!(!game.meet_demands());
}

/// The first leads the Knights, and the second is one of them.
fn found_knights(game: &Game) {
    let rank = |level: u8| GuildRank {
        id: level.into(),
        name: "Rank".into(),
        level,
        goal: None,
    };
    let member = |rank| GuildMember {
        rank,
        ..GuildMember::default()
    };
    let guild = GuildRecord {
        id: 5,
        name: "Knights".into(),
        motto: "Meet at noon".into(),
        ranks: vec![rank(3), rank(1)],
        members: [(1, member(3)), (2, member(1))].into(),
        ..GuildRecord::default()
    };
    game.world.borrow_mut().load_guilds(GuildBook {
        guilds: vec![guild],
        ..GuildBook::default()
    });
}

#[tokio::test]
async fn who_leaves_a_guild_loses_its_channel_at_once() {
    let (mut game, mut requests) = game();
    found_knights(&game);
    let mut leader = enter((&mut game, &mut requests), 1, character(1, 1005)).await;
    let mut member = enter((&mut game, &mut requests), 2, character(2, 1035)).await;
    let mut other = enter((&mut game, &mut requests), 3, character(3, 1036)).await;
    for inbox in [&mut leader, &mut member, &mut other] {
        drain(inbox);
    }
    game.world.borrow_mut().dismiss_from_guild(2).unwrap();
    game.world
        .borrow_mut()
        .join_guild(player(&game, 3), 5, 1)
        .unwrap();
    game.scripts.settle(game.now());
    game.flush();
    let bytes = drain(&mut member);
    assert!(bytes.windows(3).any(|bytes| bytes == [0xB3, 0, 0]));
    let bytes = drain(&mut leader);
    for told in [news(0, 2, 1), news(0, 3, 0)] {
        assert!(bytes.windows(told.len()).any(|bytes| bytes == told));
    }
    let bytes = drain(&mut other);
    assert!(tells(&bytes, "Knights") && tells(&bytes, "Meet at noon"));
}

#[tokio::test]
async fn a_guild_has_its_own_channel_message_and_bank() {
    const EDITOR: u8 = 0xAE;
    const OPENED: u8 = 0xAC;
    let (mut game, mut requests) = game();
    found_knights(&game);
    let both = (&mut game, &mut requests);
    let mut leader = enter(both, 1, character(1, 1005)).await;
    let mut member = enter((&mut game, &mut requests), 2, character(2, 1035)).await;
    let mut other = enter((&mut game, &mut requests), 3, character(3, 1036)).await;
    // It opens by itself, with the message.
    let bytes = received(&mut member);
    assert!(bytes.contains(&OPENED) && tells(&bytes, "Knights"));
    assert!(tells(&bytes, "Tester 1"), "who was there already");
    assert!(tells(&bytes, "Guild message") && tells(&bytes, "Meet at noon"));
    let come = news(0, 2, 0);
    let bytes = received(&mut leader);
    assert!(bytes.windows(come.len()).any(|bytes| bytes == come));
    // The message is not repeated for who only opens the channel again.
    say(&mut game, 2, ClientMessage::CloseChannel(0));
    say(&mut game, 2, ClientMessage::OpenChannel(0));
    let bytes = received(&mut member);
    assert!(tells(&bytes, "Knights") && !tells(&bytes, "Meet at noon"));
    say(&mut game, 3, ClientMessage::OpenChannel(0));
    assert!(!tells(&received(&mut other), "Knights"));
    drain(&mut leader);

    say(&mut game, 1, talk(Speech::Channel(0), "to arms"));
    let bytes = received(&mut member);
    // In orange, as the leader speaks.
    let end = [8, 0, 0, 7, 0, b't', b'o'];
    assert!(bytes.windows(end.len()).any(|bytes| bytes == end));
    assert!(!tells(&received(&mut other), "to arms"));

    // Who answers for the guild may bring someone from outside.
    let invite = |comes| ClientMessage::InviteToChannel {
        number: 0,
        name: "Tester 3".into(),
        comes,
    };
    say(&mut game, 2, invite(true));
    say(&mut game, 3, ClientMessage::OpenChannel(0));
    assert!(!tells(&drain(&mut other), "Knights"));
    say(&mut game, 1, invite(true));
    say(&mut game, 3, ClientMessage::OpenChannel(0));
    assert!(tells(&drain(&mut other), "Knights"));
    say(&mut game, 1, talk(Speech::Channel(0), "welcome"));
    assert!(heard(&mut other, "welcome") && heard(&mut member, "welcome"));
    say(&mut game, 1, invite(false));
    assert!(drain(&mut other).starts_with(&[0xB3, 0, 0]));
    assert!(drain(&mut member).ends_with(&news(0, 3, 3)));

    drain(&mut leader);
    say(&mut game, 2, ClientMessage::AskMotto);
    assert_eq!(first_byte(&mut member), None);
    say(&mut game, 1, ClientMessage::AskMotto);
    assert_eq!(first_byte(&mut leader), Some(EDITOR));
    say(&mut game, 1, ClientMessage::WriteMotto("Run".into()));
    assert!(tells(&received(&mut member), "Run"));

    // Gold goes from one bank to the other in the same save.
    let id = player(&game, 2);
    game.world.borrow_mut().set_bank(id, 70);
    game.world.borrow_mut().give_to_guild(id, 30).unwrap();
    say(&mut game, 1, ClientMessage::Quit);
    let asked = std::iter::from_fn(|| requests.try_recv().ok());
    let save = asked.filter_map(|request| match request {
        Request::Save(save) if !save.guilds.is_empty() => Some(save),
        _ => None,
    });
    let save = save.last().unwrap();
    let banks: Vec<_> = save.characters.iter().map(|it| it.progress.bank).collect();
    assert_eq!(banks, [0, 40]);
    let bank = GuildChange::Bank { guild: 5, gold: 30 };
    let motto = GuildChange::Motto {
        guild: 5,
        text: "Run".into(),
    };
    let [first, GuildChange::News { news, .. }, last] = &save.guilds[..] else {
        panic!("{:?}", save.guilds);
    };
    assert_eq!((first, last), (&motto, &bank));
    assert_eq!((&*news.who, news.gold), ("Tester 2", 30));
}

/// Someone came to a channel, or left it.
fn news(channel: u8, who: u8, what: u8) -> Vec<u8> {
    let name = format!("Tester {who}");
    [&[0xF3, channel, 0, 8, 0], name.as_bytes(), &[what]].concat()
}

/// Answers a search for a character that is not in the world.
fn known(tenant: Tenant) -> Known {
    Known {
        tenant,
        vocation: 4,
        experience: 4_200,
    }
}

async fn find(game: &mut Game, requests: &mut Requests, id: u32) {
    let reply = loop {
        if let Request::Find { reply, .. } = requests.recv().await.unwrap() {
            break reply;
        }
    };
    let found = Tenant {
        character: id,
        account: id,
        name: format!("Tester {id}").into(),
    };
    reply.send(Ok(Some(known(found)))).unwrap();
    let found = tokio::select! {
        Some(found) = game.finds.join_next() => found,
        Some(found) = game.seeks.join_next() => found,
    };
    game.finish_find(found);
    game.flush();
}

/// Everything asked to be saved so far.
fn whole_saves(requests: &mut Requests) -> Vec<Save> {
    let asked = std::iter::from_fn(|| requests.try_recv().ok());
    asked
        .filter_map(|request| match request {
            Request::Save(save) => Some(save),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_letter_reaches_who_is_away_along_with_who_sent_it() {
    let (mut game, mut requests) = game();
    let mut sender = character(1, 1001);
    let mut text = Attributes::default();
    text.set(Attributes::TEXT, Attribute::Text("Tester 2\nhi".into()));
    let mut letter = item(1, 3, ItemPlace::Body(6), LETTER, 1);
    letter.attributes = Some(Box::new(text));
    sender.items.push(letter);
    let _inbox = enter((&mut game, &mut requests), 1, sender).await;
    let post = ClientMessage::MoveItem {
        from: Spot::Body(6),
        type_id: LETTER,
        stack: 0,
        to: Spot::Tile(MAILBOX_AT),
        count: 1,
    };
    say(&mut game, 1, post);
    game.collect_mail();
    find(&mut game, &mut requests, 2).await;
    let saves = whole_saves(&mut requests);
    let [save] = &*saves else {
        panic!("one save is expected: {saves:?}");
    };
    let [delivery] = &*save.deliveries else {
        panic!("one delivery is expected: {:?}", save.deliveries);
    };
    assert_eq!((delivery.character, delivery.gold), (2, 0));
    assert_eq!(delivery.items[0].type_id, LETTER + 1);
    assert_eq!(delivery.items[0].id, number(1, 3));
    // The one who sent it is saved without it.
    let mut left = save.characters.iter().flat_map(|it| &it.items);
    assert_eq!(save.characters.len(), 1);
    assert!(left.all(|item| item.id != number(1, 3)));
}

#[tokio::test]
async fn gold_reaches_the_bank_of_who_is_away() {
    let (mut game, mut requests) = game();
    let _inbox = enter((&mut game, &mut requests), 1, resident(1)).await;
    let id = game.players[&SessionId(1)];
    assert!(!game.world.borrow_mut().seek_name(id, "  "));
    assert!(game.world.borrow_mut().seek_name(id, " tester 2 "));
    game.collect_names();
    find(&mut game, &mut requests, 2).await;
    assert!(game.seeking.is_empty());

    let mut world = game.world.borrow_mut();
    assert!(world.send_money(id, 2, 4, 1_001).is_err());
    assert!(world.send_money(id, 2, 4, 0).is_err());
    assert!(world.send_money(id, 2, 0, 10).is_err(), "no vocation yet");
    assert!(world.send_money(id, 1, 4, 10).is_err(), "to oneself");
    assert_eq!(world.bank(id), 1_000);
    world.send_money(id, 2, 4, 300).unwrap();
    drop(world);
    whole_saves(&mut requests);
    game.save(id, false);
    let saves = whole_saves(&mut requests);
    let [save] = &*saves else {
        panic!("one save is expected: {saves:?}");
    };
    // Both sides in one go.
    let [delivery] = &*save.deliveries else {
        panic!("one delivery is expected: {:?}", save.deliveries);
    };
    assert_eq!((delivery.character, delivery.gold), (2, 300));
    assert_eq!(save.characters[0].progress.bank, 700);
}

fn resident(id: u32) -> Character {
    let mut character = character(id, 1020);
    character.premium_until = u32::MAX;
    character.progress.vocation = 4;
    character.progress.bank = 1_000;
    character
}

#[tokio::test]
async fn houses_are_auctioned_given_and_saved() {
    const RESULT: u8 = 0xC3;
    const LIMITS: u8 = 0xC6;
    const LIST: u8 = 0xC7;
    let (mut game, mut requests) = game();
    let house = HOUSE_IN_CLIENT;
    let act = ClientMessage::House;
    let mut first = enter((&mut game, &mut requests), 1, resident(1)).await;
    let mut second = enter((&mut game, &mut requests), 2, resident(2)).await;
    let limits = [LIMITS, 0, 0, 0, 0, 0, 0, 0, 3, 3, 1, 0, 1, 0, 40, 0, 0, 0];
    let entrance = drain(&mut first);
    assert!(entrance.windows(limits.len()).any(|part| part == limits));

    say(&mut game, 1, act(HouseAction::Bid { house, limit: 500 }));
    let bytes = received(&mut first);
    assert!(bytes.starts_with(&[RESULT, 40, 0, 0, 0, 1, 0, 0]));
    assert!(bytes.contains(&LIST));
    // Someone else offers more and the first one gets everything back.
    say(&mut game, 2, act(HouseAction::Bid { house, limit: 600 }));
    drain(&mut second);
    say(&mut game, 1, act(HouseAction::Bid { house, limit: 550 }));
    let bytes = received(&mut first);
    let outbid = [RESULT, 40, 0, 0, 0, 1, 0, 1];
    assert!(bytes.windows(8).any(|part| part == outbid), "{bytes:?}");
    let banks = [1, 2].map(|session| {
        let id = player(&game, session);
        game.world.borrow().bank(id)
    });
    assert_eq!(banks, [1_000, 390]);

    // The one who pays is saved in the same go as the house.
    whole_saves(&mut requests);
    say(&mut game, 1, ClientMessage::Quit);
    let saves = whole_saves(&mut requests);
    let save = saves.iter().find(|save| !save.houses.is_empty()).unwrap();
    let mut banks: Vec<_> = save.characters.iter().map(|it| it.progress.bank).collect();
    banks.sort_unstable();
    assert_eq!(banks, [390, 1_000]);
    let offer = save.houses[0].record.offer.as_ref().unwrap();
    assert_eq!((offer.by.character, offer.price), (2, 550));

    // An owner gives it to someone who is away.
    let owner = Tenant {
        character: 2,
        account: 2,
        name: "Tester 2".into(),
    };
    game.world.borrow_mut().set_house_owner(HOUSE, Some(owner));
    drain(&mut second);
    let date = u32::try_from(unix_time()).unwrap() + 3 * 24 * 60 * 60;
    let transfer = HouseAction::Transfer {
        house,
        date,
        to: "Tester 1".into(),
        price: 5,
    };
    say(&mut game, 2, act(transfer));
    find(&mut game, &mut requests, 1).await;
    let bytes = received(&mut second);
    assert!(
        bytes
            .windows(7)
            .any(|part| part[..6] == [RESULT, 40, 0, 0, 0, 3])
    );
    let world = game.world.borrow();
    let offer = world.house(HOUSE).unwrap().record().offer.clone();
    assert_eq!(offer.map(|offer| offer.by.character), Some(1));
}

#[tokio::test]
async fn windows_follow_what_happens_inside() {
    let (mut game, mut requests) = game();
    let both = (&mut game, &mut requests);
    let mut inbox = enter(both, 1, character(1, 1020)).await;
    drain(&mut inbox);
    open_bag(1, &mut game);
    let frame = inbox.try_recv().unwrap();
    assert_eq!(frame[0], WINDOW);
    let inside = Spot::Window {
        window: 0,
        index: 255,
    };
    move_coins(&mut game, 1, FROM_BAG, inside, 20);
    let frame = inbox.try_recv().unwrap();
    assert!(frame.contains(&PUT_IN_WINDOW));
    open_bag(1, &mut game);
    assert_eq!(first_byte(&mut inbox), Some(WINDOW_CLOSED));
}

/// A script opens a chest once for each player, remembers who opened it and
/// greets who arrives.
#[tokio::test]
async fn scripts_answer_players_and_are_saved_with_them() {
    let (mut game, mut requests) = game();
    game.scripts
        .run(
            "chest",
            r#"
            on.login(function(player) player:message("Welcome!") end)
            on.say { words = "!where", run = function(player) player:message("Here.") end }
            on.use { type = 102, run = function(use)
                local player = use.player
                if player:data("opened") then
                    player:message("Empty.")
                    return true
                end
                player:set_data("opened", true)
                world.set_data("chests", (world.data("chests") or 0) + 1)
                world.effect(player:position(), 3)
                player:give(101, 5)
                return true
            end }
            "#,
        )
        .unwrap();
    let both = (&mut game, &mut requests);
    let mut inbox = enter(both, 1, character(1, 1020)).await;
    assert!(heard(&mut inbox, "Welcome!"));
    let mut witness = enter((&mut game, &mut requests), 2, character(2, 1022)).await;
    drain(&mut witness);

    open_bag(1, &mut game);
    // It is of nobody, so that no client fades it.
    let effect = [0x83, 0xFC, 3, 0xFC, 3, 7, 3, 3, 0, 0, 0];
    let seen = |bytes: &[u8]| bytes.windows(effect.len()).any(|part| part == effect);
    assert!(seen(&drain(&mut inbox)) && seen(&drain(&mut witness)));
    open_bag(1, &mut game);
    assert!(!heard(&mut witness, "Here."));
    say(&mut game, 1, talk(Speech::Say, "!where"));
    assert!(heard(&mut inbox, "Here."));
    assert!(witness.try_recv().is_err());

    say(&mut game, 1, ClientMessage::Quit);
    let mut saved = None;
    while let Ok(request) = requests.try_recv() {
        if let Request::Save(save) = request {
            saved = Some(save);
        }
    }
    let saved = saved.unwrap();
    assert_eq!(coins(&saved.characters[0]), 55);
    let opened = [("opened".to_owned(), Some(Data::Flag(true)))];
    assert_eq!(saved.characters[0].data, opened);
    assert_eq!(saved.world, [("chests".to_owned(), Some(Data::Whole(1)))]);
}

/// Every message a client got since the last look, all together.
fn received(inbox: &mut Receiver<Vec<u8>>) -> Vec<u8> {
    std::iter::from_fn(|| inbox.try_recv().ok())
        .flatten()
        .collect()
}

fn tells(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|part| part == text.as_bytes())
}

/// A rat that dies with one hit, next to the first player.
fn rat(game: &Game, health: u32) -> CreatureId {
    let mut world = game.world.borrow_mut();
    world.define_monster(kinetix_game::MonsterKind {
        name: "Rat".into(),
        description: "a rat".into(),
        max_health: health,
        experience: 5,
        ..kinetix_game::MonsterKind::default()
    });
    let place = Position::new(1021, 1020, 7);
    world.create_monster("Rat", place, None, true).unwrap()
}

fn player(game: &Game, session: u64) -> CreatureId {
    game.players[&SessionId(session)]
}

fn blow(game: &mut Game, id: CreatureId, by: CreatureId, amount: u32) {
    marked_blow(game, (id, by), amount, kinetix_game::Mark::default());
}

fn marked_blow(
    game: &mut Game,
    (id, by): (CreatureId, CreatureId),
    amount: u32,
    mark: kinetix_game::Mark,
) {
    let parts = [
        (kinetix_core::Element::Physical, amount),
        Default::default(),
    ];
    game.world
        .borrow_mut()
        .finish_wound(id, parts, Some(by), mark);
    game.scripts.settle(game.now());
    game.let_go();
    game.flush();
}

#[tokio::test]
async fn hunting_is_told_to_all_who_see_it() {
    const HEALTH: u8 = 0x8C;
    let (mut game, mut requests) = game();
    let mut hunter = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let mut other = enter((&mut game, &mut requests), 2, character(2, 1022)).await;
    let rat = rat(&game, 20);
    let number = game.world.borrow().creature(rat).unwrap().number();
    say(&mut game, 1, ClientMessage::Attack(number));
    let (hunter_id, rat_number) = (player(&game, 1), number.to_le_bytes());
    let target = game.world.borrow().creature(hunter_id).unwrap().target();
    assert_eq!(target, Some(rat));
    received(&mut hunter);
    received(&mut other);

    blow(&mut game, rat, hunter_id, 5);
    let (mine, theirs) = (received(&mut hunter), received(&mut other));
    let health = [&[HEALTH][..], &rat_number, &[75]].concat();
    assert!(mine.windows(6).any(|part| part == health));
    assert!(theirs.windows(6).any(|part| part == health));
    assert!(tells(&mine, "A rat loses 5 hitpoints due to your attack."));
    let text = "A rat loses 5 hitpoints due to an attack by Tester 1.";
    assert!(tells(&theirs, text));

    let mark = kinetix_game::Mark {
        critical: true,
        onslaught: true,
        charm: Some(kinetix_game::Charm::SavageBlow),
        ..kinetix_game::Mark::default()
    };
    marked_blow(&mut game, (rat, hunter_id), 1, mark);
    let text = "A rat loses 1 hitpoint due to your critical attack. (savage blow charm, Onslaught)";
    assert!(tells(&received(&mut hunter), text));
    received(&mut other);
    let feat = kinetix_game::Feat::Level(9);
    game.world.borrow_mut().celebrate_feat(hunter_id, feat);
    game.scripts.settle(game.now());
    game.flush();
    let banner = |bytes: &[u8]| bytes.windows(4).any(|part| part == [0x75, 4, 9, 0]);
    assert!(banner(&received(&mut hunter)) && !banner(&received(&mut other)));

    blow(&mut game, rat, hunter_id, 50);
    assert!(tells(
        &received(&mut hunter),
        "You gained 5 experience points."
    ));
    assert!(tells(
        &received(&mut other),
        "Tester 1 gained 5 experience points."
    ));
    assert!(game.world.borrow().creature(rat).is_none());
}

#[tokio::test]
async fn only_otclient_is_told_what_only_it_can_show() {
    use kinetix_protocol::ExtendedRequest::{Bonuses, Hello, Unknown};
    const EXTENDED: u8 = 0x32;
    let (mut game, mut requests) = game();
    let mut hunter = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let (rat, id) = (rat(&game, 5_000), player(&game, 1));
    received(&mut hunter);
    let ask = |game: &mut Game, request| {
        say(game, 1, ClientMessage::Extended(request));
        game.flush();
    };
    let zapped = |game: &mut Game| {
        let zap = kinetix_game::Mark {
            charm: Some(kinetix_game::Charm::Zap),
            ..kinetix_game::Mark::default()
        };
        marked_blow(game, (rat, id), 7, zap);
        let next = game.world.borrow().now() + 1_100;
        let mut world = game.world.borrow_mut();
        while let Some(due) = world.next_due_at().filter(|&due| due <= next) {
            world.take_due(due);
        }
        drop(world);
        game.scripts.settle(next);
        game.flush();
    };
    let has = |bytes: &[u8], number: u8| bytes.windows(2).any(|part| part == [EXTENDED, number]);
    // The official client would take these for something else.
    ask(&mut game, Bonuses);
    ask(&mut game, Unknown(1));
    zapped(&mut game);
    let told = received(&mut hunter);
    assert!(!tells(&told, "C\tZap") && !has(&told, 232));

    ask(&mut game, Hello);
    let hello = received(&mut hunter);
    assert_eq!(hello[..4], [EXTENDED, 0, 0, 0]);
    // Along with whether guilds are run here.
    assert_eq!(hello[4..6], [EXTENDED, 233]);
    ask(&mut game, Hello);
    assert_eq!(received(&mut hunter), [0; 0], "said once");
    zapped(&mut game);
    assert!(tells(&received(&mut hunter), "C\tZap\t0\t7"));
    ask(&mut game, Bonuses);
    assert_eq!(received(&mut hunter), [EXTENDED, 232, 0, 0]);
    ask(&mut game, Bonuses);
    assert_eq!(received(&mut hunter), [0; 0], "not so often");
}

fn holds(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|it| it == part)
}

#[tokio::test]
async fn analysers_and_the_action_bar_hear_what_they_need() {
    let (mut game, mut requests) = game();
    let mut hunter = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let mut other = enter((&mut game, &mut requests), 2, character(2, 1022)).await;
    let (rat, id) = (rat(&game, 20), player(&game, 1));
    let number = game.world.borrow().creature(rat).unwrap().number();
    let owner = game.world.borrow().creature(id).unwrap().number();
    game.scripts.settle(game.now());
    game.flush();
    received(&mut hunter);
    received(&mut other);

    // Whoever serves is shown as such at once, to each in its own way.
    game.world.borrow_mut().set_master(rat, Some(id));
    game.scripts.settle(game.now());
    game.flush();
    let served = [&[0x95][..], &number.to_le_bytes()].concat();
    let own = [&served[..], &[3], &owner.to_le_bytes()].concat();
    assert!(holds(&received(&mut hunter), &own));
    assert!(holds(&received(&mut other), &[&served[..], &[4]].concat()));
    game.world.borrow_mut().set_master(rat, None);
    game.scripts.settle(game.now());
    game.flush();
    let free = [&served[..], &[1]].concat();
    assert!(holds(&received(&mut hunter), &free));
    assert!(holds(&received(&mut other), &free));

    // The rest is only for the one it is about.
    let experience =
        |raw: i64, total: i64| [&[0xAF][..], &raw.to_le_bytes(), &total.to_le_bytes()].concat();
    blow(&mut game, rat, id, 50);
    assert!(holds(&received(&mut hunter), &experience(5, 5)));
    assert!(!holds(&received(&mut other), &experience(5, 5)));
    game.world.borrow_mut().take_experience(id, 2);
    game.scripts.settle(game.now());
    game.flush();
    assert!(holds(&received(&mut hunter), &experience(0, -2)));

    let mut order = kinetix_game::UseOrder {
        spot: Spot::Body(0),
        stack: 0,
        type_id: 1,
        on: kinetix_game::UseOn::Creature(rat),
    };
    let waits = [0xA6, 0xE8, 3, 0, 0];
    game.world.borrow_mut().note_use(id, &order, 1);
    game.scripts.settle(game.now());
    game.flush();
    assert!(holds(&received(&mut hunter), &waits));
    assert!(!holds(&received(&mut other), &waits));
    order.on = kinetix_game::UseOn::Itself { window: 0 };
    game.world.borrow_mut().note_use(id, &order, 1);
    game.scripts.settle(game.now());
    game.flush();
    assert!(!received(&mut hunter).contains(&0xA6), "only on something");
}

#[tokio::test]
async fn a_player_dies_and_comes_back() {
    // Without blessings, a redemption can undo part of it.
    const DEAD: [u8; 4] = [0x28, 0, 100, 1];
    let (mut game, mut requests) = game();
    let mut hunter = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let (rat, id) = (rat(&game, 20), player(&game, 1));
    received(&mut hunter);
    blow(&mut game, id, rat, 10_000);
    let told = received(&mut hunter);
    assert!(told.windows(4).any(|part| part == DEAD));
    assert!(tells(&told, "due to an attack by a rat."));
    assert!(game.world.borrow().creature(id).is_none());
    let saved = saves(&mut requests).pop().unwrap().pop().unwrap();
    assert!(saved.leaving && saved.progress.health > 100);

    // Only once the player has read it does the client go away.
    say(&mut game, 1, ClientMessage::Walk(Direction::East));
    assert!(!hunter.is_closed());
    say(&mut game, 1, ClientMessage::ComeBack);
    assert_eq!(first_byte(&mut hunter), Some(SESSION_END));
    assert!(hunter.is_closed());
}

#[tokio::test]
async fn nobody_escapes_a_fight_by_leaving() {
    let (mut game, mut requests) = game();
    let mut hunter = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let id = player(&game, 1);
    let fight = kinetix_game::Affliction::simple(kinetix_game::Ailment::InFight, Some(60_000));
    game.world.borrow_mut().afflict(id, &fight, None);
    received(&mut hunter);
    say(&mut game, 1, ClientMessage::Quit);
    assert!(tells(&received(&mut hunter), "You may not logout"));
    game.handle(Command::Leave {
        session: SessionId(1),
    });
    game.let_go();
    assert!(game.world.borrow().creature(id).is_some());

    // The same player comes back as it was; another of the account does not.
    let mut again = arrive(&mut game, 2, &character(1, 1020));
    assert_eq!(first_byte(&mut again), Some(LOGIN));
    assert_eq!(player(&game, 2), id);
    game.handle(Command::Leave {
        session: SessionId(2),
    });
    game.world
        .borrow_mut()
        .cure(id, kinetix_game::Ailment::InFight);
    game.let_go();
    assert!(game.world.borrow().creature(id).is_none());
}

#[tokio::test]
async fn what_was_going_on_goes_on_after_a_new_login() {
    use kinetix_game::{Affliction, Ailment, Dose, Work};
    let (mut game, mut requests) = game();
    let _first = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let id = player(&game, 1);
    let poison = Affliction {
        work: Work::Damage {
            dose: Dose::Rounds(vec![5, 4, 3]),
            every_ms: 60_000,
            delayed: true,
        },
        ..Affliction::simple(Ailment::Poison, None)
    };
    {
        let mut world = game.world.borrow_mut();
        assert!(world.afflict(id, &poison, None));
        assert!(world.afflict(id, &Affliction::simple(Ailment::Haste, Some(90_000)), None));
        world.set_blessing(id, 3, 2);
        world.add_experience(id, 1_000);
    }
    say(&mut game, 1, ClientMessage::Quit);
    let saved = saves(&mut requests).pop().unwrap().pop().unwrap();
    assert_eq!(saved.progress.experience, 5_200);
    assert_eq!(saved.progress.blessings, [0, 0, 2, 0, 0, 0, 0, 0]);
    let back = Character {
        progress: saved.progress,
        ..character(1, 1020)
    };
    let _second = enter((&mut game, &mut requests), 2, back).await;
    let world = game.world.borrow();
    let kept = world.lasting_conditions(player(&game, 2));
    let kinds: Vec<_> = kept.iter().map(|condition| condition.kind).collect();
    assert_eq!(kinds, [Ailment::Poison, Ailment::Haste]);
    assert_eq!(kept[0].work, poison.work);
}

#[tokio::test]
async fn what_the_market_deals_is_saved_in_one_go() {
    const MARKET: u8 = 0xF6;
    const DETAILS: u8 = 0xF8;
    const OFFERS: u8 = 0xF9;
    const LEFT: u8 = 0xF7;
    let (mut game, mut requests) = game();
    let mut boxes = Vec::new();
    for id in [1, 2] {
        let mut trader = character(id, 1020);
        trader.progress.position =
            Position::new(1018 + 2 * u16::try_from(id).unwrap() - 1, 1006, 7);
        trader.premium_until = u32::MAX;
        trader.progress.bank = 1_000;
        let kept = ItemPlace::Kept(ItemPlace::INBOX);
        trader.items.push(item(id, 3, kept, COIN, 80));
        boxes.push(enter((&mut game, &mut requests), u64::from(id), trader).await);
        let trader = player(&game, id.into());
        game.world.borrow_mut().enter_market(trader).unwrap();
        game.flush();
    }
    let [first, second] = &mut *boxes else {
        panic!("two boxes")
    };
    // One pile of coins in the inbox: 80 for sale.
    let [low, high] = COIN.to_le_bytes();
    let opened = [MARKET, 0, 1, 0, low, high, 80, 0];
    assert!(drain(first).windows(opened.len()).any(|it| it == opened));
    drain(second);
    whole_saves(&mut requests);

    let ware = Ware {
        type_id: COIN,
        tier: None,
    };
    let offer = MarketAction::Offer {
        sells: true,
        ware,
        amount: 50,
        price: 2,
        anonymous: false,
    };
    say(&mut game, 1, ClientMessage::Market(offer));
    let bytes = received(first);
    assert!(
        [MARKET, DETAILS, OFFERS]
            .iter()
            .all(|it| bytes.contains(it))
    );
    let key = game.world.borrow().offers_of(1).next().unwrap().key;
    let accept = MarketAction::Accept {
        offer: OfferId {
            time: key.ends_at,
            number: key.number,
        },
        amount: 20,
    };
    say(&mut game, 2, ClientMessage::Market(accept));
    assert_eq!(first_byte(second), Some(MARKET));

    // Whoever leaves takes the other one, and the offer, along.
    say(&mut game, 2, ClientMessage::Quit);
    let saves = whole_saves(&mut requests);
    let [save] = &*saves else {
        panic!("one save is expected: {saves:?}");
    };
    let mut banks: Vec<_> = save.characters.iter().map(|it| it.progress.bank).collect();
    banks.sort_unstable();
    assert_eq!(banks, [960, 1_020]);
    let coins: u16 = save.characters.iter().map(coins).sum();
    let (_, left) = &save.market.offers[0];
    assert_eq!(coins + left.as_ref().unwrap().amount, 2 * (50 + 80));
    assert_eq!(save.market.deals.len(), 2);

    // Away from the depot it closes by itself.
    drain(first);
    let id = player(&game, 1);
    let away = Position::new(1020, 1015, 7);
    game.world.borrow_mut().teleport(id, away).unwrap();
    game.scripts.settle(game.now());
    game.flush();
    assert!(received(first).contains(&LEFT));
}

#[tokio::test]
async fn friends_are_found_saved_and_told_when_they_come() {
    const FRIEND: u8 = 0xD2;
    const MOVED: u8 = 0xD3;
    let (mut game, mut requests) = game();
    let mut ana = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    drain(&mut ana);
    let add = |name: &str| ClientMessage::Friend(FriendRequest::Add(name.into()));
    say(&mut game, 1, add("Tester 2"));
    let found = |game: &mut Game, tenant: Option<Tenant>| {
        let Ok(Request::Find { reply, .. }) = requests.try_recv() else {
            panic!("a search is expected");
        };
        reply.send(Ok(tenant.map(known))).unwrap();
        assert_eq!(game.seeks.len(), 1);
    };
    let mut found = found;
    let tenant = Tenant {
        character: 2,
        account: 2,
        name: "Tester 2".into(),
    };
    found(&mut game, Some(tenant));
    let answer = game.seeks.join_next().await.unwrap();
    game.finish_find(answer);
    game.scripts.settle(game.now());
    game.flush();
    let bytes = drain(&mut ana);
    assert_eq!(bytes[..5], [FRIEND, 2, 0, 0, 0]);
    // It is not here yet.
    assert_eq!(bytes[bytes.len() - 2..], [0, 0]);

    say(&mut game, 1, add("Nobody"));
    found(&mut game, None);
    let answer = game.seeks.join_next().await.unwrap();
    game.finish_find(answer);
    game.flush();
    assert!(tells(&drain(&mut ana), "does not exist"));

    let far = character(2, 1035);
    let _bob = enter((&mut game, &mut requests), 2, far).await;
    assert_eq!(drain(&mut ana), [MOVED, 2, 0, 0, 0, 1]);
    // Training has a state of its own, told only when it changes.
    let there = game.world.borrow().player_of(2).unwrap();
    for (trains, status) in [(true, 3), (false, 1)] {
        for _ in 0..2 {
            game.world.borrow_mut().set_training(there, trains);
        }
        game.scripts.settle(game.now());
        game.flush();
        assert_eq!(drain(&mut ana), [MOVED, 2, 0, 0, 0, status]);
    }
    say(&mut game, 2, ClientMessage::Quit);
    assert_eq!(drain(&mut ana), [MOVED, 2, 0, 0, 0, 0]);
    say(&mut game, 1, ClientMessage::Quit);
    let last = saves(&mut requests).pop().unwrap().pop().unwrap();
    let friends = &last.progress.friends.list;
    assert_eq!(friends.len(), 1);
    assert_eq!(friends[0].name, "Tester 2");
}

#[tokio::test]
async fn a_player_opens_a_channel_for_its_guests() {
    const OWN: u8 = 0xB2;
    const OPENED: u8 = 0xAC;
    const CLOSED: u8 = 0xB3;
    let (mut game, mut requests) = game();
    let mut owner = character(1, 1020);
    owner.premium_until = u32::MAX;
    let mut ana = enter((&mut game, &mut requests), 1, owner).await;
    let mut bob = enter((&mut game, &mut requests), 2, character(2, 1021)).await;
    drain(&mut ana);
    drain(&mut bob);
    say(&mut game, 2, ClientMessage::OpenOwnChannel);
    assert!(!drain(&mut bob).contains(&OWN), "without premium");
    say(&mut game, 1, ClientMessage::OpenOwnChannel);
    assert_eq!(drain(&mut ana)[..3], [OWN, 100, 0]);
    say(&mut game, 2, ClientMessage::OpenChannel(100));
    assert!(drain(&mut bob).is_empty());
    let invite = |comes| ClientMessage::InviteToChannel {
        number: 100,
        name: "tester 2".into(),
        comes,
    };
    say(&mut game, 1, invite(true));
    assert!(tells(&drain(&mut bob), "invites you to his"));
    say(&mut game, 2, ClientMessage::OpenChannel(100));
    assert_eq!(drain(&mut bob)[..3], [OPENED, 100, 0]);
    say(&mut game, 1, talk(Speech::Channel(100), "secret"));
    assert!(heard(&mut bob, "secret"));
    drain(&mut ana);
    say(&mut game, 2, ClientMessage::CloseChannel(100));
    assert_eq!(drain(&mut ana), news(100, 2, 1));
    say(&mut game, 2, ClientMessage::OpenChannel(100));
    assert_eq!(drain(&mut ana), news(100, 2, 0));
    // Once more changes nothing.
    say(&mut game, 2, ClientMessage::OpenChannel(100));
    assert!(drain(&mut ana).is_empty());
    drain(&mut bob);
    say(&mut game, 1, invite(false));
    assert!(drain(&mut bob).starts_with(&[CLOSED, 100, 0]));
    drain(&mut ana);
    say(&mut game, 1, talk(Speech::Channel(100), "alone"));
    assert!(!heard(&mut bob, "alone"));
}

#[tokio::test]
async fn things_are_inspected_and_named() {
    const INSPECTION: u8 = 0x76;
    const NAMES: u8 = 0xF4;
    const BLESSINGS: u8 = 0x9B;
    let (mut game, mut requests) = game();
    let mut inbox = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    drain(&mut inbox);
    let bag = Inspected::Item(Spot::Body(BACK));
    say(&mut game, 1, ClientMessage::Inspect(bag));
    assert_eq!(first_byte(&mut inbox), Some(INSPECTION));
    let nothing = Inspected::Item(Spot::Body(1));
    say(&mut game, 1, ClientMessage::Inspect(nothing));
    assert_ne!(first_byte(&mut inbox), Some(INSPECTION));
    let unknown = Inspected::Type {
        type_id: u16::MAX,
        count: 0,
        in_cyclopedia: true,
    };
    say(&mut game, 1, ClientMessage::Inspect(unknown));
    assert_ne!(first_byte(&mut inbox), Some(INSPECTION));
    let taught = Inspected::Mastery(COIN);
    say(&mut game, 1, ClientMessage::Inspect(taught));
    assert!(drain(&mut inbox).starts_with(&[INSPECTION, 0, 2]));
    say(&mut game, 1, ClientMessage::AskNames(vec![(COIN, 7)]));
    let [low, high] = COIN.to_le_bytes();
    assert_eq!(drain(&mut inbox), [NAMES, 1, low, high, 7, 0, 0]);
    say(&mut game, 1, ClientMessage::AskBlessings);
    assert_eq!(first_byte(&mut inbox), Some(BLESSINGS));
    say(&mut game, 1, ClientMessage::AskResource(0));
    assert_eq!(drain(&mut inbox), [0xEE, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
}

#[tokio::test]
async fn shortcuts_for_items_reach_the_client_and_the_save() {
    const FIELD: u8 = 0x6E;
    const CHOSEN: u8 = 0xC0;
    const LISTED: u8 = 0x94;
    const FOUND: u8 = 0x99;
    let (mut game, mut requests) = game();
    let mut hero = character(1, 1020);
    hero.progress.position = Position::new(1019, 1006, 7);
    let kept = ItemPlace::Kept(ItemPlace::INBOX);
    hero.items.push(item(1, 3, kept, COIN, 80));
    let mut inbox = enter((&mut game, &mut requests), 1, hero).await;
    drain(&mut inbox);

    let gold = Assigned {
        category: 30,
        for_loot: true,
    };
    let chosen = Handling::Assign(gold, (Spot::Body(BACK), BAG, 0));
    say(&mut game, 1, ClientMessage::Handle(chosen));
    let [low, high] = BAG.to_le_bytes();
    let told = drain(&mut inbox);
    let (told, worn) = told.split_at(8);
    assert_eq!(told, [CHOSEN, 0, 1, 30, low, high, 0, 0]);
    // The bag comes again, marked for that kind.
    let worn_start = [0x78, BACK, low, high, 1];
    assert_eq!(
        worn,
        [&worn_start[..], &(1u32 << 30).to_le_bytes()].concat()
    );

    let here = Position::new(1019, 1006, 7);
    say(&mut game, 1, ClientMessage::Handle(Handling::Browse(here)));
    assert_eq!(first_byte(&mut inbox), Some(FIELD));

    say(&mut game, 1, ClientMessage::Handle(Handling::OpenSearch));
    let [low, high] = COIN.to_le_bytes();
    assert_eq!(drain(&mut inbox), [LISTED, 1, 0, low, high, 80, 0]);
    let search = Handling::Search {
        type_id: COIN,
        tier: 0,
    };
    say(&mut game, 1, ClientMessage::Handle(search));
    assert_eq!(first_byte(&mut inbox), Some(FOUND));

    say(&mut game, 1, ClientMessage::Quit);
    let last = saves(&mut requests).pop().unwrap().pop().unwrap();
    assert_eq!(last.progress.containers, [(30, 0, number(1, 1))]);
}

#[tokio::test]
async fn every_page_about_a_character_is_shown() {
    const PROFILE: u8 = 0xDA;
    const NOT_ALLOWED: u8 = 2;
    let (mut game, mut requests) = game();
    let mut hero = character(1, 1020);
    hero.progress.chronicle.falls.push(StoredFall {
        at: 9,
        level: 8,
        by: "a rat".into(),
    });
    // Old enough for the first two badges, and loyal enough for a title.
    hero.facts = kinetix_db::AccountFacts {
        created_at: 1,
        premium_bought: 720,
        characters: Vec::new(),
    };
    let mut inbox = enter((&mut game, &mut requests), 1, hero).await;
    let told = drain(&mut inbox);
    assert!(tells(&told, "currently benefit from a 10% bonus on all"));
    let ask = |character, page| {
        ClientMessage::AskProfile(ProfileRequest {
            character,
            page,
            part: (10, 1),
        })
    };
    let pages = [
        (0, ProfilePage::Base),
        (1, ProfilePage::General),
        (3, ProfilePage::Deaths),
        (4, ProfilePage::Victims),
        (5, ProfilePage::Achievements),
        (6, ProfilePage::Belongings),
        (7, ProfilePage::Looks),
        (8, ProfilePage::Store),
        (9, ProfilePage::Inspection),
        (10, ProfilePage::Badges),
        (11, ProfilePage::Titles),
        (13, ProfilePage::Offence),
        (14, ProfilePage::Defence),
        (15, ProfilePage::Misc),
    ];
    for (number, page) in pages {
        say(&mut game, 1, ask(0, page));
        let bytes = drain(&mut inbox);
        assert_eq!(bytes[..3], [PROFILE, number, 0], "{page:?}");
        if page == ProfilePage::Deaths {
            assert!(tells(&bytes, "Died at level 8 by a rat."));
        }
        if page == ProfilePage::Badges {
            assert!(tells(&bytes, "Warden of Tibia"));
            assert!(tells(&bytes, "Veteran Hero") && tells(&bytes, "Loyalist (Grade 1)"));
        }
    }
    // The page of the wheel is its window, which not everyone may have.
    say(&mut game, 1, ask(0, ProfilePage::Wheel));
    let bytes = drain(&mut inbox);
    assert_eq!((bytes[0], bytes.len(), bytes.last()), (0x5F, 6, Some(&0)));
    say(&mut game, 1, ask(77, ProfilePage::General));
    assert_eq!(drain(&mut inbox), [PROFILE, 1, NOT_ALLOWED]);
    // A title it does not have.
    say(
        &mut game,
        1,
        ClientMessage::Social(SocialRequest::ShowTitle(1)),
    );
    assert!(
        game.world
            .borrow()
            .title_of(game.players[&SessionId(1)])
            .is_none()
    );
}

/// Answers what somebody did about friends.
async fn befriend(
    game: &mut Game,
    requests: &mut Requests,
    social: kinetix_db::Social,
) -> kinetix_db::Deed {
    let deed = loop {
        if let Request::Befriend { deed, reply, .. } = requests.recv().await.unwrap() {
            reply.send(Ok(social)).unwrap();
            break deed;
        }
    };
    let done = game.socials.done.join_next().await.unwrap();
    game.finish_deed(done);
    game.flush();
    deed
}

#[tokio::test]
async fn friends_of_the_account_open_their_pages() {
    use kinetix_db::{Circle, Deed, Friendship, Member, News, Notice, Openness, Social};
    const SOCIAL: u8 = 0x74;
    const PROFILE: u8 = 0xDA;
    let (mut game, mut requests) = game();
    let mut ana = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let mut bob = enter((&mut game, &mut requests), 2, character(2, 1021)).await;
    drain(&mut ana);
    drain(&mut bob);
    let ask = |character, page| {
        ClientMessage::AskProfile(ProfileRequest {
            character,
            page,
            part: (10, 1),
        })
    };
    let member = |character: u32| Member {
        character,
        name: format!("Tester {character}"),
        vocation: 4,
        experience: 4200,
        look: 131,
        is_main: true,
        ..Member::default()
    };
    let friend = |account, openness| Friendship {
        account,
        group: 2,
        since: 5,
        main: member(account),
        openness,
    };
    let circle = |account, friends| Circle {
        account,
        friends,
        ..Circle::default()
    };

    // Asked at once, they are done one after the other.
    say(
        &mut game,
        1,
        ClientMessage::Social(SocialRequest::Accept(2, 3)),
    );
    say(&mut game, 1, ClientMessage::Social(SocialRequest::Rules));
    let accepted = Social {
        // The third one is not in the world.
        news: vec![News::Friends(vec![
            friend(2, Openness::FULL),
            friend(3, Openness::FULL),
        ])],
        notice: Some(Notice::Befriended(2)),
        circles: vec![circle(1, vec![(2, 3)]), circle(2, vec![(1, 2)])],
    };
    let done = befriend(&mut game, &mut requests, accepted).await;
    assert_eq!(done, Deed::Accept(2, 3));
    let shown = drain(&mut ana);
    assert_eq!(shown[..4], [SOCIAL, 2, 2, 0]);
    assert!(tells(&shown, "Tester 2") && tells(&shown, "Tester 3"));
    assert!(drain(&mut bob).ends_with(&[SOCIAL, 7]));
    let rules = News::Rules([Openness::default(); 4]).into();
    assert_eq!(befriend(&mut game, &mut requests, rules).await, Deed::Rules);
    assert_eq!(drain(&mut ana)[..3], [SOCIAL, 8, 4]);

    // What each one wears may be looked at, and every page is there.
    let (a, b) = (game.players[&SessionId(1)], game.players[&SessionId(2)]);
    assert!(game.world.borrow().may_inspect(a, b));
    for (number, page) in [
        (0, ProfilePage::Base),
        (1, ProfilePage::General),
        (3, ProfilePage::Deaths),
        (5, ProfilePage::Achievements),
        (6, ProfilePage::Belongings),
        (9, ProfilePage::Inspection),
        (10, ProfilePage::Badges),
        (15, ProfilePage::Misc),
    ] {
        say(&mut game, 1, ask(2, page));
        assert_eq!(drain(&mut ana)[..3], [PROFILE, number, 0], "{page:?}");
    }
    // These are only for the owner.
    say(&mut game, 1, ask(2, ProfilePage::Store));
    assert_eq!(drain(&mut ana), [PROFILE, 8, 2]);
    // Of who is away there is only the first page.
    say(&mut game, 1, ask(3, ProfilePage::Base));
    let page = drain(&mut ana);
    assert_eq!(page[..3], [PROFILE, 0, 0]);
    assert!(tells(&page, "Tester 3"));
    say(&mut game, 1, ask(3, ProfilePage::General));
    assert_eq!(drain(&mut ana), [PROFILE, 1, 1]);
    // The first one was not shown to the other.
    drain(&mut bob);
    say(&mut game, 2, ask(1, ProfilePage::General));
    assert_eq!(drain(&mut bob), [PROFILE, 1, 2]);

    // The other one changes its mind, and that holds at once.
    say(
        &mut game,
        2,
        ClientMessage::Social(SocialRequest::SetRule(2, [true, false, false])),
    );
    let mut closed = circle(2, vec![(1, 2)]);
    closed.rules[2] = Openness {
        characters: true,
        ..Openness::default()
    };
    let changed = Social {
        circles: vec![closed],
        ..Social::default()
    };
    befriend(&mut game, &mut requests, changed).await;
    drain(&mut ana);
    assert!(!game.world.borrow().may_inspect(a, b));
    say(&mut game, 1, ask(2, ProfilePage::Inspection));
    assert!(drain(&mut ana).starts_with(&[PROFILE, 9, 3]));
    say(&mut game, 1, ask(2, ProfilePage::Badges));
    assert!(drain(&mut ana).starts_with(&[PROFILE, 10, 0, 0]));
    say(&mut game, 1, ask(2, ProfilePage::General));
    assert_eq!(drain(&mut ana)[..3], [PROFILE, 1, 0]);

    // And no longer being friends closes everything.
    say(
        &mut game,
        2,
        ClientMessage::Social(SocialRequest::Unfriend(1)),
    );
    let parted = Social {
        circles: vec![circle(1, vec![]), circle(2, vec![])],
        ..Social::default()
    };
    befriend(&mut game, &mut requests, parted).await;
    drain(&mut ana);
    say(&mut game, 1, ask(2, ProfilePage::General));
    assert_eq!(drain(&mut ana), [PROFILE, 1, 2]);
}

#[tokio::test]
async fn a_ranking_is_asked_once_and_told_to_who_waits() {
    const RANKING: u8 = 0xB1;
    let (mut game, mut requests) = game();
    let mut ana = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let mut bob = enter((&mut game, &mut requests), 2, character(2, 1021)).await;
    drain(&mut ana);
    drain(&mut bob);
    let ask = |category| {
        ClientMessage::AskRanking(RankingRequest {
            own: false,
            category,
            vocation: None,
            world: "OWN".into(),
            world_types: Vec::new(),
            battleye: 0,
            page: 1,
            entries: 20,
        })
    };
    say(&mut game, 1, ask(0));
    say(&mut game, 2, ask(0));
    assert!(drain(&mut ana).is_empty());
    let Ok(Request::Rank { reply, most, .. }) = requests.try_recv() else {
        panic!("a ranking is expected");
    };
    assert!(requests.try_recv().is_err(), "asked twice");
    assert!(most >= 100);
    let ranked = |character, points| Ranked {
        character,
        name: "Someone".into(),
        vocation: 1,
        experience: points,
        points,
    };
    reply.send(Ok(vec![ranked(2, 900), ranked(1, 5)])).unwrap();
    let made = game.ranks.join_next().await.unwrap().unwrap();
    game.finish_ranking(made);
    game.flush();
    for inbox in [&mut ana, &mut bob] {
        let bytes = drain(inbox);
        assert_eq!(bytes[..2], [RANKING, 0]);
        assert!(tells(&bytes, "Someone"));
    }
    // It lasts, so the database is not asked again.
    say(&mut game, 1, ask(0));
    assert_eq!(first_byte(&mut ana), Some(RANKING));
    assert!(requests.try_recv().is_err());
    // There is no such ranking.
    say(&mut game, 1, ask(200));
    assert_eq!(drain(&mut ana), [RANKING, 1]);
}

#[tokio::test]
async fn the_forge_shows_works_and_remembers() {
    const FORGE: u8 = 0x87;
    const HISTORY: u8 = 0x88;
    const CLOSED: u8 = 0x89;
    let (mut game, mut requests) = game();
    let mut stored = character(1, 1020);
    stored.progress.dust = 100;
    stored.progress.dust_limit = 140;
    let mut ana = enter((&mut game, &mut requests), 1, stored).await;
    // Other windows show the dust and how much fits, before any forge.
    let entrance = drain(&mut ana);
    assert!(entrance.windows(2).any(|part| part == [0x86, 4]));
    let me = player(&game, 1);
    // Away from the forge there are no transfers, but dust can be spent.
    let transfer = ForgeRequest::Transfer {
        converges: false,
        from: BLADE,
        tier: 1,
        to: BLADE,
    };
    say(&mut game, 1, ClientMessage::Forge(transfer));
    assert_eq!(drain(&mut ana), [CLOSED]);
    say(&mut game, 1, ClientMessage::Forge(ForgeRequest::RaiseLimit));
    let shown = drain(&mut ana);
    assert!(shown.windows(2).any(|part| part == [0x86, 4]));
    assert!(!shown.windows(2).any(|part| part == [FORGE, 0]));
    {
        let mut world = game.world.borrow_mut();
        world.set_dust(me, 100);
        world.open_forge(me);
    }
    // One order at a time.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    drain(&mut ana);
    say(&mut game, 1, ClientMessage::Forge(ForgeRequest::RaiseLimit));
    let shown = drain(&mut ana);
    // An empty forge, now four steps above the first limit.
    let empty = [FORGE, 0, 0, 0, 0, 0, 0, 4, 0x86, 4];
    assert!(shown.windows(empty.len()).any(|part| part == empty));
    say(&mut game, 1, ClientMessage::AskForgeHistory(9));
    let history = drain(&mut ana);
    assert_eq!(history[..6], [HISTORY, 0, 0, 1, 0, 2]);
    game.save(me, false);
    let saved = saves(&mut requests).pop().unwrap().pop().unwrap();
    let kept = &saved.progress;
    assert_eq!((kept.dust_limit, kept.forgings.len()), (180, 2));
    assert!(kept.dust < 100);
}

#[tokio::test]
async fn weapons_are_learned_shown_and_kept() {
    use kinetix_data::proficiency::{Gain, Perk};
    use kinetix_protocol::ProficiencyRequest;
    const HAND: u8 = 6;
    const BAR: u8 = 0x5C;
    const WEAPON: u8 = 0xC4;
    let (mut game, mut requests) = game();
    {
        let mut world = game.world.borrow_mut();
        let perk = |amount| Perk {
            gain: Gain::Attack,
            amount,
        };
        let level = || Box::from([perk(1), perk(2)]);
        world.proficiencies.insert(1, vec![level(), level()]);
    }
    let mut stored = character(1, 1020);
    stored
        .items
        .push(item(1, 3, ItemPlace::Body(HAND), BLADE, 1));
    let shaped = StoredPerk {
        level: 0,
        place: 1,
        shape: 285,
        rank: 4,
    };
    let known = StoredWeapon {
        experience: 30_000,
        perks: vec![shaped],
    };
    // Something about a weapon that is not in the game any more stays.
    let gone = StoredWeapon {
        experience: 5,
        perks: Vec::new(),
    };
    stored.progress.weapons = [(BLADE, known), (60_000, gone)].into();
    stored.progress.perk_offers = [1_u16, 286, 285]
        .map(|shape| kinetix_db::StoredOffer {
            weapon: BLADE,
            level: 0,
            place: 1,
            shape,
            rank: 5,
        })
        .to_vec();
    let owed = stored.progress.perk_offers.clone();
    let before = stored.progress.weapons.clone();
    let mut ana = enter((&mut game, &mut requests), 1, stored).await;
    let shown = drain(&mut ana);
    let has = |shown: &[u8], part: &[u8]| shown.windows(part.len()).any(|it| it == part);
    // 30000, and the second level still has no perk.
    assert!(has(&shown, &[BAR, 109, 0, 0x30, 0x75, 0, 0, 1]));
    let me = player(&game, 1);
    assert_eq!(game.world.borrow().perk(me, Gain::LifeOnHit), 6);
    game.save(me, false);
    let saved = saves(&mut requests).pop().unwrap().pop().unwrap();
    assert_eq!(saved.progress.weapons, before);
    assert_eq!(saved.progress.perk_offers, owed);

    let ask = |request| ClientMessage::Proficiency(request);
    say(&mut game, 1, ask(ProficiencyRequest::Show(BLADE)));
    let whole = [
        WEAPON, 109, 0, 0x30, 0x75, 0, 0, 1, 0, 1, 1, 0, 1, 0x1D, 1, 4,
    ];
    let shown = drain(&mut ana);
    assert_eq!(shown[..whole.len()], whole);
    // What was paid for before is offered again, once.
    let offers = [0xBB, 109, 0, 0, 1, 3, 1, 0, 5, 0x1E, 1, 5, 0x1D, 1, 5];
    assert_eq!(shown[whole.len()..], offers);
    say(&mut game, 1, ask(ProficiencyRequest::Show(BLADE)));
    assert_eq!(drain(&mut ana), whole);
    let pick = ProficiencyRequest::Pick {
        weapon: BLADE,
        perks: vec![(0, 1), (1, 0)],
    };
    say(&mut game, 1, ask(pick));
    assert!(has(&drain(&mut ana), &[BAR, 109, 0, 0x30, 0x75, 0, 0, 0]));
    game.save(me, false);
    let saved = saves(&mut requests).pop().unwrap().pop().unwrap();
    assert_eq!(saved.progress.weapons[&BLADE].perks.len(), 2);
    let offence = ProfileRequest {
        character: 0,
        page: ProfilePage::Offence,
        part: (0, 0),
    };
    say(&mut game, 1, ClientMessage::AskProfile(offence));
    assert!(!drain(&mut ana).is_empty());
}

#[tokio::test]
async fn teams_and_hunts_reach_the_clients() {
    use kinetix_protocol::{Goal, HuntRequest, LeaderRequest, MemberRequest, TeamTerms};
    const TEAM: u8 = 0x2C;
    const TEAMS: u8 = 0x2D;
    const HUNT: u8 = 0x2B;
    let (mut game, mut requests) = game();
    let mut ana = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let mut bia = enter((&mut game, &mut requests), 2, character(2, 1021)).await;
    let (leader, friend) = (player(&game, 1), player(&game, 2));
    for id in [leader, friend] {
        let mut world = game.world.borrow_mut();
        let creature = world.creature_mut(id).unwrap();
        creature.player_mut().unwrap().premium_until = u32::MAX;
    }
    drain(&mut ana);
    drain(&mut bia);
    say(&mut game, 1, ClientMessage::OwnTeam(LeaderRequest::Show));
    assert_eq!(drain(&mut ana), [TEAM, 1]);
    let terms = TeamTerms {
        levels: (1, 0),
        vocations: 0,
        size: 4,
        places: 3,
        starts: 0,
        goal: Goal::Quest(9),
    };
    let list = LeaderRequest::List(terms, false);
    say(&mut game, 1, ClientMessage::OwnTeam(list));
    let shown = drain(&mut ana);
    let has = |shown: &[u8], part: &[u8]| shown.windows(part.len()).any(|it| it == part);
    let start = [
        TEAM, 0, 1, 0, 0, 0, 0, 4, 0, 3, 0, 1, 0, 0, 0, 3, 9, 0, 1, 0,
    ];
    assert!(has(&shown, &start));
    assert!(tells(&shown, "'s Team"));

    say(&mut game, 2, ClientMessage::Teams(MemberRequest::Show));
    let shown = drain(&mut bia);
    assert_eq!(shown[..8], [TEAMS, 0, 1, 0, 1, 0, 0, 0]);
    // One place is taken, and this player is not in it.
    assert!(shown.ends_with(&[1, 0, 1, 0, 0, 0, 3, 9, 0, 0]));
    say(&mut game, 2, ClientMessage::Teams(MemberRequest::Join(1)));
    assert!(drain(&mut bia).ends_with(&[3, 9, 0, 1]));
    assert!(tells(&drain(&mut ana), "There is a new request"));
    let judge = LeaderRequest::Judge(2, 3);
    say(&mut game, 1, ClientMessage::OwnTeam(judge));
    assert!(tells(&drain(&mut bia), "was accepted"));
    drain(&mut ana);
    say(&mut game, 2, talk(Speech::Channel(20_000), "ready"));
    assert!(tells(&received(&mut ana), "ready"));

    // What the party does is told to both, from the next second on.
    let number = |id| game.world.borrow().creature(id).unwrap().number();
    let (first, second) = (number(leader), number(friend));
    say(&mut game, 1, ClientMessage::InviteToParty(second));
    say(&mut game, 2, ClientMessage::JoinParty(first));
    say(
        &mut game,
        2,
        ClientMessage::Hunt(HuntRequest::PriceByLeader(true)),
    );
    say(
        &mut game,
        1,
        ClientMessage::Hunt(HuntRequest::PriceByLeader(true)),
    );
    let party = game.world.borrow().party_of(leader).unwrap();
    assert!(game.world.borrow().hunt(party).unwrap().by_leader);
    drain(&mut ana);
    drain(&mut bia);
    let rat = rat(&game, 50);
    blow(&mut game, rat, friend, 20);
    // The physical part of the blow, and nothing else.
    let done = [0xCC, 1, 20, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(has(&drain(&mut bia), &done));
    assert!(!has(&drain(&mut ana), &done));
    game.clients.get().show_hunt(&game.world.borrow(), party);
    game.flush();
    for inbox in [&mut ana, &mut bia] {
        let shown = drain(inbox);
        assert_eq!(shown.first(), Some(&HUNT));
        assert_eq!(shown[5..11], [&first.to_le_bytes()[..], &[1, 2]].concat());
    }
    // The team ends with its leader, and with it the channel.
    drain(&mut bia);
    say(&mut game, 1, ClientMessage::OwnTeam(LeaderRequest::Unlist));
    assert!(has(&drain(&mut bia), &[0xB3, 0x20, 0x4E]));
    assert!(has(&drain(&mut ana), &[TEAM, 1]));
}

#[tokio::test]
async fn a_report_quotes_what_was_really_said() {
    let (mut game, mut requests) = game();
    let mut ana = enter((&mut game, &mut requests), 1, character(1, 1010)).await;
    let _bob = enter((&mut game, &mut requests), 2, character(2, 1012)).await;
    drain(&mut ana);
    say(&mut game, 2, talk(Speech::Say, "something rude"));
    let told = drain(&mut ana);
    // Which statement it was comes right after the opcode.
    assert_eq!(told[0], 0xAA);
    let number = u32::from_le_bytes([told[1], told[2], told[3], told[4]]);
    let accuse = |number| {
        ClientMessage::Report(ReportRequest::Player {
            offence: Offence::Statement(number),
            reason: 3,
            name: "Someone Else".into(),
            comment: "look at this".into(),
            translation: String::new(),
        })
    };
    say(&mut game, 1, accuse(number));
    let report = std::iter::from_fn(|| requests.try_recv().ok()).find_map(|asked| match asked {
        Request::Report { report, reply } => Some((report, reply)),
        _ => None,
    });
    let (report, reply) = report.unwrap();
    assert_eq!((report.kind, report.reason), (6, 3));
    assert_eq!(report.reporter, (1, "Tester 1".into()));
    assert_eq!(report.accused, Some(2), "not who the client says");
    assert_eq!(report.accused_name, "Tester 2");
    assert_eq!(report.words, "something rude");
    // Another one has to wait for the answer to this one.
    say(&mut game, 1, accuse(number));
    assert!(tells(&drain(&mut ana), "is being processed"));
    assert_eq!(game.reports.len(), 1);
    reply.send(Ok(Answer::Filed)).unwrap();
    let answer = game.reports.join_next().await.unwrap();
    game.finish_report(answer);
    game.flush();
    assert!(tells(&drain(&mut ana), "Thank you for reporting Tester 2."));
    assert!(game.reporting.is_empty());
}

/// Answers what the staff or the server asked the database about bans.
async fn rule(game: &mut Game, requests: &mut Requests, answer: impl FnOnce(Request) -> bool) {
    game.hold_court();
    let asked = std::iter::from_fn(|| requests.try_recv().ok()).find(|asked| {
        matches!(
            asked,
            Request::Ban { .. } | Request::Pardon { .. } | Request::Barred { .. }
        )
    });
    assert!(answer(asked.unwrap()));
    let done = game.court.trials.join_next().await.unwrap();
    game.finish_trial(done);
    game.flush();
}

fn decide(game: &Game, by: CreatureId, name: &str, days: u16, address: bool) {
    let verdict = Verdict::Ban {
        name: name.into(),
        days,
        reason: "stealing".into(),
        address,
    };
    assert!(game.world.borrow_mut().decide(by, verdict));
}

/// Whoever is banned leaves at once and what it did is saved; the other one,
/// who plays from elsewhere, stays.
#[tokio::test]
async fn whoever_is_banned_leaves_at_once() {
    let (mut game, mut requests) = game();
    let mut staff = enter((&mut game, &mut requests), 1, character(1, 1010)).await;
    let mut bad = enter((&mut game, &mut requests), 2, character(2, 1012)).await;
    let mut good = enter((&mut game, &mut requests), 3, character(3, 1014)).await;
    let (id, thief) = (player(&game, 1), player(&game, 2));
    {
        let mut world = game.world.borrow_mut();
        world.creature_mut(id).unwrap().player_mut().unwrap().rank = kinetix_game::STAFF;
        let player = world.creature_mut(thief).and_then(Creature::player_mut);
        player.unwrap().address = Some(IpAddr::from([10, 0, 0, 2]));
    }
    game.court.looks_at = u64::MAX;
    drain(&mut staff);
    drain(&mut good);
    requests_of(&mut requests);

    decide(&game, id, "Tester 2", 7, false);
    rule(&mut game, &mut requests, |asked| {
        let Request::Ban { ban, reply } = asked else {
            return false;
        };
        assert_eq!((&*ban.name, ban.days, ban.address), ("Tester 2", 7, None));
        assert_eq!(ban.by, (1, kinetix_game::STAFF));
        let banned = Ruling::Banned {
            account: 2,
            name: "Tester 2".into(),
            days: 14,
        };
        reply.send(Ok(banned)).is_ok()
    })
    .await;
    assert!(tells(
        &drain(&mut staff),
        "Tester 2 is banned for the next 14 days."
    ));
    assert!(game.world.borrow().creature(thief).is_none());
    drain(&mut bad);
    assert!(bad.is_closed(), "the connection ends");
    assert!(game.world.borrow().creature(player(&game, 3)).is_some());
    let saved = saves(&mut requests).concat();
    assert!(
        saved.iter().any(|save| save.character == 2),
        "nothing is lost"
    );
}

/// An address is only banned if nobody of the staff plays from it, and takes
/// everyone who does.
#[tokio::test]
async fn a_banned_address_takes_everyone_but_the_staff() {
    let (mut game, mut requests) = game();
    let mut staff = enter((&mut game, &mut requests), 1, character(1, 1010)).await;
    let _one = enter((&mut game, &mut requests), 2, character(2, 1012)).await;
    let _other = enter((&mut game, &mut requests), 3, character(3, 1014)).await;
    let id = player(&game, 1);
    let (one, other) = (player(&game, 2), player(&game, 3));
    let set = |game: &Game, id, rank, last| {
        let mut world = game.world.borrow_mut();
        let player = world.creature_mut(id).and_then(Creature::player_mut);
        let player = player.unwrap();
        player.rank = rank;
        player.address = Some(IpAddr::from([10, 0, 0, last]));
    };
    set(&game, id, 5, 9);
    set(&game, one, 1, 9);
    set(&game, other, 1, 9);
    game.court.looks_at = u64::MAX;
    drain(&mut staff);
    requests_of(&mut requests);

    decide(&game, id, "Tester 2", 7, true);
    game.hold_court();
    game.flush();
    assert!(tells(&drain(&mut staff), "Someone of the staff plays"));
    assert!(requests_of(&mut requests).is_empty());

    set(&game, id, 5, 1);
    decide(&game, id, "Tester 2", 7, true);
    rule(&mut game, &mut requests, |asked| {
        let Request::Ban { ban, reply } = asked else {
            return false;
        };
        assert_eq!(ban.address, Some(IpAddr::from([10, 0, 0, 9])));
        let banned = Ruling::Banned {
            account: 2,
            name: "Tester 2".into(),
            days: 7,
        };
        reply.send(Ok(banned)).is_ok()
    })
    .await;
    let world = game.world.borrow();
    assert!(world.creature(one).is_none() && world.creature(other).is_none());
    assert!(world.creature(id).is_some());
}

/// The website bans and freezes without telling the server, which asks from
/// time to time.
#[tokio::test]
async fn who_the_website_bars_leaves_soon() {
    let (mut game, mut requests) = game();
    let _ana = enter((&mut game, &mut requests), 1, character(1, 1010)).await;
    let _bob = enter((&mut game, &mut requests), 2, character(2, 1012)).await;
    let bob = player(&game, 2);
    requests_of(&mut requests);
    game.court.looks_at = 0;
    rule(&mut game, &mut requests, |asked| {
        let Request::Barred { mut present, reply } = asked else {
            return false;
        };
        present.accounts.sort_unstable();
        assert_eq!(present.accounts, [1, 2]);
        let barred = Present {
            accounts: vec![2],
            addresses: Vec::new(),
        };
        reply.send(Ok(barred)).is_ok()
    })
    .await;
    assert!(game.world.borrow().creature(bob).is_none());
    assert!(game.world.borrow().creature(player(&game, 1)).is_some());
    // Not again right away.
    game.hold_court();
    assert!(requests_of(&mut requests).is_empty());
}

/// Everything asked so far about bans.
fn requests_of(requests: &mut Requests) -> Vec<Request> {
    let asked = std::iter::from_fn(|| requests.try_recv().ok());
    asked
        .filter(|asked| matches!(asked, Request::Ban { .. } | Request::Barred { .. }))
        .collect()
}

#[tokio::test]
async fn the_staff_reads_and_handles_reports() {
    const DIALOG: u8 = 0xFA;
    const LIST: u32 = 0xFFFF_FF01;
    const DETAILS: u32 = 0xFFFF_FF02;
    let (mut game, mut requests) = game();
    let mut staff = enter((&mut game, &mut requests), 1, character(1, 1010)).await;
    let mut other = enter((&mut game, &mut requests), 2, character(2, 1012)).await;
    let id = player(&game, 1);
    {
        let mut world = game.world.borrow_mut();
        let creature = world.creature_mut(id).unwrap();
        creature.player_mut().unwrap().rank = kinetix_game::STAFF;
    }
    let press = |number, button, choice| {
        ClientMessage::Dialog(kinetix_protocol::DialogAnswer {
            number,
            button,
            choice,
        })
    };
    let asks = |requests: &mut Requests| {
        let asked = std::iter::from_fn(|| requests.try_recv().ok());
        asked
            .filter(|asked| {
                matches!(
                    asked,
                    Request::Reports { .. } | Request::SettleReport { .. }
                )
            })
            .last()
    };
    drain(&mut staff);
    drain(&mut other);

    // For a player it is something said like any other, and its windows
    // answer nothing.
    say(&mut game, 2, talk(Speech::Say, "/reports"));
    say(&mut game, 2, press(LIST, 1, 0));
    assert!(asks(&mut requests).is_none());
    assert!(tells(&drain(&mut other), "/reports"));
    drain(&mut staff);

    // Asking twice is asking once.
    say(&mut game, 1, talk(Speech::Say, "/Reports"));
    say(&mut game, 1, talk(Speech::Say, "/reports"));
    assert_eq!(game.desks.errands.len(), 1);
    assert!(drain(&mut other).is_empty(), "nobody else hears it");
    let Some(Request::Reports {
        after: 0, reply, ..
    }) = asks(&mut requests)
    else {
        panic!("the reports were not asked for");
    };
    let waiting = |number| kinetix_db::Waiting {
        number,
        age: 60,
        against: 1,
        report: kinetix_db::Report {
            kind: 6,
            accused_name: format!("Accused {number}"),
            position: Position::new(1005, 1005, 7),
            ..kinetix_db::Report::default()
        },
    };
    reply.send(Ok((vec![waiting(8), waiting(9)], 2))).unwrap();
    let done = game.desks.errands.join_next().await.unwrap();
    game.finish_errand(done);
    game.flush();
    let shown = drain(&mut staff);
    assert_eq!(shown[0], DIALOG);
    assert!(tells(&shown, "Statement: Accused 8") && tells(&shown, "Statement: Accused 9"));

    // One that is not in the list shows the list again.
    say(&mut game, 1, press(LIST, 1, 255));
    assert!(tells(&drain(&mut staff), "Waiting: 2."));
    say(&mut game, 1, press(LIST, 1, 1));
    assert!(tells(&drain(&mut staff), "Against: Accused 9"));
    say(&mut game, 1, press(DETAILS, 5, 255));
    say(&mut game, 1, press(DETAILS, 1, 255));
    let Some(Request::SettleReport {
        number,
        by,
        is_valid,
        reply,
    }) = asks(&mut requests)
    else {
        panic!("it was not handled");
    };
    assert_eq!((number, by), (9, (1, "Tester 1".into())));
    assert!(!is_valid, "the first button counts");
    reply.send(Ok(false)).unwrap();
    let done = game.desks.errands.join_next().await.unwrap();
    game.finish_errand(done);
    game.flush();
    assert!(tells(&drain(&mut staff), "Someone else was already done"));
    let Some(Request::Reports { reply, .. }) = asks(&mut requests) else {
        panic!("the list was not read again");
    };
    reply.send(Ok((vec![waiting(8)], 1))).unwrap();
    let done = game.desks.errands.join_next().await.unwrap();
    game.finish_errand(done);
    say(&mut game, 1, press(LIST, 1, 0));
    say(&mut game, 1, press(DETAILS, 2, 255));
    let here = game.world.borrow().creature(id).unwrap().position();
    assert_eq!(here, Position::new(1005, 1005, 7));
}

#[tokio::test]
async fn one_player_looks_at_another_with_its_leave() {
    const STATE: u8 = 0x77;
    const SEEN: u8 = 0x76;
    let (mut game, mut requests) = game();
    let mut ana = enter((&mut game, &mut requests), 1, character(1, 1010)).await;
    let mut bob = enter((&mut game, &mut requests), 2, character(2, 1012)).await;
    let number = |game: &Game, session| {
        let id = player(game, session);
        game.world.borrow().creature(id).unwrap().number()
    };
    let (one, two) = (number(&game, 1), number(&game, 2));
    drain(&mut ana);
    drain(&mut bob);
    let ask = |closeness| ClientMessage::Inspection(closeness);
    say(&mut game, 1, ask(Closeness::Look(two)));
    let refused = drain(&mut ana);
    assert!(tells(&refused, "You are not allowed to inspect"));
    let state = |of: u32, bits| {
        let mut bytes = vec![STATE];
        bytes.extend(of.to_le_bytes());
        bytes.push(bits);
        bytes
    };
    assert!(refused.starts_with(&state(two, 0)));
    say(&mut game, 1, ask(Closeness::Ask(two)));
    assert_eq!(drain(&mut ana), state(two, 2));
    let asked = drain(&mut bob);
    assert!(tells(&asked, "asks for your permission") && asked.ends_with(&state(one, 1)));
    say(&mut game, 2, ask(Closeness::Allow(one)));
    assert!(drain(&mut ana).ends_with(&state(two, 4)));
    say(&mut game, 1, ask(Closeness::Look(two)));
    let seen = drain(&mut ana);
    assert_eq!(seen[0], SEEN);
    assert!(tells(&seen, "Tester 2"));
    say(&mut game, 2, ask(Closeness::Everyone(true)));
    assert_eq!(drain(&mut ana), state(two, 4));
}

#[tokio::test]
async fn players_say_who_finds_them_in_optional_pvp() {
    const OPTIONS: u8 = 0xCA;
    let (mut game, mut requests) = game();
    let mut ana = enter((&mut game, &mut requests), 1, character(1, 1010)).await;
    let _bob = enter((&mut game, &mut requests), 2, character(2, 1012)).await;
    drain(&mut ana);
    let options = |added: &[&str], removed: &[&str]| {
        ClientMessage::ExivaOptions(ExivaView {
            everyone: false,
            guild: true,
            party: false,
            friends: true,
            listed_players: true,
            listed_guilds: true,
            players_added: added.iter().map(|&name| name.into()).collect(),
            players_removed: removed.iter().map(|&name| name.into()).collect(),
            ..ExivaView::default()
        })
    };
    say(&mut game, 1, options(&["Tester 2"], &[]));
    assert!(drain(&mut ana).is_empty(), "there is no such thing here");

    game.world.borrow_mut().realm = kinetix_game::Realm::Optional;
    say(&mut game, 1, options(&["tester 2", "Tester 9"], &[]));
    let told = drain(&mut ana);
    assert_eq!(told[..7], [OPTIONS, 0, 1, 0, 1, 1, 1]);
    assert!(tells(&told, "Tester 2") && !tells(&told, "Tester 9"));
    let Ok(Request::Find { reply, .. }) = requests.try_recv() else {
        panic!("a search is expected");
    };
    let tenant = Tenant {
        character: 9,
        account: 9,
        name: "Tester 9".into(),
    };
    reply.send(Ok(Some(known(tenant)))).unwrap();
    let answer = game.seeks.join_next().await.unwrap();
    game.finish_find(answer);
    game.flush();
    assert!(tells(&drain(&mut ana), "Tester 9"));
    say(&mut game, 1, options(&[], &["Tester 2"]));
    assert!(tells(&drain(&mut ana), "Tester 2"));
    say(&mut game, 1, ClientMessage::Quit);
    let last = saves(&mut requests).pop().unwrap().pop().unwrap();
    let exiva = last.progress.exiva;
    assert_eq!(exiva.characters, [(9, "Tester 9".into())]);
    assert_eq!(exiva.allowed, 0b11_1010);
}

/// Asks for something of 10 coins and answers that it was paid, with the
/// number of the purchase.
async fn pay(game: &mut Game, requests: &mut Requests, number: u64) {
    let id = game.players[&SessionId(1)];
    let order = Order::Buy {
        product: "Hat".into(),
        description: "Hat".into(),
        price: Price {
            coins: 10,
            only_transferable: false,
        },
        goods: Wanted::InGame,
    };
    assert!(game.world.borrow_mut().order(id, order));
    game.start_orders();
    let asked = std::iter::from_fn(|| requests.try_recv().ok()).find_map(|asked| match asked {
        Request::Charge { bill, reply } => Some((bill, reply)),
        _ => None,
    });
    let (bill, reply) = asked.unwrap();
    assert_eq!((bill.account, bill.character, bill.price.coins), (1, 1, 10));
    let coins = Coins {
        regular: 90,
        ..Coins::default()
    };
    let paid = Charge::Paid {
        number,
        coins,
        premium_until: None,
    };
    reply.send(Ok(paid)).unwrap();
}

fn given_back(requests: &mut Requests) -> Option<u64> {
    std::iter::from_fn(|| requests.try_recv().ok()).find_map(|asked| match asked {
        Request::GiveBack { purchase, .. } => Some(purchase),
        _ => None,
    })
}

#[tokio::test]
async fn a_purchase_is_saved_with_the_player_or_given_back() {
    let (mut game, mut requests) = game();
    let _ana = enter((&mut game, &mut requests), 1, character(1, 1010)).await;
    let id = game.players[&SessionId(1)];
    // It asks how many coins there are; nobody answers here.
    game.world.borrow_mut().take_orders();

    // Nothing gives it: the coins go back.
    pay(&mut game, &mut requests, 70).await;
    let answered = game.orders.join_next().await.unwrap();
    game.finish_order(answered);
    assert_eq!(game.world.borrow().coins(id).regular, 90);
    assert_eq!(given_back(&mut requests), Some(70));

    // Kept: it goes along with the save, once, and at once.
    let answered = game.orders.join_next().await;
    assert!(answered.is_some(), "the coins are on their way back");
    game.world.borrow_mut().answer_payment(id, Some(71));
    assert!(game.world.borrow_mut().keep_purchase(id));
    game.save_due(game.now());
    let saved = saves(&mut requests);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0][0].purchases, [71]);
    game.save(id, false);
    assert!(saves(&mut requests)[0][0].purchases.is_empty());

    // Whoever is gone when the answer comes gets the coins back.
    pay(&mut game, &mut requests, 72).await;
    game.remove(id);
    let answered = game.orders.join_next().await.unwrap();
    game.finish_order(answered);
    assert_eq!(given_back(&mut requests), Some(72));
}

/// Waits for the next answer about coins, as the game does.
async fn hear(game: &mut Game) {
    let answered = game.orders.join_next().await.unwrap();
    game.finish_order(answered);
    game.scripts.settle(game.now());
    game.flush();
}

/// As the menu of an item does.
#[tokio::test]
async fn the_offers_of_a_type_open_the_market_by_the_depot() {
    const MARKET: u8 = 0xF6;
    let (mut game, mut requests) = game();
    let mut trader = character(1, 1020);
    trader.progress.position = Position::new(1019, 1006, 7);
    let mut inbox = enter((&mut game, &mut requests), 1, trader).await;
    let (low, high) = (COIN.to_le_bytes()[0], COIN.to_le_bytes()[1]);
    assert!(drain(&mut inbox).windows(3).any(|it| it == [0x2A, 1, 1]));
    let ware = Ware {
        type_id: COIN,
        tier: None,
    };
    let browse = || ClientMessage::Market(MarketAction::Browse(ware));
    say(&mut game, 1, browse());
    let told = drain(&mut inbox);
    let at = |bytes: &[u8]| told.windows(bytes.len()).position(|it| it == bytes);
    assert!(at(&[MARKET, 0]).unwrap() < at(&[0xF9, 3, low, high]).unwrap());
    say(&mut game, 1, ClientMessage::Market(MarketAction::Leave));

    let mut far = character(2, 1020);
    far.progress.position = Position::new(1000, 1000, 7);
    let mut inbox = enter((&mut game, &mut requests), 2, far).await;
    drain(&mut inbox);
    say(&mut game, 2, browse());
    assert!(!drain(&mut inbox).contains(&MARKET));
}

#[tokio::test]
async fn coins_are_only_in_the_market_once_the_account_paid() {
    const OFFERS: u8 = 0xF9;
    let (mut game, mut requests) = game();
    let mut trader = character(1, 1020);
    trader.progress.position = Position::new(1019, 1006, 7);
    trader.progress.bank = 1_000;
    let mut first = enter((&mut game, &mut requests), 1, trader).await;
    let id = player(&game, 1);
    game.world.borrow_mut().enter_market(id).unwrap();
    // It asks how many coins there are; nobody answers here.
    game.world.borrow_mut().take_orders();
    game.flush();
    drain(&mut first);
    whole_saves(&mut requests);
    let ware = Ware {
        type_id: TIBIA_COIN,
        tier: None,
    };
    let offer = ClientMessage::Market(MarketAction::Offer {
        sells: true,
        ware,
        amount: 50,
        price: 10,
        anonymous: false,
    });
    let charge = |requests: &mut Requests| {
        std::iter::from_fn(|| requests.try_recv().ok()).find_map(|asked| match asked {
            Request::Charge { bill, reply } => Some((bill, reply)),
            _ => None,
        })
    };
    let coins = |transferable| Coins {
        transferable,
        ..Coins::default()
    };

    // The account knows better than the game how many there are.
    say(&mut game, 1, offer.clone());
    assert!(!drain(&mut first).contains(&OFFERS));
    game.start_orders();
    let (bill, reply) = charge(&mut requests).unwrap();
    assert_eq!((bill.price.coins, bill.goods), (50, Goods::Market));
    assert!(bill.price.only_transferable);
    reply.send(Ok(Charge::TooFew(coins(10)))).unwrap();
    hear(&mut game).await;
    assert!(tells(&drain(&mut first), "enough transferable Tibia Coins"));
    assert_eq!(game.world.borrow().offers_of(1).count(), 0);
    assert_eq!(game.world.borrow().bank(id), 1_000);

    // Paid: offer, fee and receipt are saved in one go.
    let ask = |game: &mut Game| {
        let order = MarketOrder {
            sells: true,
            type_id: TIBIA_COIN,
            tier: 0,
            amount: 50,
            price: 10,
            anonymous: false,
        };
        let sale = CoinSale::Offer(order);
        assert!(
            game.world
                .borrow_mut()
                .order(id, Order::Sell { coins: 50, sale })
        );
        game.start_orders();
    };
    let paid = |number| Charge::Paid {
        number,
        coins: coins(20),
        premium_until: None,
    };
    ask(&mut game);
    let (_, reply) = charge(&mut requests).unwrap();
    reply.send(Ok(paid(81))).unwrap();
    hear(&mut game).await;
    assert!(drain(&mut first).contains(&OFFERS));
    game.save_due(game.now());
    let saved = whole_saves(&mut requests);
    let [save] = &*saved else {
        panic!("one save is expected: {saved:?}");
    };
    assert_eq!(save.characters[0].purchases, [81]);
    assert_eq!(save.characters[0].progress.bank, 980);
    assert_eq!(save.market.offers.len(), 1);

    // Whoever leaves before the answer has them back, and offers nothing.
    ask(&mut game);
    let (_, reply) = charge(&mut requests).unwrap();
    reply.send(Ok(paid(82))).unwrap();
    game.remove(id);
    let answered = game.orders.join_next().await.unwrap();
    game.finish_order(answered);
    assert_eq!(given_back(&mut requests), Some(82));
    assert_eq!(game.world.borrow().offers_of(1).count(), 1);
}

#[tokio::test]
async fn who_comes_back_is_saved_with_the_gift() {
    let (mut game, mut requests) = game();
    let mut ana = character(1, 1020);
    ana.homecoming = Some(77);
    let mut inbox = enter((&mut game, &mut requests), 1, ana).await;
    game.flush();
    assert!(tells(&drain(&mut inbox), "Welcome back!"));
    say(&mut game, 1, ClientMessage::Quit);
    let saved = saves(&mut requests);
    let saved: Vec<_> = saved.into_iter().flatten().collect();
    // Told once, along with the first save that has it.
    assert_eq!(saved[0].homecoming, Some(77));
    assert_eq!(saved[0].progress.blessings, [0, 1, 1, 1, 1, 1, 1, 1]);
    assert!(saved[1..].iter().all(|save| save.homecoming.is_none()));
}

const STORE_TROUBLE: u8 = 0xE0;

fn store(products: &str) -> (Game, Requests) {
    let (game, requests) = game();
    let main = r#"
        xp_boost_prices = [30, 45]
        forbidden_names = ["god"]
        pages = ["page.toml"]
        home = { seconds = 1 }
    "#;
    let page = format!("name = \"Goods\"\nicon = \"\"\n{products}");
    let catalog = Catalog::read(main, |_| Ok(page.clone())).unwrap();
    game.world.borrow_mut().catalog = std::sync::Arc::new(catalog);
    (game, requests)
}

fn buy(game: &mut Game, name: &str, answer: StoreAnswer) {
    let number = {
        let world = game.world.borrow();
        let mut products = world.catalog.products.iter();
        let product = products.find(|product| &*product.name == name).unwrap();
        world.catalog.offers_of(product)[0].number
    };
    ask_store(
        game,
        StoreRequest::Buy {
            offer: number,
            with_tokens: false,
            answer,
        },
    );
}

/// As if some time had passed since the last request.
fn ask_store(game: &mut Game, request: StoreRequest) {
    game.visits.rest();
    say(game, 1, ClientMessage::Store(request));
    game.start_orders();
}

fn next_charge(requests: &mut Requests) -> Option<(Box<Bill>, impl FnOnce(Charge))> {
    std::iter::from_fn(|| requests.try_recv().ok()).find_map(|asked| match asked {
        Request::Charge { bill, reply } => Some((bill, move |charge| {
            assert!(reply.send(Ok(charge)).is_ok());
        })),
        _ => None,
    })
}

#[tokio::test]
async fn a_product_is_paid_then_given_or_its_coins_go_back() {
    let (mut game, mut requests) = store(
        r#"
        [[product]]
        name = "Twist"
        blessing = 1
        price = 40
        [[product]]
        name = "Secret"
        script = "secret"
        price = 10
        [[product]]
        name = "Broken"
        script = "broken"
        price = 10
        "#,
    );
    let script = r#"
        on.purchase({
            name = "secret",
            refuses = function(player) return player:data("secret") and "You know it." or nil end,
            run = function(player, count) player:set_data("secret", count) end,
        })
        on.purchase({ name = "broken", run = function() return "It fell apart." end })
    "#;
    game.scripts.run("test", script).unwrap();
    assert!(game.unscripted_products().is_empty());
    let mut inbox = enter((&mut game, &mut requests), 1, character(1, 1020)).await;
    let id = player(&game, 1);
    let coins = Coins {
        regular: 100,
        ..Coins::default()
    };
    let paid = |number| Charge::Paid {
        number,
        coins,
        premium_until: None,
    };
    game.world.borrow_mut().take_orders();

    // Without coins nothing is even asked.
    buy(&mut game, "Twist", StoreAnswer::None);
    assert!(tells(&drain(&mut inbox), "You don't have enough coins"));
    game.world.borrow_mut().set_coins(id, coins);

    buy(&mut game, "Twist", StoreAnswer::None);
    let (bill, reply) = next_charge(&mut requests).unwrap();
    assert_eq!((bill.price.coins, &*bill.product), (40, "Twist"));
    // One at a time.
    buy(&mut game, "Twist", StoreAnswer::None);
    assert!(tells(&drain(&mut inbox), "simultaneously"));
    reply(paid(7));
    hear(&mut game).await;
    assert!(tells(
        &drain(&mut inbox),
        "You have purchased Twist for 40 coins."
    ));
    let blessings = |game: &Game| {
        let world = game.world.borrow();
        world.creature(id).unwrap().player().unwrap().blessings[0]
    };
    assert_eq!(blessings(&game), 1);
    assert_eq!(game.world.borrow().sales("Twist"), 1);
    assert_eq!(given_back(&mut requests), None);

    // What a script sells, and refuses the second time.
    buy(&mut game, "Secret", StoreAnswer::None);
    let (_, reply) = next_charge(&mut requests).unwrap();
    reply(paid(8));
    hear(&mut game).await;
    assert!(tells(&drain(&mut inbox), "You have purchased Secret"));
    buy(&mut game, "Secret", StoreAnswer::None);
    assert!(tells(&drain(&mut inbox), "You know it."));

    // A script that does not give it.
    buy(&mut game, "Broken", StoreAnswer::None);
    let (_, reply) = next_charge(&mut requests).unwrap();
    reply(paid(9));
    hear(&mut game).await;
    assert!(tells(&drain(&mut inbox), "It fell apart."));
    assert_eq!(given_back(&mut requests), Some(9));
    // Nobody answers how many there are now.
    hear(&mut game).await;

    // It got the last one elsewhere while it was being paid.
    buy(&mut game, "Twist", StoreAnswer::None);
    let (_, reply) = next_charge(&mut requests).unwrap();
    game.world.borrow_mut().set_blessing(id, 1, 5);
    reply(paid(10));
    hear(&mut game).await;
    assert!(tells(&drain(&mut inbox), "You reached the maximum amount"));
    assert_eq!(given_back(&mut requests), Some(10));
}

/// What the pass of a character says in what was saved of it.
fn saved_pass(save: &CharacterSave) -> Option<bool> {
    let (_, pass) = save.data.iter().find(|(name, _)| name == "battle-pass")?;
    let Some(kinetix_core::Data::Map(fields)) = pass else {
        return None;
    };
    Some(fields.get("premium") == Some(&kinetix_core::Data::Flag(true)))
}

/// The first season of the battle pass, since a few days ago.
fn begin_season(game: &Game) {
    use kinetix_data::pass::PassBook;
    let main = include_str!("../../../../data/systems/battle-pass/battle-pass.toml")
        .replace("enabled = false", "enabled = true");
    let season =
        include_str!("../../../../data/systems/battle-pass/seasons/01-the-dragon-road.toml");
    {
        let mut world = game.world.borrow_mut();
        let today = kinetix_core::Moment::of(world.unix_time()).date.plus(-3);
        let first = format!(
            "first_day = \"{}-{:02}-{:02}\"",
            today.year, today.month, today.day
        );
        let season = season.replace("# first_day = \"2027-02-01\"", &first);
        let passes = PassBook::read(&main, &[("1".into(), season)]).unwrap();
        world.passes = std::sync::Arc::new(passes);
    }
}

#[tokio::test]
async fn the_premium_battle_pass_is_saved_with_its_receipt() {
    use kinetix_data::pass::PassBook;
    let (mut game, mut requests) =
        store("[[product]]\nname = \"Premium\"\nservice = \"battle-pass\"\nprice = 750");
    begin_season(&game);
    let mut hero = character(1, 1020);
    hero.progress.vocation = 4;
    let mut inbox = enter((&mut game, &mut requests), 1, hero).await;
    let id = player(&game, 1);
    let coins = Coins {
        regular: 1_000,
        ..Coins::default()
    };
    game.world.borrow_mut().take_orders();
    game.world.borrow_mut().set_coins(id, coins);
    whole_saves(&mut requests);
    drain(&mut inbox);

    buy(&mut game, "Premium", StoreAnswer::None);
    let (bill, reply) = next_charge(&mut requests).unwrap();
    assert_eq!((bill.price.coins, &bill.goods), (750, &Goods::InGame));
    // Nothing is given before it is paid.
    let has_it = |game: &Game| game.world.borrow_mut().battle_pass(id).unwrap().premium;
    assert!(!has_it(&game));
    reply(Charge::Paid {
        number: 91,
        coins,
        premium_until: None,
    });
    hear(&mut game).await;
    assert!(has_it(&game));
    assert!(tells(&drain(&mut inbox), "You have purchased Premium"));
    game.save_due(game.now());
    let saved = saves(&mut requests);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0][0].purchases, [91]);
    assert_eq!(saved_pass(&saved[0][0]), Some(true));

    // Not twice, and nothing is charged for trying.
    buy(&mut game, "Premium", StoreAnswer::None);
    assert!(next_charge(&mut requests).is_none());
    assert!(tells(
        &drain(&mut inbox),
        "already have the Premium Battle Pass"
    ));

    // The page does not show it while the pass is off.
    let page = |game: &mut Game, inbox: &mut Receiver<Vec<u8>>| {
        ask_store(game, StoreRequest::Open);
        tells(&drain(inbox), "Premium")
    };
    assert!(page(&mut game, &mut inbox));
    let mut off = PassBook::clone(&game.world.borrow().passes);
    off.enabled = false;
    game.world.borrow_mut().passes = std::sync::Arc::new(off);
    assert!(!page(&mut game, &mut inbox));
}

#[tokio::test]
async fn the_window_of_the_battle_pass_shows_it_and_opens_its_chests() {
    use kinetix_protocol::{ExtendedRequest, PassRequest};
    let (mut game, mut requests) =
        store("[[product]]\nname = \"Premium\"\nservice = \"battle-pass\"\nprice = 750");
    begin_season(&game);
    let mut hero = character(1, 1020);
    hero.progress.vocation = 4;
    let mut inbox = enter((&mut game, &mut requests), 1, hero).await;
    game.flush();
    let ask = |game: &mut Game, request| {
        say(game, 1, ClientMessage::Extended(request));
        game.flush();
    };
    // Nobody else hears of it.
    ask(&mut game, ExtendedRequest::Pass(PassRequest::Open));
    assert!(!tells(&drain(&mut inbox), "The Dragon Road"));
    ask(&mut game, ExtendedRequest::Hello);
    assert!(tells(&drain(&mut inbox), "notice\t1\t0"));

    ask(&mut game, ExtendedRequest::Pass(PassRequest::Open));
    let shown = drain(&mut inbox);
    let offer = game.world.borrow().catalog.offers[0].number;
    for text in [
        "state\nseason\t1\tThe Dragon Road\t8\t1\t",
        "\nroad\t0\t0\t60\t100\t0\nexchange\t4\t0\n",
        &format!("\noffer\t{offer}\tPremium\n"),
        "\nrank\tdaily\t30\t1\t1\nrank\tbronze\t100\t2\t0\n",
        "\nmission\t1\tbronze-",
        "\npurse\t0\n",
        "shop\nware\t1800\t0\toutfit\t1612\t1\t3\t",
        "\nware\t400\t0\titem\t28675\t1\t0\t",
        "prizes\nprize\t1\t1\twildcards\t0\t2\t0\t\t0\n",
        // Of the vocation of who looks at it: a knight.
        "\t1\titem\t28552\t1\t500\t",
        "\nprize\t60\t1\toutfit\t1444\t1\t3\t",
    ] {
        assert!(tells(&shown, text), "{text:?}");
    }

    let id = player(&game, 1);
    let points = |points| {
        let mut world = game.world.borrow_mut();
        let hero = world.creature_mut(id).unwrap();
        hero.player_mut().unwrap().pass.points = points;
    };
    points(250);
    let chest =
        |level, is_premium| ExtendedRequest::Pass(PassRequest::Collect { level, is_premium });
    ask(&mut game, chest(1, true));
    let refused = drain(&mut inbox);
    assert!(tells(
        &refused,
        "problem\tcollect\tThis prize is only for who"
    ));
    ask(&mut game, chest(4, false));
    assert!(tells(
        &drain(&mut inbox),
        "problem\tcollect\tYou need to reach level 4"
    ));
    let whole = game.world.borrow_mut().battle_pass(id).unwrap().clone();
    assert!(whole.missions.iter().all(|it| !it.done));

    // What is beyond the road is for the shop.
    {
        let mut world = game.world.borrow_mut();
        let player = world.creature_mut(id).unwrap().player_mut().unwrap();
        player.pass.points = 6_300;
    }
    let buy = |place, price| ExtendedRequest::Pass(PassRequest::Buy { place, price });
    ask(&mut game, buy(0, 1_800));
    assert!(tells(
        &drain(&mut inbox),
        "problem\tbuy\tYou do not have enough"
    ));
    ask(&mut game, buy(4, 200));
    let bought = drain(&mut inbox);
    assert!(tells(&bought, "done\tbuy") && tells(&bought, "\npurse\t100\n"));
    assert!(tells(&bought, "shop\nware"));

    // An exchange asks for the price that was told.
    let daily = whole.missions.last().unwrap();
    let exchange = |price| {
        ExtendedRequest::Pass(PassRequest::Exchange {
            week: 0,
            key: daily.key.clone(),
            price,
        })
    };
    ask(&mut game, exchange(5));
    assert!(tells(&drain(&mut inbox), "problem\texchange\t"));
    ask(&mut game, exchange(0));
    let done = drain(&mut inbox);
    assert!(tells(&done, "done\texchange") && tells(&done, "\nexchange\t3\t"));

    // Too many requests at once are refused, and nothing breaks.
    let mut answers = Vec::new();
    for _ in 0..40 {
        ask(&mut game, ExtendedRequest::Pass(PassRequest::Look));
        answers.extend(drain(&mut inbox));
    }
    assert!(tells(&answers, "problem\tlook\tYou are too fast"));

    // While the pass is off its window has nothing.
    game.clients
        .get()
        .by_player
        .get_mut(&id)
        .unwrap()
        .pass_window
        .allowance
        .rest();
    game.world.borrow_mut().passes = std::sync::Arc::default();
    ask(&mut game, ExtendedRequest::Pass(PassRequest::CollectAll));
    let off = drain(&mut inbox);
    assert!(tells(&off, "problem\tcollect-all\tThere is no battle pass"));
    assert!(tells(&off, "state") && !tells(&off, "state\n"));
}

#[tokio::test]
async fn pages_show_what_can_be_bought_and_prices_are_kept() {
    let (mut game, mut requests) = store(
        r#"
        [[product]]
        name = "Boost"
        service = "xp-boost"
        price = 30
        group = "Power"
        [[product]]
        name = "New Name"
        service = "name-change"
        price = 250
        "#,
    );
    let mut buyer = character(1, 1020);
    buyer.progress.position = Position::new(1019, 1006, 7);
    let mut inbox = enter((&mut game, &mut requests), 1, buyer).await;
    let id = player(&game, 1);
    game.world.borrow_mut().take_orders();
    game.flush();
    drain(&mut inbox);

    ask_store(&mut game, StoreRequest::Open);
    let page = drain(&mut inbox);
    for text in ["Goods", "Boost", "Power", "New Name"] {
        assert!(tells(&page, text), "{text}");
    }
    // The client asks for more at once, but not for so many.
    for _ in 0..7 {
        say(&mut game, 1, ClientMessage::Store(StoreRequest::Open));
    }
    assert!(!tells(&drain(&mut inbox), "You are exhausted."));
    say(&mut game, 1, ClientMessage::Store(StoreRequest::Open));
    assert!(tells(&drain(&mut inbox), "You are exhausted."));
    ask_store(
        &mut game,
        StoreRequest::Show {
            target: StoreTarget::Search("sword".into()),
            sorting: 0,
        },
    );
    assert!(tells(&drain(&mut inbox), "No results found for \"sword\"."));

    // The price rose since the page was shown.
    game.world.borrow_mut().set_coins(
        id,
        Coins {
            regular: 1_000,
            ..Coins::default()
        },
    );
    let boost = game.world.borrow().catalog.offers[0];
    let bought = game
        .world
        .borrow_mut()
        .deliver_offer(id, &boost, &Choice::None);
    assert_eq!(bought, Ok(()));
    game.world
        .borrow_mut()
        .set_store_boost(id, Some(0), Some(0));
    buy(&mut game, "Boost", StoreAnswer::None);
    assert!(tells(
        &drain(&mut inbox),
        "The price of this product has changed."
    ));
    assert!(next_charge(&mut requests).is_none());
    // The page came again, with the new one.
    buy(&mut game, "Boost", StoreAnswer::None);
    let (bill, reply) = next_charge(&mut requests).unwrap();
    assert_eq!(bill.price.coins, 45);
    reply(Charge::Gone);
    hear(&mut game).await;
    assert!(drain(&mut inbox).contains(&STORE_TROUBLE));

    // Names are looked at before they are paid.
    buy(&mut game, "New Name", StoreAnswer::Name("Tibia God".into()));
    assert!(tells(&drain(&mut inbox), "You can't use the word 'god'"));
    buy(
        &mut game,
        "New Name",
        StoreAnswer::Name("ann of the north".into()),
    );
    assert!(tells(&drain(&mut inbox), "more than 2 spaces"));
    buy(
        &mut game,
        "New Name",
        StoreAnswer::Name("ann  north".into()),
    );
    drain(&mut inbox);
    buy(&mut game, "New Name", StoreAnswer::Name("ann north".into()));
    let (bill, _reply) = next_charge(&mut requests).unwrap();
    let named = Goods::Name {
        name: "Ann North".into(),
        hides_old: false,
    };
    assert_eq!(bill.goods, named);
}

const BAZAAR: u8 = 0x80;

fn seller() -> Character {
    let mut seller = character(1, 1020);
    // Where the locker protects.
    seller.progress.position = Position::new(1020, 1006, 7);
    seller
}

fn sells(game: &mut Game) {
    let mut world = game.world.borrow_mut();
    let text = include_str!("../../../../data/systems/char-bazaar/char-bazaar.toml");
    world.bazaar = Some(kinetix_data::bazaar::BazaarRules::read(text).unwrap());
}

/// Sends a message of the window of the bazaar.
fn ask(game: &mut Game, bytes: &[u8]) {
    let whole = [&[0x76], bytes].concat();
    game.bazaar.rest();
    say(game, 1, ClientMessage::parse(&whole).unwrap());
}

fn setup(game: &Game, action: u8, price: u32) -> Vec<u8> {
    let world = game.world.borrow();
    let end = world.sale_times(&world.bazaar.unwrap()).ends[0];
    let end = u32::try_from(end).unwrap();
    let mut bytes = vec![action];
    bytes.extend(price.to_le_bytes());
    bytes.extend(end.to_le_bytes());
    // A coin and what it says of its blessings.
    bytes.extend([1, 101, 0, 0, 1, 0, 3]);
    bytes
}

/// Answers what the bazaar asked the database.
async fn tell_outlook(game: &mut Game, requests: &mut Requests, coins: u32) {
    loop {
        if let Request::SaleOutlook { reply, .. } = requests.recv().await.unwrap() {
            let outlook = kinetix_db::Outlook {
                is_offered: true,
                coins: Coins {
                    transferable: coins,
                    ..Coins::default()
                },
                ..kinetix_db::Outlook::default()
            };
            reply.send(Ok(outlook)).unwrap();
            break;
        }
    }
    let news = game.bazaar.next().await;
    game.hear_of_bazaar(news);
    game.flush();
}

fn has_text(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|it| it == text.as_bytes())
}

#[tokio::test]
async fn the_window_of_the_bazaar_shows_and_checks() {
    let (mut game, mut requests) = game();
    sells(&mut game);
    let mut inbox = enter((&mut game, &mut requests), 1, seller()).await;
    drain(&mut inbox);
    // The client asks for both at once.
    say(&mut game, 1, ClientMessage::parse(&[0x76, 0]).unwrap());
    say(&mut game, 1, ClientMessage::parse(&[0x76, 1]).unwrap());
    assert!(!has_text(&drain(&mut inbox), "Tester 1"));
    tell_outlook(&mut game, &mut requests, 50).await;
    let shown = drain(&mut inbox);
    assert_eq!(shown[..2], [BAZAAR, 0]);
    assert!(has_text(&shown, "Tester 1") && has_text(&shown, "protection zone"));
    let at = |text: &str| {
        shown
            .windows(text.len())
            .position(|it| it == text.as_bytes())
    };
    assert!(at("Tester 1") < at("Blessings active: 0/7"));

    for (price, coins, problem) in [
        (57, 50, None),
        (57, 49, Some("Condition not fulfilled: You need to have")),
        (56, 50, Some("The starting price must be at least 57")),
    ] {
        let check = setup(&game, 2, price);
        ask(&mut game, &check);
        tell_outlook(&mut game, &mut requests, coins).await;
        let answer = drain(&mut inbox);
        match problem {
            None => assert_eq!(answer, [BAZAAR, 4, 50, 0, 0]),
            Some(problem) => assert!(has_text(&answer, problem), "{answer:?}"),
        }
    }
    // What is not whole is told at once.
    ask(&mut game, &[3, 1, 2]);
    assert!(has_text(&drain(&mut inbox), "not available"));
    assert!(game.world.borrow().player_named("Tester 1").is_some());
}

#[tokio::test]
async fn who_is_sold_leaves_saved_before_it_is_on_sale() {
    for is_sold in [true, false] {
        let (mut game, mut requests) = game();
        sells(&mut game);
        let mut inbox = enter((&mut game, &mut requests), 1, seller()).await;
        drain(&mut inbox);
        let confirm = setup(&game, 3, 57);
        ask(&mut game, &confirm);
        tell_outlook(&mut game, &mut requests, 50).await;
        assert!(game.world.borrow().player_named("Tester 1").is_none());
        assert!(!inbox.is_closed(), "it waits to hear how it went");

        let Request::Save(save) = requests.recv().await.unwrap() else {
            panic!("it was not saved first");
        };
        assert_eq!(coins(&save.characters[0]), 50);
        let Request::List { listing, reply } = requests.recv().await.unwrap() else {
            panic!("it is not on sale");
        };
        assert_eq!((listing.account, listing.character), (1, 1));
        assert_eq!((listing.fee, listing.start_bid), (50, 57));
        assert_eq!(listing.end_at, listing.start_at + 86_400);
        let expected = kinetix_db::Highlight::Item {
            type_id: COIN,
            tier: 0,
            amount: 50,
        };
        assert_eq!(listing.highlights[0], expected);
        assert_eq!(listing.highlights.len(), 2);
        let outcome = match is_sold {
            true => kinetix_db::Listed::Done,
            false => kinetix_db::Listed::TooFewCoins,
        };
        reply.send(Ok(outcome)).unwrap();
        let news = game.bazaar.next().await;
        game.hear_of_bazaar(news);
        let why = if is_sold { 4 } else { 0 };
        assert_eq!(drain(&mut inbox), [SESSION_END, why]);
        assert!(inbox.is_closed());

        let mut again = arrive(&mut game, 2, &seller());
        if is_sold {
            loop {
                if let Request::Load { reply, .. } = requests.recv().await.unwrap() {
                    reply.send(Err(LoadError::OnSale)).unwrap();
                    break;
                }
            }
            let loaded = game.loads.join_next().await.unwrap();
            game.finish_load(loaded);
            let refusal = drain(&mut again);
            assert_eq!(refusal[0], REFUSED);
            assert!(has_text(
                &refusal,
                "You cannot log in with an auctioned character!"
            ));
        } else {
            answer(&mut game, &mut requests, seller()).await;
            assert!(has_text(
                &drain(&mut again),
                "Your character is not on sale"
            ));
        }
    }
}

#[tokio::test]
async fn sales_are_closed_by_the_clock() {
    let (mut game, mut requests) = game();
    let _inbox = enter((&mut game, &mut requests), 1, seller()).await;
    while requests.try_recv().is_ok() {}
    game.close_sales(0);
    game.close_sales(100_000);
    let Request::CloseSales { reply, .. } = requests.try_recv().unwrap() else {
        panic!("nobody looked at the sales");
    };
    assert!(requests.try_recv().is_err(), "one at a time");
    let closed = kinetix_db::Closed {
        sold: vec![9],
        accounts: vec![1],
        ..kinetix_db::Closed::default()
    };
    reply.send(Ok(closed)).unwrap();
    let news = game.bazaar.next().await;
    game.hear_of_bazaar(news);
    game.start_orders();
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::Coins { account: 1, .. })
    ));
    game.close_sales(59_999);
    assert!(requests.try_recv().is_err(), "once a minute");
    game.close_sales(60_000);
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::CloseSales { .. })
    ));
}

#[tokio::test]
async fn new_characters_begin_in_the_town_of_the_owner() {
    const ELSEWHERE: (u32, u16) = (1, 1020);
    let begins = async |town: &str, change: fn(&mut Character)| {
        let (mut game, mut requests) = game();
        game.world.borrow_mut().rules.starting_town = town.into();
        let mut who = character(1, 1020);
        change(&mut who);
        let _inbox = enter((&mut game, &mut requests), 1, who).await;
        let world = game.world.borrow();
        let creature = world.creature(game.players[&SessionId(1)]).unwrap();
        (creature.player().unwrap().town, creature.position().x)
    };
    let there = (33, BEGINNINGS_AT.x);
    assert_eq!(begins("Beginnings", |_| ()).await, there);
    // Only the first time, without a vocation, and not the staff.
    let been = begins("Beginnings", |who| who.last_login = 5).await;
    let knight = begins("Beginnings", |who| who.progress.vocation = 4).await;
    let staff = begins("Beginnings", |who| who.progress.is_staff = true).await;
    assert_eq!([been, knight, staff], [ELSEWHERE; 3]);
    // The website decides if the owner leaves it, or the map has no such town.
    assert_eq!(begins("", |_| ()).await, ELSEWHERE);
    assert_eq!(begins("Atlantis", |_| ()).await, ELSEWHERE);
}
