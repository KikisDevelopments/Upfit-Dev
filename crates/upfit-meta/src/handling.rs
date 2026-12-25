//! handling.meta (`CHandlingDataMgr`): `HandlingData/Item type="CHandlingData"` entries.
//!
//! Top-level fields go through [`FIELDS`]; `SubHandlingData` (CCarHandlingData,
//! CVehicleWeaponHandlingData, CBikeHandlingData ...) and anything unknown is passed
//! through byte-exactly.

use crate::field::{self, f, FieldSpec, Kind};
use crate::xml::{Document, Element, Result, XmlError};

pub const FIELDS: &[FieldSpec] = &[
    f("handlingName", Kind::Text, "Identity", "= vehicles.meta handlingId (upper case)."),
    f("fMass", Kind::Num, "Physical", "Mass in kg."),
    f("fInitialDragCoeff", Kind::Num, "Physical", "Aerodynamic drag (higher = lower top speed)."),
    f("fDownforceModifier", Kind::Num, "Physical", ""),
    f("fPopUpLightRotation", Kind::Num, "Physical", ""),
    f("fPercentSubmerged", Kind::Num, "Physical", "% of height submerged before the vehicle floats."),
    f("vecCentreOfMassOffset", Kind::Vec3, "Physical", "Centre of mass shift (m)."),
    f("vecInertiaMultiplier", Kind::Vec3, "Physical", "Rotational inertia multipliers."),
    f("fDriveBiasFront", Kind::Num, "Transmission", "0 = RWD, 1 = FWD, between = AWD split."),
    f("nInitialDriveGears", Kind::Num, "Transmission", "Forward gears."),
    f("fInitialDriveForce", Kind::Num, "Transmission", "Engine power multiplier."),
    f("fDriveInertia", Kind::Num, "Transmission", "How fast the engine revs."),
    f("fClutchChangeRateScaleUpShift", Kind::Num, "Transmission", ""),
    f("fClutchChangeRateScaleDownShift", Kind::Num, "Transmission", ""),
    f("fInitialDriveMaxFlatVel", Kind::Num, "Transmission", "Top speed in km/h (roughly, on flat ground)."),
    f("fBrakeForce", Kind::Num, "Brakes & steering", ""),
    f("fBrakeBiasFront", Kind::Num, "Brakes & steering", "Front share of braking."),
    f("fHandBrakeForce", Kind::Num, "Brakes & steering", ""),
    f("fSteeringLock", Kind::Num, "Brakes & steering", "Max steering angle (degrees)."),
    f("fTractionCurveMax", Kind::Num, "Traction", "Cornering grip."),
    f("fTractionCurveMin", Kind::Num, "Traction", "Accelerating/braking grip."),
    f("fTractionCurveLateral", Kind::Num, "Traction", "Shape of the lateral traction curve (degrees)."),
    f("fTractionSpringDeltaMax", Kind::Num, "Traction", ""),
    f("fLowSpeedTractionLossMult", Kind::Num, "Traction", "Wheelspin at launch."),
    f("fCamberStiffnesss", Kind::Num, "Traction", "(Rockstar's spelling, three s)"),
    f("fTractionBiasFront", Kind::Num, "Traction", ""),
    f("fTractionLossMult", Kind::Num, "Traction", "Grip loss on loose surfaces."),
    f("fSuspensionForce", Kind::Num, "Suspension", ""),
    f("fSuspensionCompDamp", Kind::Num, "Suspension", ""),
    f("fSuspensionReboundDamp", Kind::Num, "Suspension", ""),
    f("fSuspensionUpperLimit", Kind::Num, "Suspension", ""),
    f("fSuspensionLowerLimit", Kind::Num, "Suspension", ""),
    f("fSuspensionRaise", Kind::Num, "Suspension", ""),
    f("fSuspensionBiasFront", Kind::Num, "Suspension", ""),
    f("fAntiRollBarForce", Kind::Num, "Suspension", ""),
    f("fAntiRollBarBiasFront", Kind::Num, "Suspension", ""),
    f("fRollCentreHeightFront", Kind::Num, "Suspension", ""),
    f("fRollCentreHeightRear", Kind::Num, "Suspension", ""),
    f("fCollisionDamageMult", Kind::Num, "Damage", ""),
    f("fWeaponDamageMult", Kind::Num, "Damage", ""),
    f("fDeformationDamageMult", Kind::Num, "Damage", ""),
    f("fEngineDamageMult", Kind::Num, "Damage", ""),
    f("fPetrolTankVolume", Kind::Num, "Damage", ""),
    f("fOilVolume", Kind::Num, "Damage", ""),
    f("fPetrolConsumptionRate", Kind::Num, "Damage", ""),
    f("fSeatOffsetDistX", Kind::Num, "Misc", ""),
    f("fSeatOffsetDistY", Kind::Num, "Misc", ""),
    f("fSeatOffsetDistZ", Kind::Num, "Misc", ""),
    f("nMonetaryValue", Kind::Num, "Misc", ""),
    f("strModelFlags", Kind::Text, "Flags", "Hex bit field (model flags)."),
    f("strHandlingFlags", Kind::Text, "Flags", "Hex bit field (handling flags)."),
    f("strDamageFlags", Kind::Text, "Flags", "Hex bit field (damage flags)."),
    f("AIHandling", Kind::Text, "Misc", "AVERAGE / SPORTS_CAR / TRUCK / CRAP."),
    f("SubHandlingData", Kind::Complex, "Sub-handling", "CCarHandlingData / CVehicleWeaponHandlingData ... (kept verbatim)."),
    f("fWeaponDamageScaledToVehHealthMult", Kind::Num, "Damage", ""),
];

pub fn spec(name: &str) -> Option<&'static FieldSpec> {
    FIELDS.iter().find(|s| s.name == name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlingMeta {
    pub doc: Document,
}

impl HandlingMeta {
    pub fn parse(s: &str) -> Result<Self> {
        let doc = Document::parse(s)?;
        if doc.root().name != "CHandlingDataMgr" {
            return Err(XmlError::Meta(format!("handling.meta root is <{}>", doc.root().name)));
        }
        Ok(HandlingMeta { doc })
    }

    pub fn items(&self) -> Vec<&Element> {
        self.doc.root().child("HandlingData").map(|d| d.children_named("Item").collect()).unwrap_or_default()
    }

    pub fn item_mut(&mut self, index: usize) -> Option<&mut Element> {
        self.doc.root_mut().child_mut("HandlingData")?.elements_mut().filter(|e| e.name == "Item").nth(index)
    }

    pub fn names(&self) -> Vec<String> {
        self.items().iter().map(|i| i.child("handlingName").map(|e| e.text_trim()).unwrap_or_default()).collect()
    }

    pub fn find(&self, handling_name: &str) -> Option<usize> {
        self.names().iter().position(|n| n.eq_ignore_ascii_case(handling_name))
    }

    pub fn get(&self, index: usize, field: &str) -> Option<String> {
        field::get(self.items().get(index)?, spec(field)?)
    }

    pub fn set(&mut self, index: usize, field: &str, value: &str) -> bool {
        let nl = self.doc.newline();
        let Some(s) = spec(field) else { return false };
        match self.item_mut(index) {
            Some(it) => field::set(it, s, value, FIELDS, nl),
            None => false,
        }
    }

    /// Sub-handling item types (`CCarHandlingData`, `NULL`, ...).
    pub fn sub_handling_types(&self, index: usize) -> Vec<String> {
        self.items()
            .get(index)
            .and_then(|i| i.child("SubHandlingData"))
            .map(|s| s.children_named("Item").map(|i| i.attr("type").unwrap_or("").to_string()).collect())
            .unwrap_or_default()
    }

    /// Copy every top-level value of `src` (except `handlingName`) into item `index`.
    /// SubHandlingData is replaced too when `with_sub` (kept otherwise).
    pub fn copy_from(&mut self, index: usize, src: &Element, with_sub: bool) -> usize {
        let nl = self.doc.newline();
        let Some(dst) = self.item_mut(index) else { return 0 };
        let mut n = field::copy_fields(dst, src, FIELDS, &["handlingName"], nl);
        if with_sub {
            if let (Some(s), Some(d)) = (src.child("SubHandlingData"), dst.child_mut("SubHandlingData")) {
                let mut s = s.clone();
                s.set_newlines(nl);
                if s.to_xml() != d.to_xml() {
                    *d = s;
                    n += 1;
                }
            }
        }
        n
    }
}

impl std::fmt::Display for HandlingMeta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.doc.fmt(f)
    }
}

/// The vanilla `police` CHandlingData item (update.rpf handling.meta), LF line endings.
pub const POLICE_ITEM: &str = include_str!("../data/police/handling_item.xml");

/// Same text as `tools/make_install_layouts.py::handling_meta(name)`.
pub fn police_template(name: &str) -> String {
    let item = crate::lf(POLICE_ITEM);
    let item = item.trim_end_matches('\n').replace("<handlingName>police</handlingName>", &format!("<handlingName>{}</handlingName>", name.to_uppercase()));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- vanilla 'police' handling (update.rpf handling.meta) renamed to {} by Upfit -->\n<CHandlingDataMgr>\n  <HandlingData>\n{item}\n  </HandlingData>\n</CHandlingDataMgr>\n",
        name.to_uppercase()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_and_copy() {
        let t = police_template("mycar");
        let mut h = HandlingMeta::parse(&t).unwrap();
        assert_eq!(h.to_string(), t);
        assert_eq!(h.names(), vec!["MYCAR"]);
        assert!(h.get(0, "fMass").is_some());
        assert!(!h.sub_handling_types(0).is_empty());
        assert!(h.set(0, "fMass", "2000.000000"));
        assert!(h.set(0, "vecCentreOfMassOffset", "0.000000 0.100000 0.000000"));
        let src = HandlingMeta::parse(&police_template("x")).unwrap();
        let n = h.copy_from(0, src.items()[0], true);
        assert_eq!(n, 2);
        assert_eq!(h.to_string(), t);
    }
}
