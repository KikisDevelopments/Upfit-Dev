//! The cars of the game that have a siren setting, by name, so that a stock setting can be picked by car.
//!
//! Model and setting: measured, `sirenSettings` of the game's carvariations files (base, update and the DLC up to
//! "A Safehouse in the Hills", build 3751). Names and updates: the vehicle list of the Cfx.re documentation; `polignus` is
//! missing there and named after GTABase. The two FIB cars share one name in the game, the bracket is ours.
//! `pbus` and `policet3` are emergency vehicles without a siren setting, so they are not here.

use crate::carcols::{vanilla_presets, SirenSetting};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Police,
    Law,
    Rescue,
    Service,
}
use Group::*;

impl Group {
    pub const ALL: [Group; 4] = [Police, Law, Rescue, Service];

    pub fn label(self) -> &'static str {
        match self {
            Police => "Police",
            Law => "Sheriff, FIB and park rangers",
            Rescue => "Ambulance, fire and lifeguard",
            Service => "Other vehicles with warning lights",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StockCar {
    pub group: Group,
    pub model: &'static str,
    pub name: &'static str,
    /// id of its siren setting in the game
    pub setting: u32,
    /// the update it came with, empty = base game
    pub update: &'static str,
}

const fn c(group: Group, model: &'static str, name: &'static str, setting: u32, update: &'static str) -> StockCar {
    StockCar { group, model, name, setting, update }
}

#[rustfmt::skip]
pub const STOCK_CARS: [StockCar; 41] = [
    c(Police, "police", "Police Cruiser", 13, ""),
    c(Police, "police2", "Police Cruiser", 1, ""),
    c(Police, "police3", "Police Cruiser", 2, ""),
    c(Police, "police4", "Unmarked Cruiser", 1, ""),
    c(Police, "police5", "Stanier LE Cruiser", 16, "The Chop Shop"),
    c(Police, "policeb", "Police Bike", 6, ""),
    c(Police, "policeb2", "Police Bike", 20, "Money Fronts"),
    c(Police, "policet", "Police Transporter", 5, ""),
    c(Police, "policeold1", "Police Rancher", 5, ""),
    c(Police, "policeold2", "Police Roadcruiser", 8, ""),
    c(Police, "polbuffalo", "Buffalo Cruiser", 16, "A Safehouse in the Hills"),
    c(Police, "polbuffalo6", "Buffalo STX Pursuit", 16, "A Safehouse in the Hills"),
    c(Police, "polcaracara", "Caracara Pursuit", 16, "Agents of Sabotage"),
    c(Police, "polcoquette4", "Coquette D10 Pursuit", 16, "Agents of Sabotage"),
    c(Police, "poldominator10", "Dominator FX Interceptor", 18, "Bottom Dollar Bounties"),
    c(Police, "poldorado", "Dorado Cruiser", 19, "Bottom Dollar Bounties"),
    c(Police, "polfaction2", "Outreach Faction", 17, "Agents of Sabotage"),
    c(Police, "polgauntlet", "Gauntlet Interceptor", 16, "The Chop Shop"),
    c(Police, "polgreenwood", "Greenwood Cruiser", 17, "Bottom Dollar Bounties"),
    c(Police, "polignus", "Ignus Pursuit", 16, "A Safehouse in the Hills"),
    c(Police, "polimpaler5", "Impaler SZ Cruiser", 19, "Bottom Dollar Bounties"),
    c(Police, "polimpaler6", "Impaler LX Cruiser", 17, "Bottom Dollar Bounties"),
    c(Police, "polterminus", "Terminus Patrol", 16, "Agents of Sabotage"),
    c(Police, "riot", "Police Riot", 1, ""),
    c(Police, "riot2", "RCV", 14, "The Doomsday Heist"),
    c(Law, "sheriff", "Sheriff Cruiser", 13, ""),
    c(Law, "sheriff2", "Sheriff SUV", 1, ""),
    c(Law, "fbi", "FIB (Buffalo)", 1, ""),
    c(Law, "fbi2", "FIB (Granger)", 1, ""),
    c(Law, "pranger", "Park Ranger", 1, ""),
    c(Rescue, "ambulance", "Ambulance", 4, ""),
    c(Rescue, "firetruk", "Fire Truck", 7, ""),
    c(Rescue, "lguard", "Lifeguard", 10, ""),
    c(Service, "airtug", "Airtug", 9, ""),
    c(Service, "boxville", "Boxville", 9, ""),
    c(Service, "boxville6", "Boxville (LSDS)", 9, "The Chop Shop"),
    c(Service, "pbus2", "Festival Bus", 15, "After Hours"),
    c(Service, "towtruck", "Tow Truck", 9, ""),
    c(Service, "towtruck2", "Tow Truck", 9, ""),
    c(Service, "towtruck3", "Tow Truck", 9, "The Chop Shop"),
    c(Service, "towtruck4", "Tow Truck", 9, "The Chop Shop"),
];

impl StockCar {
    pub fn label(&self) -> String {
        format!("{} ({})", self.name, self.model)
    }

    /// Does this car match what was typed: every word is in its name, model, update or setting?
    pub fn matches(&self, typed: &str) -> bool {
        let all = format!("{} {} {} {} {}", self.name, self.model, self.update, self.group.label(), self.setting).to_lowercase();
        typed.to_lowercase().split_whitespace().all(|w| all.contains(w))
    }

    /// The setting of this car as the game has it.
    pub fn siren_setting(&self) -> Option<SirenSetting> {
        vanilla_presets().0.into_iter().find(|s| s.id == self.setting)
    }
}

pub fn by_model(model: &str) -> Option<&'static StockCar> {
    STOCK_CARS.iter().find(|c| c.model.eq_ignore_ascii_case(model))
}

/// Said wherever a stock setting can be picked.
pub const FIT_HINT: &str = "A stock setting fits only a car whose sirens have the same numbers and places as those of the car it comes from.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carcols::{check_ids, package_ids, CarcolsFile, PackageIds, VANILLA_SIREN_IDS, VANILLA_SIREN_USERS};

    #[test]
    fn every_car_has_a_setting_that_round_trips() {
        for c in &STOCK_CARS {
            let s = c.siren_setting().unwrap_or_else(|| panic!("{}: no setting {}", c.model, c.setting));
            assert!(s.sirens.len() == 20 && s.extra.is_empty() && s.sirens.iter().all(|r| r.extra.is_empty()), "{}", c.model);
            assert!(s.sirens.iter().any(|r| r.flash || r.rotate), "{}: nothing lights up", c.model);
            assert_eq!(SirenSetting::from_element(&s.to_element()).unwrap(), s, "{}", c.model);
            // as it goes into a package: an id of its own, never one of the game or a reserved one
            for ssla in [false, true] {
                let ids = package_ids(c.model, ssla);
                assert!(!VANILLA_SIREN_IDS.contains(&ids.siren) && check_ids(PackageIds { light: 230, ..ids }, ssla).is_empty(), "{} {ids:?}", c.model);
                let mut f = CarcolsFile::new_empty();
                f.upsert_siren(&SirenSetting { id: ids.siren, ..s.clone() });
                let back = CarcolsFile::parse(&f.to_string()).unwrap().siren(ids.siren).unwrap();
                assert_eq!(SirenSetting { id: s.id, ..back }, s, "{}", c.model);
            }
        }
    }

    /// The table and the older list of users say the same, and no car is in twice.
    #[test]
    fn the_table_covers_every_user_of_a_setting() {
        for (id, users) in VANILLA_SIREN_USERS {
            for u in users.split(", ").filter(|u| *u != "-") {
                assert_eq!(by_model(u).map(|c| c.setting), Some(id), "{u}");
            }
        }
        let mut m: Vec<_> = STOCK_CARS.iter().map(|c| c.model).collect();
        m.sort();
        m.dedup();
        assert_eq!(m.len(), STOCK_CARS.len());
        for id in VANILLA_SIREN_IDS {
            assert!([0, 3, 11, 12].contains(&id) || STOCK_CARS.iter().any(|c| c.setting == id), "setting {id} has no car");
        }
    }

    #[test]
    fn searching() {
        let of = |t: &str| STOCK_CARS.iter().filter(|c| c.matches(t)).map(|c| c.model).collect::<Vec<_>>();
        assert_eq!(of("gauntlet"), ["polgauntlet"]);
        assert_eq!(of("BIKE police"), ["policeb", "policeb2"]);
        assert_eq!(of("chop shop pol"), ["police5", "polgauntlet"]);
        assert_eq!(of(""), STOCK_CARS.map(|c| c.model));
        assert!(of("delorean").is_empty());
    }
}
