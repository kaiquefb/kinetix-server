// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! Kinetix server executable: configuration, startup and shutdown.

mod backup;
mod banner;
mod client;
mod config;
mod game;
mod guests;
mod status;

use std::{
    collections::HashSet,
    env,
    ffi::{OsStr, OsString},
    fs,
    fs::File,
    path::Path,
    path::PathBuf,
    sync::Arc,
    time::Duration,
    time::Instant,
};

use anyhow::{Context, Result};
use kinetix_core::Data;
use kinetix_data::{
    atlas::Atlas,
    bazaar::BazaarRules,
    calendar::CalendarRules,
    catalog::Catalog,
    digging::Digging,
    draws::DrawRules,
    festivals,
    guilds::GuildRules,
    houses, imbuements,
    instances::InstanceRules,
    items::ItemTypes,
    map::MapBuilder,
    pass::PassBook,
    proficiency::Proficiencies,
    raids::{self, Raid},
    rewards::RewardRules,
    rules::WorldRules,
    spawns::{self, Spawn},
    tasks::TaskRules,
    zones,
};
use kinetix_db::{Address, Database, Estate, Opened, Storage, StorageError};
use kinetix_game::{Store, World};
use kinetix_lua::Folders;
use kinetix_net::{ConnectionError, HandshakeConfig};
use kinetix_protocol::RsaKey;
use tokio::{
    net::TcpListener,
    signal,
    sync::{Semaphore, mpsc, watch},
    time::timeout,
};
use tracing::{debug, info, warn};
use tracing_subscriber::EnvFilter;

use backup::{Keeper, Place};
use client::Services;
use config::Config;
use game::Command;
use guests::Guests;

const LOGIN_DEADLINE: Duration = Duration::from_secs(10);
/// Commands waiting for the game thread. When full, connections wait.
const COMMAND_QUEUE: usize = 4096;
/// Connections beyond the most there may be, only to tell clients to wait.
const DOORSTEP: usize = 256;
/// Time clients have to receive their last message on shutdown.
const GOODBYE: Duration = Duration::from_secs(3);

#[tokio::main]
async fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let words: Vec<_> = env::args_os().skip(1).collect();
    let words: Vec<_> = words.iter().map(OsString::as_os_str).collect();
    match words.as_slice() {
        [word, rest @ ..] if *word == "copy" => {
            let config = Config::load(configuration(rest))?;
            keeper(&config)?.copy().await?;
            Ok(())
        }
        [word, copy, rest @ ..] if *word == "restore" => {
            let config = Config::load(configuration(rest))?;
            keeper(&config)?.restore(Path::new(copy)).await
        }
        words => {
            banner::show();
            run(Config::load(configuration(words))?).await
        }
    }
}

/// The file the last word names, or the usual one.
fn configuration<'a>(words: &[&'a OsStr]) -> &'a Path {
    Path::new(words.first().copied().unwrap_or(OsStr::new("config.toml")))
}

/// Who copies the databases and puts copies back.
fn keeper(config: &Config) -> Result<Keeper> {
    let settings = config.backup.clone();
    let settings = settings.context("the configuration has no [backup]")?;
    let database = &config.database;
    let place = Place {
        host: database.host.clone(),
        port: database.port,
        user: database.user.clone(),
        password: database.password.clone(),
        game: database.name.clone(),
        website: database.website.clone(),
        world: config.world.id,
    };
    Ok(Keeper::new(place, settings))
}

async fn run(config: Config) -> Result<()> {
    let key = &config.network.rsa_key;
    let pem =
        fs::read_to_string(key).with_context(|| format!("could not read {}", key.display()))?;
    let name = config.world.name.as_str().into();
    let handshake = HandshakeConfig {
        rsa: RsaKey::from_pem(&pem)?,
        world_name: config.world.name.clone(),
        deadline: LOGIN_DEADLINE,
    };
    let address = Address {
        host: &config.database.host,
        port: config.database.port,
        user: &config.database.user,
        password: &config.database.password,
        world: config.world.id,
        name: &config.database.name,
        website: &config.database.website,
    };
    let unopened = || format!("could not open the database {:?}", config.database);
    let keeper = config.backup.is_some().then(|| keeper(&config));
    let keeper = keeper.transpose()?;
    if let Some(keeper) = &keeper
        && Database::is_outdated(address)
            .await
            .with_context(unopened)?
    {
        info!("copying the databases first: this version changes the tables");
        keeper.copy().await?;
    }
    let database = Database::open(address)
        .await
        .with_context(unopened)?
        .welcoming_after(config.world.welcome_back_after);
    let mut world = load_world(&config.data)?;
    let database = match &world.bazaar {
        Some(rules) => database.awaiting_payment_for(rules.payment_days),
        None => database,
    };
    world.rates = config.rates.check()?;
    world.name = name;
    world.realm = config.world.pvp.into();
    world.store_images = config.network.store_images.into();
    let monsters = read_spawns(config.data.along("monster"))?;
    let npcs = read_spawns(config.data.along("npc"))?;
    let listener = TcpListener::bind(config.network.listen)
        .await
        .with_context(|| format!("could not listen on {}", config.network.listen))?;

    let page = match config.status {
        Some(status) => Some(status.listener().await?),
        None => None,
    };

    // Only now: from here on, another server on the same database has to stop.
    let Opened {
        storage,
        data,
        guilds,
        estate,
        market,
        sales,
        credited,
        task: mut saving,
    } = Storage::start(database.clone())
        .await
        .context("could not start saving")?;
    world.number_items_from(storage.first_item());
    world.data = Store::loaded(data);
    note_towns(&mut world);
    check_starting_town(&world);
    for (product, sold) in sales {
        world.count_sales(&product, sold);
    }
    world.load_guilds(guilds);
    open_houses(&mut world, estate);
    info!("{} offers in the market", market.offers.len());
    world.open_the_market(market.offers, market.deals);
    follow_festivals(&mut world, &config.world)?;
    let scripts = Folders {
        ported: Some(config.data.folder.clone()).filter(|folder| folder.join("npcs").exists()),
        own: config.data.folder,
    };

    let (commands, inbox) = mpsc::channel(COMMAND_QUEUE);
    let (beat, beats) = watch::channel(game::Beat::default());
    let meter = storage.meter();
    let spawns = [monsters, npcs];
    let (most, connections) = (config.world.max_players, config.network.max_connections);
    if most >= connections {
        warn!(
            "max_connections ({connections}) leaves nobody a connection to wait in line with: \
             it should be well above max_players ({most})"
        );
    }
    let room = game::Room::new(most, config.world.max_players_for_free);
    let saved_in = (storage, credited);
    let game = game::start(world, saved_in, scripts, spawns, room, (inbox, beat))
        .await
        .context("could not start the game")?;
    let services = Arc::new(Services {
        handshake,
        database,
        game: commands.clone(),
        strangers: Semaphore::new(config.network.max_connections.div_ceil(4)),
        doorstep: Semaphore::new(DOORSTEP),
    });
    let guests = Guests::new(config.network.max_per_address);
    let slots = Arc::new(Semaphore::new(config.network.max_connections));
    let board = status::Board::new(config.world.name);
    let sources = status::Sources {
        beats,
        storage: meter,
        commands: commands.downgrade(),
        slots: Arc::clone(&slots),
        max_connections: config.network.max_connections,
        copies: keeper.as_ref().map(|keeper| Arc::clone(&keeper.copies)),
    };
    if let Some(keeper) = keeper {
        tokio::spawn(keeper.keep());
    }
    tokio::spawn(status::watch(sources, Arc::clone(&board)));
    if let Some(page) = page {
        info!("how the server is: http://{}/", page.local_addr()?);
        tokio::spawn(status::serve(page, board));
    }
    info!("listening on {}", listener.local_addr()?);

    let mut saved = None;
    tokio::select! {
        () = serve(listener, services, Arc::clone(&slots), guests) => {}
        result = shutdown_requested() => result?,
        // It only ends by itself when it cannot go on, and playing without
        // saving would be worse than stopping.
        result = &mut saving => saved = Some(result),
    }
    info!("shutting down");
    // An error means the game thread is already gone, which the join reports.
    let _ = commands.send(Command::Shutdown).await;
    let joined = tokio::task::spawn_blocking(move || game.join()).await?;
    // With the game gone nothing else can be asked to be saved.
    let saved = match saved {
        Some(result) => result,
        None => saving.await,
    };
    anyhow::ensure!(joined.is_ok(), "the game thread crashed");
    // Every connection holds a slot until its last message is out.
    let everyone = u32::try_from(config.network.max_connections)?;
    if timeout(GOODBYE, slots.acquire_many(everyone))
        .await
        .is_err()
    {
        warn!("some clients did not disconnect in time");
    }
    let result: Result<(), StorageError> = saved.context("saving crashed")?;
    result.context("could not save everything")?;
    info!("everything is saved");
    Ok(())
}

/// What a list says, or which file has the mistake.
fn understood<T>(read: Result<T, String>, path: &Path) -> Result<T> {
    read.map_err(anyhow::Error::msg)
        .with_context(|| format!("invalid file {}", path.display()))
}

fn load_world(files: &config::Data) -> Result<World> {
    let start = Instant::now();
    let read =
        |path: &Path| fs::read(path).with_context(|| format!("could not read {}", path.display()));
    let invalid = |path: &Path| format!("invalid file {}", path.display());
    let (appearances, rules) = (files.item("appearances.dat"), files.item("items.xml"));
    let mut types =
        ItemTypes::from_appearances(&read(&appearances)?).with_context(|| invalid(&appearances))?;
    types
        .apply_xml(&read(&rules)?)
        .with_context(|| invalid(&rules))?;
    anyhow::ensure!(!files.map.is_empty(), "the configuration names no map");
    let mut map = MapBuilder::new(&types);
    for path in files.maps() {
        let file =
            File::open(&path).with_context(|| format!("could not open {}", path.display()))?;
        map.read(file).with_context(|| invalid(&path))?;
    }
    let map = map.finish();
    info!(
        "world loaded in {:.2?}: {} item types, {} tiles, {} MB",
        start.elapsed(),
        types.count(),
        map.tile_count(),
        map.heap_bytes() / (1024 * 1024)
    );
    if map.unknown_items > 0 {
        warn!(
            "{} map items left out: the client does not know them",
            map.unknown_items
        );
    }
    let mut world = World::new(map, types);
    let text = |path: &Path| {
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))
    };
    for path in files.along("house") {
        let houses = houses::read(&text(&path)?).with_context(|| invalid(&path))?;
        world.load_houses(houses);
    }
    let mut zones: Vec<zones::Zone> = Vec::new();
    for path in files.along("zones") {
        let more = zones::read(&text(&path)?).with_context(|| invalid(&path))?;
        for zone in more {
            // The tiles of every file carry the same numbers.
            if let Some(known) = zones.iter().find(|it| it.number == zone.number) {
                warn!(
                    "zones {:?} and {:?} have the same number",
                    known.name, zone.name
                );
                continue;
            }
            zones.push(zone);
        }
    }
    for name in world.chart_instances(zones) {
        warn!("zone {name:?} has no tiles on the map");
    }
    let areas = world.instance_grounds().len();
    if areas > 0 {
        let room = world.most_instances();
        info!("{areas} areas for instances, with room for {room} of them at once");
    }
    // A server may go without the rest.
    let there = |path: PathBuf| Some(path).filter(|path| path.exists());
    if let Some(folder) = there(files.folder.join("raids")) {
        world.load_raids(read_raids(&folder)?);
    }
    let store = files.folder.join("systems/store");
    if let Some(path) = there(store.join("store.toml")) {
        let page = |name: &str| {
            fs::read_to_string(store.join(name)).map_err(|error| format!("{name}: {error}"))
        };
        let catalog = Catalog::read(&text(&path)?, page);
        let catalog = catalog.map_err(|problem| anyhow::anyhow!("the store: {problem}"))?;
        info!("the store sells {} products", catalog.products.len());
        world.catalog = Arc::new(catalog);
    }
    if let Some(path) = there(files.item("imbuements.toml")) {
        world.imbuements = understood(imbuements::read(&text(&path)?), &path)?;
    }
    if let Some(path) = there(files.item("foods.toml")) {
        understood(world.provisions.read_foods(&text(&path)?), &path)?;
    }
    if let Some(path) = there(files.item("potions.toml")) {
        understood(world.provisions.read_potions(&text(&path)?), &path)?;
    }
    if let Some(path) = there(files.item("digging.toml")) {
        world.digging = understood(Digging::read(&text(&path)?), &path)?;
    }
    for type_id in world.provisions.types().chain(world.digging.types()) {
        if world.item_types().get(type_id).is_none() {
            warn!("item {type_id}, named by a list in the items folder, does not exist");
        }
    }
    if let Some(path) = there(files.item("proficiencies.json")) {
        let all = Proficiencies::read(&read(&path)?).with_context(|| invalid(&path))?;
        let (count, unknown) = (all.count(), all.unknown());
        info!("{count} kinds of weapon to learn about");
        if unknown > 0 {
            warn!("{unknown} perks of weapons do nothing: this server does not know them");
        }
        world.proficiencies = all;
    }
    for name in ["outfits.toml", "mounts.toml", "familiars.toml"] {
        if let Some(path) = there(files.item(name)) {
            understood(world.wardrobe.read(&text(&path)?), &path)?;
        }
    }
    let board = files.folder.join("systems/task-board");
    if there(board.join("task-board.toml")).is_some() {
        let file = |name: &str| {
            fs::read_to_string(board.join(name)).map_err(|error| format!("{name}: {error}"))
        };
        let rules = TaskRules::read(file).map_err(anyhow::Error::msg);
        world.task_rules = Arc::new(rules.with_context(|| invalid(&board))?);
    }
    let draws = files
        .folder
        .join("systems/creature-draws/creature-draws.toml");
    if let Some(path) = there(draws) {
        world.draw_rules = Arc::new(understood(DrawRules::read(&text(&path)?), &path)?);
    }
    let rewards = files.folder.join("systems/daily-reward/daily-reward.toml");
    if let Some(rewards) = there(rewards) {
        let read = RewardRules::read(&fs::read_to_string(&rewards)?);
        let read = read.map_err(anyhow::Error::msg);
        world.rewards = Arc::new(read.with_context(|| invalid(&rewards))?);
    }
    if let Some(path) = there(files.folder.join("settings.toml")) {
        let settings = text(&path)?;
        world.house_rules = understood(houses::HouseRules::read(&settings), &path)?;
        world.rules = understood(WorldRules::read(&settings), &path)?;
    }
    let bazaar = files.folder.join("systems/char-bazaar/char-bazaar.toml");
    if let Some(path) = there(bazaar) {
        world.bazaar = Some(understood(BazaarRules::read(&text(&path)?), &path)?);
    }
    let guilds = files.folder.join("systems/guilds/guilds.toml");
    if let Some(path) = there(guilds) {
        world.guild_rules = Some(understood(GuildRules::read(&text(&path)?), &path)?);
    }
    if let Some(folder) = there(files.folder.join("systems/battle-pass")) {
        world.passes = Arc::new(understood(read_passes(&folder), &folder)?);
    }
    let instances = files.folder.join("systems/instances/instances.toml");
    if let Some(path) = there(instances) {
        world.instance_rules = understood(InstanceRules::read(&text(&path)?), &path)?;
        for problem in world.instance_problems() {
            warn!("instances: {problem}");
        }
    }
    let festivals = files.folder.join("systems/events/events.toml");
    if let Some(path) = there(festivals) {
        let read = festivals::read(&fs::read_to_string(&path)?).map_err(anyhow::Error::msg);
        world.festivals = Arc::new(read.with_context(|| invalid(&path))?);
    }
    let calendar = files
        .folder
        .join("systems/anniversary-calendar/anniversary-calendar.toml");
    if let Some(path) = there(calendar) {
        let read = CalendarRules::read(&fs::read_to_string(&path)?).map_err(anyhow::Error::msg);
        world.calendar = Arc::new(read.with_context(|| invalid(&path))?);
    }
    let atlas = files.folder.join("systems/cyclopedia-map");
    if there(atlas.join("map.toml")).is_some() {
        let file = |name: &str| {
            fs::read_to_string(atlas.join(name)).map_err(|error| format!("{name}: {error}"))
        };
        let read = Atlas::read(file).map_err(anyhow::Error::msg);
        world.atlas = Arc::new(read.with_context(|| invalid(&atlas))?);
    }
    for problem in world.calendar_problems() {
        warn!("anniversary-calendar: {problem}");
    }
    for problem in world.reward_problems() {
        warn!("daily-reward: {problem}");
    }
    for problem in world.check_task_rules() {
        warn!("task board: {problem}");
    }
    for problem in world.catalog_problems() {
        warn!("store: {problem}");
    }
    Ok(world)
}

/// Leaves the events of the year out if this world has none, or writes them for
/// the website.
fn follow_festivals(world: &mut World, config: &config::World) -> anyhow::Result<()> {
    if !config.festivals {
        world.festivals = Arc::default();
    }
    if let Some(path) = &config.festivals_for_website {
        let events = festivals::for_websites(&world.festivals)?;
        fs::write(path, events).with_context(|| format!("could not write {}", path.display()))?;
    }
    Ok(())
}

/// Tells the owner when new characters cannot begin where they should.
fn check_starting_town(world: &World) {
    let name = &world.rules.starting_town;
    if !name.is_empty() && world.starting_town().is_none() {
        warn!(
            "there is no town {name:?} on the map: new characters begin where the website says; \
             see startingTown in settings.toml"
        );
    }
}

/// Leaves the names of the towns where the website finds them: it does not
/// read the map, and everything else only has their numbers.
fn note_towns(world: &mut World) {
    let towns = world.towns();
    let towns = towns.map(|(id, name, _)| (id.to_string(), Data::Text(name.to_owned())));
    let towns = Data::Map(towns.collect());
    world.data.set("map.towns", Some(towns));
}

/// Gives the houses back what was in them and does what was due since the
/// server last started.
fn open_houses(world: &mut World, estate: Estate) {
    let owned = estate.houses.iter();
    let owned = owned.filter(|house| house.record.owner.is_some()).count();
    let lost = world.furnish_houses(estate.houses, estate.debts);
    if lost > 0 {
        warn!("{lost} houses, or parts of the map in them, are not there any more");
    }
    world.set_epoch(game::unix_time());
    world.note_reopening(estate.last_visit);
    // First, as a guildhall follows whoever leads its guild.
    world.review_guilds();
    let leaders = world.guild_leaders();
    world.settle_houses(estate.funds, &leaders);
    info!("{} houses, {owned} with an owner", world.houses().count());
}

/// The files of a folder with settings, by name.
fn settings_in(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|it| it == "toml") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// Reads the battle pass: what is of every season, and each one of them.
fn read_passes(folder: &Path) -> Result<PassBook, String> {
    let read = |path: &Path| {
        fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
    };
    let main = read(&folder.join("battle-pass.toml"))?;
    let paths = settings_in(&folder.join("seasons"));
    let paths = paths.map_err(|error| format!("seasons: {error}"))?;
    let seasons = paths.iter().map(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok((format!("seasons/{name}"), read(path)?))
    });
    PassBook::read(&main, &seasons.collect::<Result<Vec<_>, String>>()?)
}

/// Reads every file of a folder. One with a mistake is left out; the others
/// count.
fn read_raids(folder: &Path) -> Result<Vec<Raid>> {
    let paths = settings_in(folder);
    let paths = paths.with_context(|| format!("could not read {}", folder.display()))?;
    let mut all: Vec<Raid> = Vec::new();
    for path in paths {
        let read = fs::read_to_string(&path).map_err(anyhow::Error::from);
        match read.and_then(|text| raids::read(&text).map_err(anyhow::Error::msg)) {
            Ok(raids) => all.extend(raids),
            Err(error) => warn!("{} is left out: {error:#}", path.display()),
        }
    }
    let mut names = HashSet::new();
    all.retain(|raid| {
        let is_new = names.insert(raid.name.to_lowercase());
        if !is_new {
            warn!("there is more than one raid called {:?}", raid.name);
        }
        is_new
    });
    info!("{} raids", all.len());
    Ok(all)
}

fn read_spawns(paths: impl Iterator<Item = PathBuf>) -> Result<Vec<Spawn>> {
    let mut all = Vec::new();
    for path in paths {
        let text = fs::read_to_string(&path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let more = spawns::read(&text);
        all.append(&mut more.with_context(|| format!("invalid file {}", path.display()))?);
    }
    Ok(all)
}

async fn serve(
    listener: TcpListener,
    services: Arc<Services>,
    slots: Arc<Semaphore>,
    guests: Arc<Guests>,
) {
    loop {
        let (stream, address) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                // Usually out of sockets: wait instead of spinning.
                warn!("could not accept a connection: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let slot = Arc::clone(&slots).try_acquire_owned().ok();
        let Some(place) = guests.welcome(address.ip()) else {
            debug!("{address} refused: too many connections of the same address");
            continue;
        };
        let services = Arc::clone(&services);
        tokio::spawn(async move {
            let result = match &slot {
                Some(_) => client::serve(stream, address, &services).await,
                None => client::turn_away(stream, address, &services).await,
            };
            match result {
                Ok(()) => {}
                // To the player it looks as if the server were down.
                Err(ConnectionError::WrongWorld) => warn!(
                    "{address} came for another world: the website must give it the name of this one, {:?}",
                    services.handshake.world_name
                ),
                Err(ConnectionError::Browser) => info!(
                    "{address} is a browser, and this port is only for the game: how the server is doing is at the address in [status]"
                ),
                Err(error) => debug!("{address} disconnected: {error}"),
            }
            drop((place, slot));
        });
    }
}

#[cfg(windows)]
async fn shutdown_requested() -> Result<()> {
    let mut console_break = signal::windows::ctrl_break()?;
    tokio::select! {
        result = signal::ctrl_c() => result?,
        _ = console_break.recv() => {}
    }
    Ok(())
}

#[cfg(unix)]
async fn shutdown_requested() -> Result<()> {
    let mut terminate = signal::unix::signal(signal::unix::SignalKind::terminate())?;
    tokio::select! {
        result = signal::ctrl_c() => result?,
        _ = terminate.recv() => {}
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_seasons_of_the_battle_pass_come_from_their_folder() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/systems/battle-pass");
        let passes = read_passes(&folder).unwrap();
        assert_eq!(passes.seasons[0].season, 1);
        let told = read_passes(&folder.join("seasons")).unwrap_err();
        assert!(told.contains("battle-pass.toml"), "{told}");
    }
}
