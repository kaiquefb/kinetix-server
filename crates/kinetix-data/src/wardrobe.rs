// Kinetix Server - Copyright (C) 2026 Lucas Giovanni
// SPDX-License-Identifier: GPL-2.0-only

//! What players can wear, ride and be accompanied by.

use serde::Deserialize;

/// An outfit, a mount or a familiar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Garment {
    /// Mounts have a number apart from their look; for the others it is the
    /// look itself.
    pub number: u16,
    pub look: u16,
    pub name: Box<str>,
    pub premium: bool,
    /// Whether everyone has it.
    pub free: bool,
    /// Whether the store sells it.
    pub in_store: bool,
    /// Whether it is won by playing.
    pub in_quest: bool,
    /// Sex for an outfit, 1 for male; vocation for a familiar.
    pub fits: u8,
    /// What a mount adds to the speed.
    pub speed: u16,
}

/// Everything there is, each list in the order the client shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wardrobe {
    pub outfits: Vec<Garment>,
    pub mounts: Vec<Garment>,
    pub familiars: Vec<Garment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    female: Vec<RawLook>,
    #[serde(default)]
    male: Vec<RawLook>,
    #[serde(default)]
    mount: Vec<RawLook>,
    #[serde(default)]
    familiar: Vec<RawLook>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLook {
    id: Option<u16>,
    vocation: Option<u8>,
    look: u16,
    name: Box<str>,
    speed: Option<u16>,
    #[serde(default)]
    premium: bool,
    #[serde(default)]
    free: bool,
    from: Option<Source>,
    #[serde(default = "yes")]
    enabled: bool,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Source {
    Quest,
    Arena,
    Store,
}

#[derive(Clone, Copy)]
enum Kind {
    Outfit { sex: u8 },
    Mount,
    Familiar,
}

const fn yes() -> bool {
    true
}

impl RawLook {
    fn check(self, kind: Kind) -> Result<Garment, String> {
        let (number, fits) = match (kind, self.id, self.vocation, self.speed) {
            (Kind::Outfit { sex }, None, None, None) => (self.look, sex),
            (Kind::Mount, Some(id), None, _) => (id, 0),
            (Kind::Familiar, None, Some(vocation), None) => (self.look, vocation),
            _ => {
                return Err(format!(
                    "{:?}: only mounts have id and speed, and only familiars have vocation",
                    self.name
                ));
            }
        };
        Ok(Garment {
            number,
            look: self.look,
            name: self.name,
            premium: self.premium,
            free: self.free,
            in_store: self.from == Some(Source::Store),
            in_quest: matches!(self.from, Some(Source::Quest | Source::Arena)),
            fits,
            speed: self.speed.unwrap_or(0),
        })
    }
}

impl Wardrobe {
    /// Adds what a file lists. The same file may list several kinds.
    ///
    /// # Errors
    /// Fails on malformed TOML, on a look that cannot be understood and on two
    /// mounts with the same number.
    pub fn read(&mut self, text: &str) -> Result<(), String> {
        let raw: Raw = toml::from_str(text).map_err(|error| error.to_string())?;
        for (looks, kind) in [
            (raw.female, Kind::Outfit { sex: 0 }),
            (raw.male, Kind::Outfit { sex: 1 }),
            (raw.mount, Kind::Mount),
            (raw.familiar, Kind::Familiar),
        ] {
            let list = match kind {
                Kind::Outfit { .. } => &mut self.outfits,
                Kind::Mount => &mut self.mounts,
                Kind::Familiar => &mut self.familiars,
            };
            for look in looks {
                let is_on = look.enabled;
                let garment = look.check(kind)?;
                let same = |it: &Garment| it.number == garment.number;
                if matches!(kind, Kind::Mount) && list.iter().any(same) {
                    return Err(format!("mount {} is there twice", garment.number));
                }
                if is_on {
                    list.push(garment);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_each_kind_of_look() {
        let mut wardrobe = Wardrobe::default();
        for file in [
            "male = [{ look = 128, name = 'Citizen', free = true }]
             female = [{ look = 1, name = 'Gone', enabled = false }]",
            "mount = [{ id = 9, look = 376, name = 'Blazebringer', speed = 10, premium = true, from = 'store' }]",
            "familiar = [{ vocation = 4, look = 991, name = 'Skullfrost', premium = true }]",
        ] {
            wardrobe.read(file).unwrap();
        }
        let [citizen] = &wardrobe.outfits[..] else {
            panic!("what is turned off stays out")
        };
        assert_eq!((citizen.look, citizen.fits, citizen.free), (128, 1, true));
        let mount = &wardrobe.mounts[0];
        assert_eq!((mount.number, mount.look, mount.speed), (9, 376, 10));
        assert!(mount.in_store && mount.premium);
        assert_eq!(
            (wardrobe.familiars[0].look, wardrobe.familiars[0].fits),
            (991, 4)
        );
    }

    #[test]
    fn mistakes_are_told() {
        for list in [
            "male = [{ name = 'Nothing' }]",
            "male = [{ look = 1, name = 'Fast', speed = 10 }]",
            "male = [{ look = 1, name = 'Lost', from = 'shop' }]",
            "outfit = [{ look = 1, name = 'Lost' }]",
            "mount = [{ look = 1, name = 'No number' }]",
            "mount = [{ id = 1, look = 1, name = 'A' }, { id = 1, look = 2, name = 'B' }]",
            "familiar = [{ look = 1, name = 'Nobody' }]",
        ] {
            assert!(Wardrobe::default().read(list).is_err(), "{list}");
        }
    }

    #[test]
    fn the_lists_of_the_server_are_read() {
        let mut wardrobe = Wardrobe::default();
        for list in [
            include_str!("../../../data/items/outfits.toml"),
            include_str!("../../../data/items/mounts.toml"),
            include_str!("../../../data/items/familiars.toml"),
        ] {
            wardrobe.read(list).unwrap();
        }
        let all = &wardrobe;
        assert_eq!(
            (all.outfits.len(), all.mounts.len(), all.familiars.len()),
            (274, 264, 20)
        );
    }
}
