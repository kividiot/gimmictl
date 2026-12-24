//! Keyboards that speak the GMMK 3 HE protocol, by the USB IDs they use over a cable.

#[derive(Debug, PartialEq)]
pub struct Model {
    pub name: &'static str,
    /// Each model exists under up to three vendor/product IDs.
    pub ids: [(u16, u16); 3],
    pub wireless: bool,
}

/// IDs somebody has actually used this tool with. Everything else is read-only by default.
pub const TESTED: &[(u16, u16)] = &[(0x342d, 0xe3f3)];

const fn model(name: &'static str, a: u16, b: u16, c: u16, wireless: bool) -> Model {
    Model {
        name,
        ids: [(0x342d, a), (0x3794, b), (0x3794, c)],
        wireless,
    }
}

pub const MODELS: [Model; 18] = [
    model("GMMK 3 HE 65% ANSI", 0xe3dd, 0xb319, 0xb306, false),
    model("GMMK 3 HE 65% ISO", 0xe3f2, 0xb339, 0xb326, false),
    model("GMMK 3 HE 75% ANSI", 0xe3de, 0xb31a, 0xb307, false),
    model("GMMK 3 HE 75% ISO", 0xe3f3, 0xb33a, 0xb327, false),
    model("GMMK 3 HE 100% ANSI", 0xe3df, 0xb31b, 0xb308, false),
    model("GMMK 3 HE 100% ISO", 0xe3f4, 0xb33b, 0xb328, false),
    model("GMMK 3 PRO HE 65% ANSI", 0xe3da, 0xb310, 0xb300, false),
    model("GMMK 3 PRO HE 65% ISO", 0xe3ef, 0xb330, 0xb320, false),
    model("GMMK 3 PRO HE 75% ANSI", 0xe3db, 0xb311, 0xb301, false),
    model("GMMK 3 PRO HE 75% ISO", 0xe3f0, 0xb331, 0xb321, false),
    model("GMMK 3 PRO HE 100% ANSI", 0xe3dc, 0xb312, 0xb302, false),
    model("GMMK 3 PRO HE 100% ISO", 0xe3f1, 0xb332, 0xb322, false),
    model(
        "GMMK 3 PRO HE 65% Wireless ANSI",
        0xe3d7,
        0xb313,
        0xb303,
        true,
    ),
    model(
        "GMMK 3 PRO HE 65% Wireless ISO",
        0xe3ec,
        0xb333,
        0xb323,
        true,
    ),
    model(
        "GMMK 3 PRO HE 75% Wireless ANSI",
        0xe3d8,
        0xb315,
        0xb304,
        true,
    ),
    model(
        "GMMK 3 PRO HE 75% Wireless ISO",
        0xe3ed,
        0xb335,
        0xb324,
        true,
    ),
    model(
        "GMMK 3 PRO HE 100% Wireless ANSI",
        0xe3d9,
        0xb317,
        0xb305,
        true,
    ),
    model(
        "GMMK 3 PRO HE 100% Wireless ISO",
        0xe3ee,
        0xb337,
        0xb325,
        true,
    ),
];

/// Which commands a keyboard understands, as far as Glorious CORE 2.1.25 shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    He,
    Classic,
    Numpad,
    Wireless,
    Gmbk,
    Eternal,
}

impl Family {
    pub fn describe(self) -> &'static str {
        match self {
            Self::He => "GMMK 3 HE, supported by gimmictl",
            Self::Classic => "classic GMMK, not supported yet",
            Self::Numpad => "GMMK Numpad, not supported yet",
            Self::Wireless => "GMMK 3 PRO wireless, not supported yet",
            Self::Gmbk => "GMBK, not supported yet",
            Self::Eternal => "GMMK Eternal, not supported yet",
        }
    }

    /// HID usage page and usage of the settings channel over a cable.
    pub fn settings_usage(self) -> (u16, u16) {
        match self {
            Self::He => (0xffff, 0x02),
            Self::Classic | Self::Numpad | Self::Wireless | Self::Gmbk => (0xff01, 0x01),
            Self::Eternal => (0xff60, 0x61),
        }
    }
}

/// Keyboards gimmictl can name but not talk to, by the USB IDs they use over a cable.
pub const OTHERS: [(&str, Family, (u16, u16)); 31] = [
    ("GMMK PRO ANSI", Family::Classic, (0x320f, 0x5044)),
    ("GMMK PRO ISO", Family::Classic, (0x320f, 0x5046)),
    ("GMMK PRO ANSI", Family::Classic, (0x320f, 0x5092)),
    ("GMMK PRO ISO", Family::Classic, (0x320f, 0x5093)),
    ("GMMK 2 65% ANSI", Family::Classic, (0x320f, 0x5045)),
    ("GMMK 2 65% ISO", Family::Classic, (0x320f, 0x504a)),
    ("GMMK 2 96% ANSI", Family::Classic, (0x320f, 0x504b)),
    ("GMMK 2 96% ISO", Family::Classic, (0x320f, 0x505a)),
    ("GMMK 3 100% ANSI", Family::Classic, (0x342d, 0xe3c8)),
    ("GMMK 3 100% ISO", Family::Classic, (0x342d, 0xe3d1)),
    ("GMMK 3 75% ANSI", Family::Classic, (0x342d, 0xe3c9)),
    ("GMMK 3 75% ISO", Family::Classic, (0x342d, 0xe3d2)),
    ("GMMK 3 65% ANSI", Family::Classic, (0x342d, 0xe3ca)),
    ("GMMK 3 65% ISO", Family::Classic, (0x342d, 0xe3d3)),
    ("GMMK 3 PRO 100% ANSI", Family::Classic, (0x342d, 0xe3c5)),
    ("GMMK 3 PRO 100% ISO", Family::Classic, (0x342d, 0xe3ce)),
    ("GMMK 3 PRO 75% ANSI", Family::Classic, (0x342d, 0xe3c6)),
    ("GMMK 3 PRO 75% ISO", Family::Classic, (0x342d, 0xe3cf)),
    ("GMMK 3 PRO 65% ANSI", Family::Classic, (0x342d, 0xe3c7)),
    ("GMMK 3 PRO 65% ISO", Family::Classic, (0x342d, 0xe3d0)),
    (
        "GMMK 3 PRO 100% Wireless ANSI",
        Family::Wireless,
        (0x342d, 0xe3cb),
    ),
    (
        "GMMK 3 PRO 100% Wireless ISO",
        Family::Wireless,
        (0x342d, 0xe3d4),
    ),
    (
        "GMMK 3 PRO 75% Wireless ANSI",
        Family::Wireless,
        (0x342d, 0xe3cc),
    ),
    (
        "GMMK 3 PRO 75% Wireless ISO",
        Family::Wireless,
        (0x342d, 0xe3d5),
    ),
    (
        "GMMK 3 PRO 65% Wireless ANSI",
        Family::Wireless,
        (0x342d, 0xe3cd),
    ),
    (
        "GMMK 3 PRO 65% Wireless ISO",
        Family::Wireless,
        (0x342d, 0xe3d6),
    ),
    ("GMMK Numpad", Family::Numpad, (0x320f, 0x5088)),
    ("GMBK 75% ANSI", Family::Gmbk, (0x3794, 0xb000)),
    ("GMBK 75% ISO", Family::Gmbk, (0x3794, 0xb001)),
    ("GMMK Eternal 96% ANSI", Family::Eternal, (0x3794, 0xb010)),
    ("GMMK Eternal 96% ISO", Family::Eternal, (0x3794, 0xb011)),
];

/// Name and command set of any keyboard in the lists, supported or not.
pub fn identify(id: (u16, u16)) -> Option<(&'static str, Family)> {
    find(id).map(|m| (m.name, Family::He)).or_else(|| {
        OTHERS
            .iter()
            .find(|(_, _, other)| *other == id)
            .map(|(name, family, _)| (*name, *family))
    })
}

pub fn find(id: (u16, u16)) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.ids.contains(&id))
}

pub fn is_tested(id: (u16, u16)) -> bool {
    TESTED.contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique() {
        let ids: Vec<_> = MODELS
            .iter()
            .flat_map(|m| m.ids)
            .chain(OTHERS.iter().map(|o| o.2))
            .collect();
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    }

    #[test]
    fn looks_up_models() {
        assert_eq!(find((0x342d, 0xe3f3)).unwrap().name, "GMMK 3 HE 75% ISO");
        assert_eq!(find((0x342d, 0xe3d2)), None); // GMMK 3 without HE: other protocol
        assert_eq!(
            identify((0x342d, 0xe3d2)),
            Some(("GMMK 3 75% ISO", Family::Classic))
        );
        assert_eq!(identify((0x342d, 0xe3f3)).unwrap().1, Family::He);
        assert!(TESTED.iter().all(|id| find(*id).is_some()));
        assert!(!is_tested((0x342d, 0xe3de)));
    }

    #[test]
    fn udev_rule_covers_every_model() {
        let rules = include_str!("../70-gimmictl.rules");
        for (vid, pid) in MODELS.iter().flat_map(|m| m.ids) {
            let vendor = format!("ATTRS{{idVendor}}==\"{vid:04x}\"");
            assert!(
                rules
                    .lines()
                    .any(|l| l.contains(&vendor) && l.contains(&format!("{pid:04x}"))),
                "{vid:04x}:{pid:04x} missing"
            );
        }
    }
}
