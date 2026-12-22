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
        let ids: Vec<_> = MODELS.iter().flat_map(|m| m.ids).collect();
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    }

    #[test]
    fn looks_up_models() {
        assert_eq!(find((0x342d, 0xe3f3)).unwrap().name, "GMMK 3 HE 75% ISO");
        assert_eq!(find((0x342d, 0xe3d2)), None); // GMMK 3 without HE: other protocol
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
