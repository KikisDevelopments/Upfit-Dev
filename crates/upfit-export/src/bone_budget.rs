//! How many bones a car has room for. All bones count together: doors, wheels, extras,
//! sirens and siren glass share one skeleton.

use std::collections::BTreeSet;

use upfit_library::sirens;
use upfit_meta::SirenLimit;
use upfit_rage::validate::envelope::MAX_BONES;
use upfit_scene::Scene;

use crate::rig::Rig;

/// Where the cap comes from. The readme of the SirenSetting Limit Adjuster v2.0.4: "there is still a
/// limit of 128 total bones on a single vehicle". The export reports more as an error.
pub const SOURCE: &str = "the readme of the SirenSetting Limit Adjuster names 128 bones as the limit for one vehicle, and the export reports more as an error";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoneBudget {
    /// Bones the exported skeleton gets.
    pub used: usize,
    /// The most a car can have.
    pub cap: usize,
    /// Siren bones among [`BoneBudget::used`] (`siren1`, `siren2`...; glass bones are not counted).
    pub sirens: usize,
    pub limit: SirenLimit,
    /// Siren bones that can still be added: a free number within the siren limit and a free bone for each.
    pub more_sirens: usize,
}

impl BoneBudget {
    /// From the bone names of a skeleton.
    pub fn of<'a>(bones: impl Iterator<Item = &'a str>, limit: SirenLimit) -> BoneBudget {
        let (mut used, mut numbers) = (0, BTreeSet::new());
        for b in bones {
            used += 1;
            numbers.extend(sirens::siren_number(b));
        }
        let slots = (1..=limit.rows()).filter(|n| !numbers.contains(n)).count();
        BoneBudget { used, cap: MAX_BONES, sirens: numbers.len(), limit, more_sirens: slots.min(MAX_BONES.saturating_sub(used)) }
    }

    /// Bones left for anything.
    pub fn free(&self) -> usize {
        self.cap.saturating_sub(self.used)
    }

    /// Bones above the cap: the package is written, but the export reports an error.
    pub fn over(&self) -> usize {
        self.used.saturating_sub(self.cap)
    }

    /// One line for people.
    pub fn line(&self) -> String {
        let head = format!("{} of {} bones used, {} of them sirens", self.used, self.cap, self.sirens);
        if self.over() > 0 {
            return format!("{head}: {} too many, an export has errors until they are removed", self.over());
        }
        // which of the two limits stops first
        let why = if self.more_sirens == self.free() { "the bone limit".to_string() } else { format!("the siren limit of {}", self.limit) };
        match self.more_sirens {
            0 => format!("{head}. No room for more sirens because of {why}"),
            n => format!("{head}. Room for {n} more because of {why}"),
        }
    }
}

/// The budget of an open model, counted on the skeleton the export builds.
pub fn bone_budget(scene: &Scene) -> BoneBudget {
    BoneBudget::of(Rig::build(scene).bones.iter().map(|b| b.name.as_str()), sirens::limit(scene))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budget(other: usize, sirens: std::ops::RangeInclusive<u32>, limit: &str) -> BoneBudget {
        let names: Vec<String> = (0..other).map(|i| format!("misc_{i}")).chain(sirens.map(|n| format!("siren{n}"))).collect();
        BoneBudget::of(names.iter().map(String::as_str), SirenLimit::from_prop(Some(limit)))
    }

    #[test]
    fn the_smaller_limit_counts() {
        // the stock cruiser's numbers
        let b = budget(76, 1..=18, "20");
        assert_eq!((b.used, b.cap, b.free(), b.sirens, b.more_sirens), (94, 128, 34, 18, 2));
        assert_eq!(b.line(), "94 of 128 bones used, 18 of them sirens. Room for 2 more because of the siren limit of 20");
        assert_eq!(budget(76, 1..=18, "32").more_sirens, 14);
        // a car full of other bones: the bones run out first
        let b = budget(107, 1..=18, "32");
        assert_eq!((b.free(), b.more_sirens), (3, 3));
        assert_eq!(b.line(), "125 of 128 bones used, 18 of them sirens. Room for 3 more because of the bone limit");
        // a limit of a newer version counts as the largest known one
        assert_eq!(budget(0, 1..=18, "48"), budget(0, 1..=18, "32"));
    }

    #[test]
    fn full_and_over() {
        let b = budget(108, 1..=20, "32");
        assert_eq!((b.free(), b.over(), b.more_sirens), (0, 0, 0));
        assert!(b.line().ends_with("No room for more sirens because of the bone limit"));
        let b = budget(30, 1..=20, "20");
        assert!(b.more_sirens == 0 && b.line().ends_with("No room for more sirens because of the siren limit of 20"));
        let b = budget(120, 1..=9, "20");
        assert_eq!((b.free(), b.over(), b.more_sirens), (0, 1, 0));
        assert!(b.line().ends_with("1 too many, an export has errors until they are removed"));
    }

    #[test]
    fn gaps_and_glass() {
        // siren25 is above the limit of 20: it takes a bone, not a number that could light
        let b = BoneBudget::of(["chassis", "siren1", "siren3", "siren25", "siren_glass1"].into_iter(), SirenLimit::GAME);
        assert_eq!((b.used, b.sirens, b.more_sirens), (5, 3, 18));
    }
}
