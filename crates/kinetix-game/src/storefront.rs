// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! What the store sells to each player, for how much, and how it is given.
//!
//! Everything that could go wrong is looked at before anything is given, so
//! that a product is given whole or not at all.

use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use kinetix_core::{Attribute, Attributes, Data, Moment, Outfit};
use kinetix_data::catalog::{Catalog, Offer, Service, Ware};

use crate::{
    Creature, CreatureId, GameEvent, HirelingDress, Job, MOST_HIRELINGS, MessageKind, Player,
    World,
    boost::MOST_SECONDS,
    hireling::DRESSES,
    house::{AMOUNT, DECORATION_KIT, DESCRIPTION, PACKED},
    item::Place,
    prey::MOST_CARDS,
};

/// Times a character can have each blessing.
const MOST_BLESSINGS: u8 = 5;
const TWIST_OF_FATE: u8 = 1;
/// All but the Twist of Fate, which is only of PvP and sold alone.
const REGULAR_BLESSINGS: std::ops::RangeInclusive<u8> = 2..=8;
/// Tokens that take the reward of the day anywhere.
const MOST_REWARD_TOKENS: u32 = 90;
pub(crate) const REWARD_TOKENS: &str = "storage.14901";
pub(crate) const COSMETIC_TOKENS: &str = "daily-reward.cosmetic-tokens";
/// How many experience boosts were bought, and on which day.
const BOOSTS: &str = "store.boosts-bought";
const BOOST_DAY: &str = "store.boost-day";
/// What was bought for the house: how many of each thing.
const HOUSE_ITEMS: &str = "store.house-items";
/// Holds a character until it chooses another name, for free.
const NAME_LOCK: &str = "namelock";

const BOOST_PERCENT: u16 = 50;
const BOOST_SECONDS: u32 = 3_600;
const TELEPORT: u16 = 11;
const BLUE: u16 = 13;
const GREEN: u16 = 15;
/// What everyone may wear.
const CITIZEN: (u16, u16) = (128, 136);

const UNAVAILABLE: &str = "This product is not available for this character.";

/// Why something cannot be bought.
pub(crate) type Problem = Cow<'static, str>;

/// What the player answered about a product that asks for something.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    #[default]
    None,
    Hire {
        name: String,
        is_male: bool,
    },
    /// A hireling, by its number, and its new name.
    Rename(u64, String),
    /// A hireling that changes its sex.
    Reshape(u64),
}

/// Something to be put in the store inbox.
pub(crate) struct Piece {
    type_id: u16,
    count: u16,
    /// What a kit has inside, and how much of it if that matters.
    packed: Option<(u16, Option<u16>)>,
}

impl Piece {
    pub(crate) fn plain(type_id: u16, count: u16) -> Self {
        Self {
            type_id,
            count,
            packed: None,
        }
    }

    pub(crate) fn kit(inside: u16, amount: Option<u16>) -> Self {
        Self {
            type_id: DECORATION_KIT,
            count: 1,
            packed: Some((inside, amount)),
        }
    }
}

/// A name with every word beginning with a capital, and no spaces to spare.
#[must_use]
pub fn tidy_name(name: &str) -> String {
    let words = name.split_whitespace().map(|word| {
        let mut letters = word.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        first.chain(letters.flat_map(char::to_lowercase)).collect()
    });
    words.collect::<Vec<String>>().join(" ")
}

/// A word that is not allowed in a name, on its own or spelled with spaces.
pub(crate) fn forbidden<'a>(name: &str, words: &'a [Box<str>]) -> Option<&'a str> {
    let whole: String = name.split_whitespace().collect();
    let is_there = |word: &&str| {
        let mut parts = name.split_whitespace();
        parts.any(|part| part.eq_ignore_ascii_case(word)) || whole.eq_ignore_ascii_case(word)
    };
    words.iter().map(|word| &**word).find(is_there)
}

/// Why a hireling cannot have a name.
#[must_use]
pub fn hireling_name_problem(name: &str, words: &[Box<str>]) -> Option<Problem> {
    if !(3..=18).contains(&name.chars().count()) {
        return Some("The length of the hireling name must be between 3 and 18 characters.".into());
    }
    if name.starts_with(' ') {
        return Some("The hireling name can't have whitespace at begin.".into());
    }
    if name.contains(|letter: char| !letter.is_ascii_alphabetic() && letter != ' ') {
        return Some("The hireling name has invalid characters".into());
    }
    if name.matches(' ').count() > 1 {
        return Some("The hireling name have more than 1 whitespace.".into());
    }
    let word = forbidden(name, words)?;
    Some(format!("You can't use word \"{word}\" in your hireling name.").into())
}

impl Player {
    #[must_use]
    pub fn cosmetic_tokens(&self) -> u32 {
        self.count(COSMETIC_TOKENS)
    }

    #[must_use]
    pub fn reward_tokens(&self) -> u32 {
        self.count(REWARD_TOKENS)
    }

    /// What it bought for its house, and how many of each.
    /// Nothing tells of what was bought before this was counted.
    #[must_use]
    pub fn house_items(&self) -> Vec<(u16, u8)> {
        let Some(Data::Map(all)) = self.data.get(HOUSE_ITEMS) else {
            return Vec::new();
        };
        let read = all.iter().filter_map(|(type_id, count)| {
            let count = u8::try_from(count.whole()?).unwrap_or(u8::MAX);
            Some((type_id.parse().ok()?, count))
        });
        read.collect()
    }

    fn count_house_items(&mut self, pieces: &[Piece]) {
        // Those with an amount are casks and kegs, which run out.
        let bought = pieces.iter().filter_map(|piece| match piece.packed {
            Some((inside, None)) => Some(inside),
            _ => None,
        });
        let mut all = match self.data.get(HOUSE_ITEMS) {
            Some(Data::Map(all)) => all.clone(),
            _ => BTreeMap::new(),
        };
        for inside in bought {
            let count = all.entry(inside.to_string()).or_insert(Data::Whole(0));
            *count = Data::Whole(count.whole().unwrap_or(0).saturating_add(1));
        }
        if !all.is_empty() {
            self.data.set(HOUSE_ITEMS, Some(Data::Map(all)));
        }
    }

    /// Whether it has to choose another name, which costs nothing.
    #[must_use]
    pub fn is_name_locked(&self) -> bool {
        self.data.get(NAME_LOCK).is_some()
    }

    pub(crate) fn count(&self, name: &str) -> u32 {
        // Far below where a number loses its units, and stops at the limits.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let count = self.kept(name) as u32;
        count
    }

    fn look_of(&self, (male, female): (u16, u16)) -> u16 {
        if self.is_male { male } else { female }
    }
}

fn job(key: &str) -> Option<Job> {
    Job::ALL.into_iter().find(|job| job.key() == key)
}

fn dress(key: &str) -> Option<&'static HirelingDress> {
    DRESSES.iter().skip(1).find(|dress| dress.key == key)
}

impl World {
    fn buyer(&self, id: CreatureId) -> Option<&Player> {
        self.creature(id)?.player()
    }

    fn buyer_mut(&mut self, id: CreatureId) -> Option<&mut Player> {
        self.creature_mut(id)?.player_mut()
    }

    /// Why nobody could get something, as this server does not have it.
    pub(crate) fn ware_problem(&self, ware: &Ware) -> Option<String> {
        let item = |type_id: u16| match self.types.get(type_id) {
            Some(kind) if kind.takeable => None,
            Some(_) => Some(format!(
                "nobody can carry item {type_id}: sell it in a 'kit'"
            )),
            None => Some(format!("there is no item {type_id}")),
        };
        let outfit = |looks: [u16; 2]| {
            let known = |look: &u16| self.wardrobe.outfits.iter().any(|it| it.look == *look);
            let unknown = looks.into_iter().find(|look| !known(look))?;
            Some(format!("there is no outfit {unknown}"))
        };
        match ware {
            Ware::Item(it) | Ware::Unique(it) | Ware::Charged(it) => item(*it),
            Ware::Cask(it) => self
                .types
                .get(*it)
                .is_none()
                .then(|| format!("there is no item {it}")),
            Ware::Kit(all) => {
                let unknown = all.iter().find(|&&it| self.types.get(it).is_none())?;
                Some(format!("there is no item {unknown}"))
            }
            Ware::Outfit { male, female, .. } | Ware::Addon { male, female, .. } => {
                outfit([*male, *female])
            }
            Ware::Mount(number) => {
                let mut mounts = self.wardrobe.mounts.iter();
                let is_known = mounts.any(|mount| mount.number == *number);
                (!is_known).then(|| format!("there is no mount {number}"))
            }
            Ware::HirelingJob(key) if job(key).is_none() => {
                Some(format!("hirelings have no job {key:?}"))
            }
            Ware::HirelingDress(key) if dress(key).is_none() => {
                Some(format!("hirelings have no dress {key:?}"))
            }
            _ => None,
        }
    }

    /// What the catalog names and this server does not have.
    #[must_use]
    pub fn catalog_problems(&self) -> Vec<String> {
        let catalog = &self.catalog;
        let pages = catalog.pages.iter();
        let products = pages.flat_map(|page| {
            let products = catalog.products.get(page.products.clone());
            let products = products.unwrap_or_default().iter();
            products.map(|product| (&page.name, product))
        });
        products
            .filter_map(|(page, product)| {
                let problem = self.ware_problem(&product.ware)?;
                Some(format!("{:?}, in {page:?}: {problem}", product.name))
            })
            .collect()
    }

    /// Why a character cannot have a name.
    #[must_use]
    pub fn name_problem(&self, name: &str) -> Option<Problem> {
        let length = name.chars().count();
        if !(3..=29).contains(&length) {
            return Some("The length of your new name must be between 3 and 29 characters.".into());
        }
        if name.starts_with(' ') {
            return Some("Your new name can't have whitespace at the beginning.".into());
        }
        if name.contains("  ") {
            return Some("Your new name can't have consecutive spaces.".into());
        }
        if name.matches(' ').count() > 2 {
            return Some("Your new name can't have more than 2 spaces.".into());
        }
        if name.contains(|letter: char| !letter.is_ascii_alphabetic() && !" '".contains(letter)) {
            return Some("This name contains invalid characters.".into());
        }
        if let Some(word) = forbidden(name, &self.catalog.forbidden_names) {
            return Some(format!("You can't use the word '{word}' in your new name.").into());
        }
        if self.monster_kind(name).is_some() {
            return Some(format!("Your new name '{name}' can't be a monster's name.").into());
        }
        let is_npc = self.npc_kind(name).is_some();
        is_npc.then(|| format!("Your new name '{name}' can't be an NPC's name.").into())
    }

    /// Shows a player where it changes its name, or asks for the new one.
    pub fn ask_name(&mut self, id: CreatureId, opens: bool) {
        self.emit(GameEvent::NameAsked { id, opens });
    }

    /// Experience boosts a player bought today.
    fn boosts_bought(&self, player: &Player) -> usize {
        let is_today = player.data.get(BOOST_DAY) == Some(&Data::Whole(self.reward_day()));
        let bought = if is_today { player.count(BOOSTS) } else { 0 };
        usize::try_from(bought).unwrap_or(usize::MAX)
    }

    /// Whether a player can buy the experience boost now.
    #[must_use]
    pub fn sells_boost(&self, id: CreatureId) -> bool {
        self.buyer(id).is_some_and(|player| {
            self.service_refusal(id, player, Service::XpBoost, 1)
                .is_none()
        })
    }

    /// What an offer costs a player now.
    #[must_use]
    pub fn store_price(&self, id: CreatureId, offer: &Offer, now: Moment) -> u32 {
        let ware = self.catalog.product_of(offer).map(|product| &product.ware);
        match (self.buyer(id), ware) {
            (Some(player), Some(Ware::Service(Service::XpBoost))) => {
                let prices = &self.catalog.boost_prices;
                let price = prices.get(self.boosts_bought(player));
                price.or(prices.last()).copied().unwrap_or(offer.price)
            }
            (Some(player), Some(Ware::Service(Service::NameChange))) if player.is_name_locked() => {
                0
            }
            _ => offer.price_at(now),
        }
    }

    /// Why a player cannot have an offer, if so. Room for it is not looked at
    /// here.
    #[must_use]
    pub fn store_refusal(&self, id: CreatureId, offer: &Offer) -> Option<Problem> {
        let catalog = &self.catalog;
        let (Some(product), Some(player)) = (catalog.product_of(offer), self.buyer(id)) else {
            return Some(UNAVAILABLE.into());
        };
        if let Some(reason) = &product.closed {
            return Some(reason.to_string().into());
        }
        let Ware::Bundle(parts) = &product.ware else {
            return self.ware_refusal(id, player, &product.ware, offer.count);
        };
        parts.iter().find_map(|part| {
            let offer = catalog.offers.get(part.offer)?;
            // What is in a bundle may be closed on its own.
            let ware = &catalog.product_of(offer)?.ware;
            let reason = self.ware_refusal(id, player, ware, offer.count)?;
            Some(format!("{}: {reason}", part.name).into())
        })
    }

    fn ware_refusal(
        &self,
        id: CreatureId,
        player: &Player,
        ware: &Ware,
        count: u16,
    ) -> Option<Problem> {
        let when = |refused: bool, reason: &'static str| refused.then_some(reason.into());
        match ware {
            Ware::Nothing => Some(UNAVAILABLE.into()),
            Ware::Item(_)
            | Ware::Charged(_)
            | Ware::Kit(_)
            | Ware::Cask(_)
            | Ware::Premium(_)
            | Ware::Script(_)
            | Ware::Bundle(_) => None,
            Ware::Unique(type_id) => self
                .has_anywhere(id, *type_id)
                .then(|| format!("You already have a {}.", self.types.name(*type_id)).into()),
            Ware::Outfit { male, female, .. } => {
                let look = player.look_of((*male, *female));
                self.outfit_refusal(player, look)
            }
            Ware::Addon {
                male,
                female,
                addon,
            } => {
                let look = player.look_of((*male, *female));
                let mut outfits = self.wardrobe.outfits.iter();
                let own = outfits
                    .find(|outfit| outfit.look == look)
                    .and_then(|outfit| player.addons(outfit));
                match own {
                    None => Some("You don't have the outfit, you can't buy the addon.".into()),
                    Some(own) => when(own & addon != 0, "You already have this addon."),
                }
            }
            Ware::Mount(number) => {
                let has_it = player.closet.mounts.contains(number) || self.has_mount(id, *number);
                when(has_it, "You already have this mount.")
            }
            // The manual, on the products of the store.
            Ware::Blessing(TWIST_OF_FATE) if !self.realm.has_twist() => {
                Some("The Twist of Fate does not work on this game world.".into())
            }
            Ware::Blessing(number) => {
                let own = player.blessings.get(usize::from(*number) - 1);
                let is_full = own.is_none_or(|&own| own >= MOST_BLESSINGS);
                when(is_full, "You reached the maximum amount for this blessing.")
            }
            Ware::HirelingJob(key) => {
                let knows = job(key).is_none_or(|job| player.has_job(job));
                when(knows, "This skill is already unlocked.")
            }
            Ware::HirelingDress(key) => {
                let has_it = dress(key).is_none_or(|dress| player.dresses(dress) > 0);
                when(has_it, "This hireling outfit is already unlocked.")
            }
            Ware::Service(service) => self.service_refusal(id, player, *service, count),
        }
    }

    fn outfit_refusal(&self, player: &Player, look: u16) -> Option<Problem> {
        let mut outfits = self.wardrobe.outfits.iter();
        let Some(outfit) = outfits.find(|outfit| outfit.look == look) else {
            return Some(UNAVAILABLE.into());
        };
        let has_it = player.addons(outfit).is_some();
        has_it.then(|| "You already have this outfit.".into())
    }

    fn service_refusal(
        &self,
        id: CreatureId,
        player: &Player,
        service: Service,
        count: u16,
    ) -> Option<Problem> {
        let count = u32::from(count);
        let reason = match service {
            Service::XpBoost if self.boosts_bought(player) >= self.catalog.boost_prices.len() => {
                "You can't buy XP Boost for today."
            }
            Service::XpBoost if player.boosts().store.1 > 0 => {
                "You already have an active XP boost."
            }
            Service::PreyCards if player.preys.cards >= MOST_CARDS => {
                "You already have maximum of prey wildcards."
            }
            Service::PreyCards if player.preys.cards + count > MOST_CARDS => {
                return Some(
                    format!("You cannot own more than {MOST_CARDS} prey wildcards.").into(),
                );
            }
            Service::PreySlot if self.prey_for_sale(id).is_none() => {
                "You already have 3 slots released."
            }
            Service::RewardTokens if player.reward_tokens() >= MOST_REWARD_TOKENS => {
                "You already have maximum of reward tokens."
            }
            Service::RewardTokens if player.reward_tokens() + count > MOST_REWARD_TOKENS => {
                let text = format!("You cannot own more than {MOST_REWARD_TOKENS} reward tokens.");
                return Some(text.into());
            }
            Service::BattlePass => return self.premium_pass_refusal(id),
            Service::BattlePassLevel => {
                return self.pass_level_refusal(id, u16::try_from(count).unwrap_or(u16::MAX));
            }
            Service::CharmExpansion if player.hunts.expansion => {
                "You already have charm expansion."
            }
            Service::WeeklyTasks if player.tasks.expansion => {
                "You already have the Permanent Weekly Task Expansion."
            }
            Service::AllBlessings => {
                let mut own = player.blessings.iter().skip(1);
                return own
                    .any(|&own| own >= MOST_BLESSINGS)
                    .then(|| "You already have all Blessings.".into());
            }
            Service::DeathRedemption if !self.can_redeem(id) => {
                "There is no recent death that can be redeemed."
            }
            Service::Hireling if self.hirelings(id).len() >= MOST_HIRELINGS => {
                "You already have bought the maximum number of allowed hirelings."
            }
            Service::HirelingName | Service::HirelingSex if self.hirelings(id).is_empty() => {
                "You need to have a hireling."
            }
            _ => return None,
        };
        Some(reason.into())
    }

    /// Whether a player wears or carries an item, in what the store keeps too.
    fn has_anywhere(&self, id: CreatureId, type_id: u16) -> bool {
        let worn = self.body(id).into_iter().flatten().flatten();
        let mut worn = worn.filter(|item| item.type_id == type_id || item.contents.is_some());
        worn.any(|item| {
            let inside = item.contents.map(|inside| self.items.tree(inside));
            let mut inside = inside.into_iter().flatten();
            item.type_id == type_id
                || inside.any(|inside| {
                    let container = self.items.containers.get(inside);
                    container.is_some_and(|it| it.items.iter().any(|it| it.type_id == type_id))
                })
        })
    }

    /// What of an offer goes to the store inbox.
    fn pieces(&self, catalog: &Catalog, offer: &Offer, pieces: &mut Vec<Piece>) {
        let Some(product) = catalog.product_of(offer) else {
            return;
        };
        if let Ware::Bundle(parts) = &product.ware {
            for part in parts {
                if let Some(offer) = catalog.offers.get(part.offer) {
                    self.pieces(catalog, offer, pieces);
                }
            }
            return;
        }
        self.parcels(&product.ware, offer.count, pieces);
    }

    /// What of something that is not a bundle goes to the store inbox.
    fn parcels(&self, ware: &Ware, count: u16, pieces: &mut Vec<Piece>) {
        const PILE: u16 = 100;
        match ware {
            Ware::Item(type_id) => {
                let piles = self
                    .types
                    .get(*type_id)
                    .is_some_and(|kind| kind.stackable());
                let most = if piles { PILE } else { 1 };
                let mut left = count;
                while left > 0 {
                    let units = left.min(most);
                    pieces.push(Piece::plain(*type_id, units));
                    left -= units;
                }
            }
            Ware::Unique(type_id) => pieces.push(Piece::plain(*type_id, 1)),
            Ware::Charged(type_id) => pieces.push(Piece::plain(*type_id, count)),
            Ware::Kit(types) => {
                for &inside in types {
                    pieces.extend((0..count).map(|_| Piece::kit(inside, None)));
                }
            }
            Ware::Cask(inside) => pieces.push(Piece::kit(*inside, Some(count))),
            _ => {}
        }
    }

    pub(crate) fn check_store_inbox(
        &self,
        id: CreatureId,
        pieces: &[Piece],
    ) -> Result<Place, Problem> {
        const NONE: &str = "No store inbox found.";
        let place = self.store_inbox(id).ok_or(NONE)?;
        let Place::Inside(inbox) = place else {
            return Err(NONE.into());
        };
        let inbox = self.items.containers.get(inbox).ok_or(NONE)?;
        let free = usize::from(inbox.capacity).saturating_sub(inbox.items.len());
        if let Some(missing) = pieces.len().checked_sub(free).filter(|&it| it > 0) {
            return Err(format!(
                "Not enough free slots in your store inbox. You need {missing} more slot(s)."
            )
            .into());
        }
        let weight = pieces.iter().map(|piece| {
            let kind = self.types.get(piece.type_id).copied().unwrap_or_default();
            let units = if kind.stackable() { piece.count } else { 1 };
            u64::from(kind.weight) * u64::from(units)
        });
        if weight.sum::<u64>() > self.free_capacity(id).into() {
            return Err("Please make sure you have enough free capacity to hold this item.".into());
        }
        Ok(place)
    }

    /// Why an offer that the player may have cannot be given right now.
    #[must_use]
    pub fn delivery_problem(&self, id: CreatureId, offer: &Offer) -> Option<Problem> {
        let mut pieces = Vec::new();
        self.pieces(&self.catalog, offer, &mut pieces);
        if !pieces.is_empty()
            && let Err(problem) = self.check_store_inbox(id, &pieces)
        {
            return Some(problem);
        }
        let product = self.catalog.product_of(offer)?;
        let service = match &product.ware {
            Ware::Service(service) => *service,
            _ => return None,
        };
        let here = self.creature(id)?.position();
        let is_safe = self.is_safe_zone(here);
        match service {
            Service::Temple if self.is_in_instance(id) => {
                Some(crate::Refusal::NoWayOutOfInstance.to_string().into())
            }
            Service::Temple
                if !is_safe && (self.is_fighting(id) || self.buyer(id)?.is_locked()) =>
            {
                Some("You can't use temple teleport in fight!".into())
            }
            Service::NameChange if !is_safe => {
                Some("You can change name only in Protection Zone.".into())
            }
            _ => None,
        }
    }

    /// Gives an offer that was paid. What scripts or the account give is not
    /// given here.
    ///
    /// # Errors
    /// Tells why it was not possible; nothing changes then.
    pub fn deliver_offer(
        &mut self,
        id: CreatureId,
        offer: &Offer,
        choice: &Choice,
    ) -> Result<(), Cow<'static, str>> {
        let catalog = Arc::clone(&self.catalog);
        let product = catalog.product_of(offer).ok_or(UNAVAILABLE)?;
        // The account already did it, along with the payment.
        let is_done = matches!(
            product.ware,
            Ware::Premium(_) | Ware::Service(Service::NameChange | Service::MainCharacter)
        );
        if is_done {
            return self.give_ware(id, &product.ware, offer.count, choice);
        }
        if let Some(problem) = self.store_refusal(id, offer) {
            return Err(problem);
        }
        if let Some(problem) = self.delivery_problem(id, offer) {
            return Err(problem);
        }
        let mut pieces = Vec::new();
        self.pieces(&catalog, offer, &mut pieces);
        if !pieces.is_empty() {
            let inbox = self.check_store_inbox(id, &pieces)?;
            self.fill_store_inbox(id, inbox, &pieces, product.is_movable)?;
            if let Some(player) = self.buyer_mut(id) {
                player.count_house_items(&pieces);
            }
        }
        if let Ware::Bundle(parts) = &product.ware {
            for part in parts {
                let offer = catalog.offers.get(part.offer);
                let ware = offer.and_then(|offer| Some((offer, catalog.product_of(offer)?)));
                if let Some((offer, product)) = ware {
                    self.give_ware(id, &product.ware, offer.count, choice)?;
                }
            }
            return Ok(());
        }
        self.give_ware(id, &product.ware, offer.count, choice)
    }

    /// Gives something nobody paid for, bound to who gets it.
    ///
    /// # Errors
    /// Tells why it was not possible; nothing changes then.
    pub(crate) fn give_for_free(
        &mut self,
        id: CreatureId,
        ware: &Ware,
        count: u16,
    ) -> Result<(), Problem> {
        if self.ware_problem(ware).is_some() {
            return Err(UNAVAILABLE.into());
        }
        let player = self.buyer(id).ok_or(UNAVAILABLE)?;
        // Who has only a part of an outfit gets the rest.
        let is_outfit = matches!(ware, Ware::Outfit { .. });
        if !is_outfit && let Some(problem) = self.ware_refusal(id, player, ware, count) {
            return Err(problem);
        }
        let mut pieces = Vec::new();
        self.parcels(ware, count, &mut pieces);
        if !pieces.is_empty() {
            let inbox = self.check_store_inbox(id, &pieces)?;
            self.fill_store_inbox(id, inbox, &pieces, false)?;
        }
        self.give_ware(id, ware, count, &Choice::None)
    }

    /// Adds minutes to the boost of the store, without counting them among
    /// those bought in the day.
    pub(crate) fn lengthen_boost(&mut self, id: CreatureId, minutes: u16) -> Result<(), Problem> {
        let (percent, left) = self.buyer(id).ok_or(UNAVAILABLE)?.boosts().store;
        let seconds = u32::from(left) + u32::from(minutes) * 60;
        if seconds > MOST_SECONDS {
            return Err("You cannot have more hours of XP boost. Use some of them first.".into());
        }
        let percent = if left > 0 { percent } else { 0 };
        self.set_store_boost(id, Some(percent.max(BOOST_PERCENT)), Some(seconds));
        Ok(())
    }

    /// Puts something that cannot be traded in the store inbox of a player.
    pub(crate) fn put_in_store_inbox(
        &mut self,
        id: CreatureId,
        type_id: u16,
        count: u16,
    ) -> Result<(), Problem> {
        let pieces = [Piece::plain(type_id, count)];
        let inbox = self.check_store_inbox(id, &pieces)?;
        self.fill_store_inbox(id, inbox, &pieces, false)
    }

    /// Puts a pile that nobody else can have in the store inbox, whatever it
    /// weighs. The room there was checked.
    pub(crate) fn put_bound(&mut self, id: CreatureId, type_id: u16, count: u16) -> bool {
        let pieces = [Piece::plain(type_id, count)];
        self.store_inbox(id)
            .is_some_and(|inbox| self.fill_store_inbox(id, inbox, &pieces, false).is_ok())
    }

    pub(crate) fn fill_store_inbox(
        &mut self,
        id: CreatureId,
        inbox: Place,
        pieces: &[Piece],
        is_movable: bool,
    ) -> Result<(), Cow<'static, str>> {
        let bought = i64::try_from(self.unix_time()).unwrap_or(0);
        let mut made = Vec::new();
        for piece in pieces {
            // Those already made disappear by themselves.
            let item = self.create_item(piece.type_id, piece.count);
            let item = item.ok_or(UNAVAILABLE)?;
            let text = piece.packed.map(|(inside, _)| {
                let name = self.types.name(inside);
                format!(
                    "You bought this item in the Store.\nUnwrap it in your own house to create a \
                     <{name}>."
                )
            });
            self.edit(item.place, item.number, |item| {
                if piece.packed.is_none() && is_movable {
                    return;
                }
                let attributes = item.attributes.get_or_insert_default();
                if let (Some((inside, amount)), Some(text)) = (piece.packed, text) {
                    attributes.set(PACKED, Attribute::Number(inside.into()));
                    attributes.set(DESCRIPTION, Attribute::Text(text.into()));
                    if let Some(amount) = amount {
                        attributes.set(AMOUNT, Attribute::Number(amount.into()));
                    }
                }
                if !is_movable {
                    attributes.set(Attributes::STORE_TIME, Attribute::Number(bought));
                }
            });
            made.push(item);
        }
        for item in made {
            self.transfer_whole(item.place, item.number, inbox);
        }
        self.note_change(Some(id));
        Ok(())
    }

    fn give_ware(
        &mut self,
        id: CreatureId,
        ware: &Ware,
        count: u16,
        choice: &Choice,
    ) -> Result<(), Cow<'static, str>> {
        let blessings = u8::try_from(count).unwrap_or(MOST_BLESSINGS);
        match ware {
            Ware::Outfit {
                male,
                female,
                addons,
            }
            | Ware::Addon {
                male,
                female,
                addon: addons,
            } => {
                // Whoever changes sex keeps it.
                for look in [*male, *female] {
                    self.give_outfit(id, look, *addons);
                }
            }
            Ware::Mount(number) => {
                self.give_mount(id, *number);
            }
            Ware::Blessing(number) => self.bless(id, *number, blessings),
            Ware::HirelingJob(key) => {
                self.own_for_hirelings(id, &format!("hireling-skills.{key}"));
                self.tell_new(
                    id,
                    BLUE,
                    "A new hireling skill has been added to all your hirelings",
                );
                self.teach_hirelings(id);
            }
            Ware::HirelingDress(key) => {
                self.own_for_hirelings(id, &format!("hireling-outfits.{key}"));
                self.tell_new(
                    id,
                    GREEN,
                    "A new hireling outfit has been added to all your hirelings",
                );
            }
            Ware::Service(service) => return self.serve(id, *service, count, choice),
            Ware::Nothing | Ware::Script(_) => return Err(UNAVAILABLE.into()),
            // These are in the store inbox, or on the account.
            Ware::Item(_)
            | Ware::Unique(_)
            | Ware::Charged(_)
            | Ware::Kit(_)
            | Ware::Cask(_)
            | Ware::Premium(_)
            | Ware::Bundle(_) => {}
        }
        Ok(())
    }

    fn serve(
        &mut self,
        id: CreatureId,
        service: Service,
        count: u16,
        choice: &Choice,
    ) -> Result<(), Cow<'static, str>> {
        const CHOOSE: &str = "Your must select a hireling.";
        const RESTS: &str = "Your hireling must be inside his/her lamp.";
        match service {
            Service::XpBoost => self.sell_boost(id),
            Service::PreyCards => self.add_prey_cards(id, count.into()),
            Service::PreySlot => self.buy_prey(id),
            Service::RewardTokens => {
                if let Some(player) = self.buyer_mut(id) {
                    let tokens = player.reward_tokens() + u32::from(count);
                    player.keep(REWARD_TOKENS, tokens);
                }
            }
            Service::BattlePass => self.give_premium_pass(id)?,
            Service::BattlePassLevel => self.give_pass_levels(id, count)?,
            Service::CharmExpansion => self.expand_charms(id),
            Service::WeeklyTasks => {
                self.expand_tasks(id, true);
            }
            Service::AllBlessings => {
                let count = u8::try_from(count).unwrap_or(MOST_BLESSINGS);
                for number in REGULAR_BLESSINGS {
                    self.bless(id, number, count);
                }
            }
            Service::DeathRedemption => {
                self.redeem_death(id);
                self.tell(
                    id,
                    MessageKind::Event,
                    "The penalty of your most recent death has been reduced.",
                );
            }
            Service::Temple => {
                let town = self.buyer(id).map(|player| player.town);
                let temple = town.and_then(|town| self.temple(town)).ok_or(UNAVAILABLE)?;
                self.teleport(id, temple).map_err(|_| UNAVAILABLE)?;
                self.tell_new(id, TELEPORT, "You have been teleported to your hometown.");
            }
            Service::SexChange => {
                let is_male = self.buyer(id).is_some_and(|player| player.is_male);
                self.set_sex(id, !is_male);
                let worn = self.creature(id).map(|creature| creature.outfit);
                let (male, female) = CITIZEN;
                let outfit = Outfit {
                    look: if is_male { female } else { male },
                    addons: 0,
                    ..worn.unwrap_or_default()
                };
                self.set_outfit(id, outfit);
            }
            Service::NameChange => {
                if let Some(player) = self.buyer_mut(id) {
                    player.data.set(NAME_LOCK, None);
                }
            }
            // The account did it.
            Service::MainCharacter => {}
            // There is no other world to go to yet.
            Service::WorldTransfer => return Err("This game world is not available.".into()),
            Service::Hireling => {
                let Choice::Hire { name, is_male } = choice else {
                    return Err(UNAVAILABLE.into());
                };
                self.hire(id, name, *is_male).map_err(|_| UNAVAILABLE)?;
            }
            Service::HirelingName => {
                let Choice::Rename(number, name) = choice else {
                    return Err(CHOOSE.into());
                };
                if !self.rename_hireling(id, *number, name) {
                    return Err(RESTS.into());
                }
            }
            Service::HirelingSex => {
                let Choice::Reshape(number) = choice else {
                    return Err(CHOOSE.into());
                };
                if !self.change_hireling_sex(id, *number) {
                    return Err(RESTS.into());
                }
            }
        }
        Ok(())
    }

    fn bless(&mut self, id: CreatureId, number: u8, count: u8) {
        let own = self.buyer(id).and_then(|player| {
            let index = usize::from(number).checked_sub(1)?;
            player.blessings.get(index).copied()
        });
        if let Some(own) = own {
            let more = own.saturating_add(count).min(MOST_BLESSINGS.max(own));
            self.set_blessing(id, number, more);
            let change = crate::BlessingChange::Store;
            self.note_blessing(id, change, number, more - own, None);
        }
    }

    fn sell_boost(&mut self, id: CreatureId) {
        let day = self.reward_day();
        let Some(player) = self.buyer(id) else {
            return;
        };
        let left = player.boosts().store.1;
        let bought = u32::try_from(self.boosts_bought(player)).unwrap_or(u32::MAX);
        if let Some(player) = self.buyer_mut(id) {
            player.data.set(BOOST_DAY, Some(Data::Whole(day)));
            player.keep(BOOSTS, bought.saturating_add(1));
        }
        let seconds = u32::from(left) + BOOST_SECONDS;
        self.set_store_boost(id, Some(BOOST_PERCENT), Some(seconds));
    }

    fn own_for_hirelings(&mut self, id: CreatureId, name: &str) {
        if let Some(player) = self.buyer_mut(id) {
            player.data.set(name, Some(Data::Whole(1)));
        }
    }

    fn tell_new(&mut self, id: CreatureId, effect: u16, text: &str) {
        if let Some(place) = self.creature(id).map(Creature::position) {
            self.show_effect(place, effect);
        }
        self.tell(id, MessageKind::Event, text);
    }

    /// Pays with Cosmetic Tokens and gives the offer, at once.
    ///
    /// # Errors
    /// Tells why it was not possible; nothing changes then.
    pub fn buy_with_tokens(
        &mut self,
        id: CreatureId,
        offer: &Offer,
        price: u32,
    ) -> Result<(), Cow<'static, str>> {
        if !offer.takes_tokens {
            return Err("This product cannot be bought with Cosmetic Tokens.".into());
        }
        if let Some(problem) = self.store_refusal(id, offer) {
            return Err(problem);
        }
        let own = self.buyer(id).map_or(0, Player::cosmetic_tokens);
        let left = own
            .checked_sub(price)
            .ok_or("You don't have enough Cosmetic Tokens. Your purchase has been cancelled.")?;
        self.deliver_offer(id, offer, &Choice::None)?;
        if let Some(player) = self.buyer_mut(id) {
            player.keep(COSMETIC_TOKENS, left);
        }
        self.ask_save(id);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use kinetix_core::Position;
    use kinetix_data::{
        items::{Extra, ItemType, ItemTypes},
        map::BaseMap,
    };

    use super::*;
    use crate::{CreatureKind, HIRELING_LAMP, slot};

    const INBOX: u16 = 1;
    const POTION: u16 = 2;
    const SWORD: u16 = 3;
    const POUCH: u16 = 4;
    const CHAIR: u16 = 5;

    fn world(products: &str) -> (World, CreatureId) {
        let main = r#"
            xp_boost_prices = [30, 45]
            forbidden_names = ["god", "ass"]
            pages = ["page.toml"]
            home = { seconds = 1 }
        "#;
        let page = format!("name = \"Page\"\nicon = \"\"\ntakes_tokens = true\n{products}");
        let catalog = Catalog::read(main, |_| Ok(page.clone())).unwrap();
        let light = ItemType {
            takeable: true,
            weight: 100,
            ..ItemType::default()
        };
        let mut types = ItemTypes::default();
        for (id, extra) in [
            (POTION, Extra::Count),
            (SWORD, Extra::Charges),
            (POUCH, Extra::Nothing),
            (CHAIR, Extra::Nothing),
            (DECORATION_KIT, Extra::DecorationKit),
            (HIRELING_LAMP, Extra::Nothing),
        ] {
            types.insert(id, ItemType { extra, ..light });
        }
        let holder = ItemType {
            extra: Extra::Container,
            capacity: 6,
            ..light
        };
        types.insert(INBOX, holder);
        let mut world = World::new(BaseMap::default(), types);
        world.catalog = Arc::new(catalog);
        let mounts = "mount = [{ id = 7, look = 70, name = 'Horse', speed = 20, from = 'store' }]";
        world.wardrobe.read(mounts).unwrap();
        let mut creature = Creature::new("Buyer", Position::new(100, 100, 7), 100);
        let mut player = Player {
            is_male: true,
            stamina_minutes: 2_000,
            ..Player::default()
        };
        player.capacity = 100_000;
        creature.kind = CreatureKind::Player(Box::new(player));
        let id = world.add_creature(creature);
        let inbox = world.create_item(INBOX, 1).unwrap();
        world.transfer_whole(
            inbox.place,
            inbox.number,
            Place::Body(id, slot::STORE_INBOX),
        );
        (world, id)
    }

    fn offer(world: &World, index: usize) -> Offer {
        world.catalog.offers[index]
    }

    fn give(world: &mut World, id: CreatureId, index: usize) -> Result<(), String> {
        let offer = offer(world, index);
        let given = world.deliver_offer(id, &offer, &Choice::None);
        given.map_err(Cow::into_owned)
    }

    fn inbox(world: &World, id: CreatureId) -> Vec<(u16, u16)> {
        let Some(Place::Inside(inbox)) = world.store_inbox(id) else {
            return Vec::new();
        };
        let items = &world.items.containers[inbox].items;
        items
            .iter()
            .map(|item| (item.type_id, item.count))
            .collect()
    }

    #[test]
    fn the_twist_of_fate_is_sold_alone_and_not_on_retro_worlds() {
        let (mut world, id) = world(
            r#"
            [[product]]
            name = "All"
            service = "all-blessings"
            price = 130
            [[product]]
            name = "Twist"
            blessing = 1
            price = 8
            "#,
        );
        let own = |world: &World| world.creature(id).unwrap().player().unwrap().blessings;
        assert_eq!(give(&mut world, id, 0), Ok(()));
        assert_eq!(own(&world), [0, 1, 1, 1, 1, 1, 1, 1]);
        assert_eq!(give(&mut world, id, 1), Ok(()));
        assert_eq!(own(&world)[0], 1);
        for realm in [crate::Realm::RetroOpen, crate::Realm::RetroHardcore] {
            world.realm = realm;
            assert!(give(&mut world, id, 1).is_err());
        }
        assert_eq!(own(&world)[0], 1);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn the_premium_battle_pass_is_sold_once_in_each_season() {
        use kinetix_data::pass::{PassBook, PassRules};
        let (mut world, id) =
            world("[[product]]\nname = \"Pass\"\nservice = \"battle-pass\"\nprice = 750");
        let refusal = |world: &World| {
            let offer = world.catalog.offers[0];
            world.store_refusal(id, &offer).map(Cow::into_owned)
        };
        let offer = world.catalog.offers[0];
        world.set_epoch(1_800_000_000);
        let today = Moment::of(world.last_server_save()).date;
        let season = |season, first| {
            let mut rules = PassRules::default();
            rules.season = season;
            rules.first_day = Some(first);
            (rules.weeks, rules.levels, rules.level_points) = (1, 5, 100);
            Arc::new(rules)
        };
        let seasons = vec![season(1, today), season(2, today.plus(7))];
        let book = PassBook {
            enabled: true,
            seasons,
        };
        world.passes = Arc::new(book);
        // Who has no vocation takes no part.
        assert!(refusal(&world).unwrap().contains("no battle pass"));
        world
            .creature_mut(id)
            .unwrap()
            .player_mut()
            .unwrap()
            .vocation = 4;
        assert_eq!(refusal(&world), None);
        let give = |world: &mut World| world.deliver_offer(id, &offer, &Choice::None);
        assert_eq!(give(&mut world), Ok(()));
        assert!(world.battle_pass(id).unwrap().premium);
        assert!(refusal(&world).unwrap().contains("already"));
        assert!(give(&mut world).is_err());
        // The next season asks for another one.
        world.set_epoch(1_800_000_000 + 7 * 86_400);
        assert_eq!(refusal(&world), None);
        assert!(!world.battle_pass(id).unwrap().premium);
        world.passes = Arc::default();
        assert!(refusal(&world).is_some());
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn levels_of_the_battle_pass_are_only_sold_near_its_end() {
        use kinetix_data::pass::{PassBook, PassRules};
        let (mut world, id) = world(
            "[[product]]\nname = \"Level\"\nservice = \"battle-pass-level\"\n\
             amounts = [{ count = 1, price = 30 }, { count = 5, price = 150 }]",
        );
        world.set_epoch(1_800_000_000);
        let mut rules = PassRules::default();
        rules.season = 1;
        rules.first_day = Some(Moment::of(world.last_server_save()).date);
        (rules.weeks, rules.levels, rules.level_points) = (3, 6, 100);
        rules.level_weeks = 2;
        let seasons = vec![Arc::new(rules)];
        world.passes = Arc::new(PassBook {
            enabled: true,
            seasons,
        });
        world.buyer_mut(id).unwrap().vocation = 4;
        let give = |world: &mut World, place: usize| {
            let offer = world.catalog.offers[place];
            world.deliver_offer(id, &offer, &Choice::None)
        };
        assert!(give(&mut world, 0).unwrap_err().contains("last 2 weeks"));
        world.set_epoch(1_800_000_000 + 7 * 86_400);
        world.battle_pass(id).unwrap();
        world.buyer_mut(id).unwrap().pass.points = 60;
        assert_eq!(give(&mut world, 0), Ok(()));
        assert_eq!(world.battle_pass(id).unwrap().points, 160);
        assert_eq!(give(&mut world, 1), Ok(()));
        // At the end, and with nothing for the shop.
        assert_eq!(world.battle_pass(id).unwrap().points, 600);
        assert!(give(&mut world, 0).unwrap_err().contains("end of the road"));
        world.buyer_mut(id).unwrap().pass.points = 400;
        assert!(give(&mut world, 1).unwrap_err().contains("only have 2"));
        // Points earned beyond the road are not taken.
        world.buyer_mut(id).unwrap().pass.points = 700;
        assert!(give(&mut world, 0).is_err());
        assert_eq!(world.battle_pass(id).unwrap().points, 700);
    }

    #[test]
    fn a_product_is_given_whole_or_not_at_all() {
        let (mut world, id) = world(
            r#"
            [[product]]
            name = "Potion"
            item = 2
            count = 250
            price = 10
            [[product]]
            name = "Horse"
            mount = 7
            price = 100
            [[product]]
            name = "Chairs"
            kit = 5
            count = 2
            price = 5
            [[product]]
            name = "Set"
            price = 90
            bundle = [{ product = "Horse" }, { product = "Chairs" }, { product = "Potion" }]
            "#,
        );
        assert_eq!(world.catalog_problems(), Vec::<String>::new());
        assert_eq!(give(&mut world, id, 3), Ok(()));
        let mut given = inbox(&world, id);
        given.sort_unstable();
        let kit = (DECORATION_KIT, 1);
        assert_eq!(
            given,
            [(POTION, 50), (POTION, 100), (POTION, 100), kit, kit]
        );
        assert!(world.has_mount(id, 7));
        assert_eq!(world.buyer(id).unwrap().house_items(), [(CHAIR, 2)]);
        let kits = |world: &World| {
            let items = world.belongings(id);
            let kits = items.into_iter().filter(|it| it.type_id == DECORATION_KIT);
            kits.filter_map(|it| it.attributes?.number(PACKED))
                .collect::<Vec<_>>()
        };
        assert_eq!(kits(&world), [i64::from(CHAIR), i64::from(CHAIR)]);

        // It has the horse now, so nothing of the rest comes either.
        let set = offer(&world, 3);
        let reason = world.store_refusal(id, &set);
        assert_eq!(
            reason.as_deref(),
            Some("Horse: You already have this mount.")
        );
        assert!(give(&mut world, id, 3).is_err());
        // One place is left, and three are needed.
        let missing = "Not enough free slots in your store inbox. You need 2 more slot(s).";
        assert_eq!(give(&mut world, id, 0), Err(missing.into()));
        assert_eq!(inbox(&world, id).len(), 5);
    }

    #[test]
    fn capacity_and_what_nobody_has_two_of_are_respected() {
        let (mut world, id) = world(
            r#"
            [[product]]
            name = "Pouch"
            unique = 4
            price = 900
            [[product]]
            name = "Sword"
            charged = 3
            count = 1800
            price = 90
            [[product]]
            name = "Old"
            price = 1
            closed = "Not today."
            "#,
        );
        assert_eq!(give(&mut world, id, 0), Ok(()));
        assert_eq!(give(&mut world, id, 0), Err("You already have a .".into()));
        assert_eq!(give(&mut world, id, 1), Ok(()));
        assert_eq!(inbox(&world, id), [(SWORD, 1800), (POUCH, 1)]);
        assert_eq!(give(&mut world, id, 2), Err("Not today.".into()));
        world.buyer_mut(id).unwrap().capacity = 0;
        let full = "Please make sure you have enough free capacity to hold this item.";
        assert_eq!(give(&mut world, id, 1), Err(full.into()));
    }

    #[test]
    fn a_boost_costs_more_each_time_of_a_day() {
        let boost = "[[product]]\nname = \"Boost\"\nservice = \"xp-boost\"\nprice = 30";
        let (mut world, id) = world(boost);
        let boost = offer(&world, 0);
        let now = Moment::of(1_800_000_000);
        assert_eq!(world.store_price(id, &boost, now), 30);
        assert_eq!(give(&mut world, id, 0), Ok(()));
        assert_eq!(world.buyer(id).unwrap().boosts().store, (50, 3_600));
        assert_eq!(
            give(&mut world, id, 0),
            Err("You already have an active XP boost.".into())
        );
        world.set_store_boost(id, Some(0), Some(0));
        assert_eq!(world.store_price(id, &boost, now), 45);
        assert_eq!(give(&mut world, id, 0), Ok(()));
        world.set_store_boost(id, Some(0), Some(0));
        let over = "You can't buy XP Boost for today.";
        assert_eq!(give(&mut world, id, 0), Err(over.into()));
        // Another day.
        world.data.set(crate::daily::DAYS, Some(Data::Whole(8)));
        assert_eq!(world.store_price(id, &boost, now), 30);
        assert_eq!(give(&mut world, id, 0), Ok(()));
    }

    #[test]
    fn services_change_the_player_within_their_limits() {
        let (mut world, id) = world(
            r#"
            [[product]]
            name = "Twist"
            blessing = 1
            count = 5
            price = 40
            [[product]]
            name = "All"
            service = "all-blessings"
            price = 130
            [[product]]
            name = "Cards"
            service = "prey-cards"
            count = 5
            price = 50
            [[product]]
            name = "Tokens"
            service = "reward-tokens"
            count = 60
            price = 100
            [[product]]
            name = "Cook"
            hireling_job = "cooker"
            price = 900
            [[product]]
            name = "Move"
            service = "world-transfer"
            price = 750
            "#,
        );
        assert_eq!(give(&mut world, id, 1), Ok(()));
        assert_eq!(give(&mut world, id, 0), Ok(()));
        let player = world.buyer(id).unwrap();
        assert_eq!(player.blessings, [5, 1, 1, 1, 1, 1, 1, 1]);
        assert!(give(&mut world, id, 0).is_err());

        world.add_prey_cards(id, 48);
        let most = "You cannot own more than 52 prey wildcards.";
        assert_eq!(give(&mut world, id, 2), Err(most.into()));
        world.buyer_mut(id).unwrap().preys.cards = 47;
        assert_eq!(give(&mut world, id, 2), Ok(()));
        assert_eq!(world.buyer(id).unwrap().preys.cards, 52);

        assert_eq!(give(&mut world, id, 3), Ok(()));
        assert_eq!(world.buyer(id).unwrap().reward_tokens(), 60);
        assert!(give(&mut world, id, 3).is_err());

        assert_eq!(give(&mut world, id, 4), Ok(()));
        assert!(world.buyer(id).unwrap().has_job(Job::Cook));
        assert_eq!(
            give(&mut world, id, 4),
            Err("This skill is already unlocked.".into())
        );
        assert!(give(&mut world, id, 5).is_err());
    }

    #[test]
    fn cosmetic_tokens_leave_only_with_what_they_buy() {
        let horse = "[[product]]\nname = \"Horse\"\nmount = 7\nprice = 100";
        let (mut world, id) = world(horse);
        let horse = offer(&world, 0);
        assert!(world.buy_with_tokens(id, &horse, 100).is_err());
        world.buyer_mut(id).unwrap().keep(COSMETIC_TOKENS, 150);
        assert_eq!(world.buy_with_tokens(id, &horse, 100), Ok(()));
        assert!(world.buy_with_tokens(id, &horse, 50).is_err());
        assert_eq!(world.buyer(id).unwrap().cosmetic_tokens(), 50);
    }

    #[test]
    fn hirelings_are_hired_renamed_and_changed() {
        let (mut world, id) = world(
            r#"
            [[product]]
            name = "Hireling"
            service = "hireling"
            price = 150
            [[product]]
            name = "Name"
            service = "hireling-name"
            price = 250
            [[product]]
            name = "Sex"
            service = "hireling-sex"
            price = 120
            "#,
        );
        assert_eq!(
            give(&mut world, id, 1),
            Err("You need to have a hireling.".into())
        );
        let hire = Choice::Hire {
            name: "Bob".into(),
            is_male: true,
        };
        let product = offer(&world, 0);
        assert_eq!(world.deliver_offer(id, &product, &hire), Ok(()));
        let number = world.hirelings(id)[0].number;
        let product = offer(&world, 1);
        let rename = Choice::Rename(number, "Ann".into());
        assert_eq!(world.deliver_offer(id, &product, &rename), Ok(()));
        let wrong = Choice::Rename(number + 1, "Eve".into());
        assert!(world.deliver_offer(id, &product, &wrong).is_err());
        let product = offer(&world, 2);
        assert_eq!(
            world.deliver_offer(id, &product, &Choice::Reshape(number)),
            Ok(())
        );
        let hireling = &world.hirelings(id)[0].hireling;
        assert_eq!((&*hireling.name, hireling.is_male), ("Ann", false));
    }

    #[test]
    fn names_are_tidy_and_decent() {
        let (world, _) = world("");
        assert_eq!(tidy_name("  aNN  of the NORTH "), "Ann Of The North");
        for good in ["Cassandra", "Ann Of North", "O'Hara"] {
            assert_eq!(world.name_problem(good), None, "{good}");
        }
        for bad in [
            "Al", "Ann  Lee", "A B C D", "Ann1", "Thor God", "G O D", " Ann",
        ] {
            assert!(world.name_problem(bad).is_some(), "{bad}");
        }
        let words = &world.catalog.forbidden_names;
        assert_eq!(hireling_name_problem("Bob Lee", words), None);
        for bad in ["Bo", "Bob Lee Ann", "O'Hara", "Ass Ann"] {
            assert!(hireling_name_problem(bad, words).is_some(), "{bad}");
        }
    }
}
