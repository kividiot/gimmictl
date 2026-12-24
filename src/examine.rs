//! Describes connected keyboards from what Linux already read when they were plugged in.
//! Reads sysfs only: no device is opened and nothing is sent. Serial numbers are left out.
use crate::models::{self, Family};
use std::{fmt, fs, io, path::Path};

pub const USB_DEVICES: &str = "/sys/bus/usb/devices";

/// Vendor IDs seen on GMMK keyboards. Other brands may share them, so an unlisted product is
/// reported as just that.
const VENDORS: [u16; 3] = [0x320f, 0x342d, 0x3794];
/// Raw HID channel of QMK and VIA. The GMMK Eternal uses the same one for its own commands.
const QMK_CHANNEL: (u16, u16) = (0xff60, 0x61);

#[derive(Debug, PartialEq)]
pub struct Device {
    pub id: (u16, u16),
    pub product: String,
    /// bcdDevice as Linux prints it, such as 0103.
    pub version: String,
    pub interfaces: Vec<Interface>,
}

#[derive(Debug, PartialEq)]
pub struct Interface {
    pub number: String,
    /// Class, subclass and protocol, such as 03/01/01 for a boot keyboard.
    pub class: String,
    pub descriptors: Vec<Vec<u8>>,
}

/// The text comes from the device, so nothing in it may control the terminal.
fn attribute(dir: &Path, name: &str) -> Option<String> {
    let raw = fs::read(dir.join(name)).ok()?;
    let text = String::from_utf8_lossy(&raw);
    Some(text.trim().chars().filter(|c| !c.is_control()).collect())
}

fn hex_attribute(dir: &Path, name: &str) -> Option<u16> {
    u16::from_str_radix(&attribute(dir, name)?, 16).ok()
}

fn read_interface(dir: &Path) -> Option<Interface> {
    let part = |name| attribute(dir, name).unwrap_or_else(|| "??".into());
    let mut hid: Vec<_> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            Some((
                e.file_name(),
                fs::read(e.path().join("report_descriptor")).ok()?,
            ))
        })
        .collect();
    hid.sort();
    Some(Interface {
        number: attribute(dir, "bInterfaceNumber")?,
        class: [
            part("bInterfaceClass"),
            part("bInterfaceSubClass"),
            part("bInterfaceProtocol"),
        ]
        .join("/"),
        descriptors: hid.into_iter().map(|(_, d)| d).collect(),
    })
}

/// Known keyboards, and unlisted devices with a vendor ID that GMMK keyboards use.
pub fn scan(root: &Path) -> io::Result<Vec<Device>> {
    let mut dirs: Vec<_> = fs::read_dir(root)?.flatten().map(|e| e.path()).collect();
    dirs.sort();
    let mut devices = Vec::new();
    for dir in dirs {
        let (Some(vendor), Some(product)) = (
            hex_attribute(&dir, "idVendor"),
            hex_attribute(&dir, "idProduct"),
        ) else {
            continue; // an interface, or a device that just went away
        };
        let id = (vendor, product);
        if models::identify(id).is_none() && !VENDORS.contains(&vendor) {
            continue;
        }
        let mut interfaces: Vec<_> = fs::read_dir(&dir)?
            .flatten()
            .filter_map(|e| read_interface(&e.path()))
            .collect();
        interfaces.sort_by(|a, b| a.number.cmp(&b.number));
        devices.push(Device {
            id,
            product: attribute(&dir, "product").unwrap_or_else(|| "not given".into()),
            version: attribute(&dir, "bcdDevice").unwrap_or_else(|| "not given".into()),
            interfaces,
        });
    }
    Ok(devices)
}

/// Usage page and usage of each top-level collection in a HID report descriptor.
pub fn usages(descriptor: &[u8]) -> Vec<(u16, u16)> {
    let (mut found, mut page, mut usage, mut depth) = (Vec::new(), 0u16, None, 0u32);
    let mut rest = descriptor;
    while let Some((&prefix, tail)) = rest.split_first() {
        if prefix == 0xfe {
            // Long item: size, tag, data.
            let Some(next) = tail.first().and_then(|&n| tail.get(2 + n as usize..)) else {
                break;
            };
            rest = next;
            continue;
        }
        let size = [0, 1, 2, 4][(prefix & 3) as usize];
        let Some(data) = tail.get(..size) else { break };
        rest = &tail[size..];
        let value = data.iter().rev().fold(0u32, |v, &b| v << 8 | b as u32);
        match prefix & 0xfc {
            0x04 => page = value as u16,
            // A four-byte usage carries its own page. The first usage names the collection.
            0x08 if usage.is_none() => {
                usage = Some(((size == 4).then_some((value >> 16) as u16), value as u16))
            }
            0xa0 => {
                if depth == 0 {
                    let (own_page, id) = usage.unwrap_or((None, 0));
                    found.push((own_page.unwrap_or(page), id));
                }
                depth += 1;
                usage = None;
            }
            0xc0 => {
                depth = depth.saturating_sub(1);
                usage = None;
            }
            // Input, output and feature items end the scope of a usage.
            0x80 | 0x90 | 0xb0 => usage = None,
            _ => {}
        }
    }
    found
}

fn usage_text((page, usage): (u16, u16)) -> String {
    let name = match (page, usage) {
        (1, 2) => " mouse",
        (1, 5) => " gamepad",
        (1, 6) => " keyboard",
        (1, 0x80) => " system control",
        (0x0c, 1) => " media keys",
        _ => "",
    };
    format!("{page:04x}/{usage:04x}{name}")
}

impl Device {
    /// Interfaces that have a top-level collection with this usage.
    fn interfaces_with(&self, wanted: (u16, u16)) -> Vec<&str> {
        self.interfaces
            .iter()
            .filter(|i| i.descriptors.iter().any(|d| usages(d).contains(&wanted)))
            .map(|i| i.number.as_str())
            .collect()
    }

    fn version_note(&self, family: Option<Family>) -> &'static str {
        match family {
            Some(Family::He) if models::is_tested(self.id) => " (main firmware)",
            Some(Family::He) => " (probably the main firmware, not confirmed on this model)",
            Some(Family::Classic | Family::Numpad | Family::Wireless) => {
                " (probably the firmware version, not confirmed on this model)"
            }
            _ => "",
        }
    }
}

impl fmt::Display for Device {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let known = models::identify(self.id);
        let family = known.map(|(_, family)| family);
        let mut line =
            |label: &str, value: String| writeln!(f, "{:<17}{value}", format!("{label}:"));
        line(
            "model",
            known.map_or("not in gimmictl's list".into(), |(name, _)| name.into()),
        )?;
        line("usb id", format!("{:04x}:{:04x}", self.id.0, self.id.1))?;
        line("product name", self.product.clone())?;
        line(
            "usb version",
            format!("{}{}", self.version, self.version_note(family)),
        )?;
        match family {
            Some(family) => {
                line("command set", family.describe().into())?;
                let channel = family.settings_usage();
                let place = match self.interfaces_with(channel)[..] {
                    [] => "not found".into(),
                    ref on => format!("on interface {}", on.join(", ")),
                };
                line("settings", format!("{} {place}", usage_text(channel)))?;
            }
            None => line(
                "note",
                "could be a new model, a wireless receiver, a mouse or another brand".into(),
            )?,
        }
        if family != Some(Family::Eternal) && !self.interfaces_with(QMK_CHANNEL).is_empty() {
            line(
                "qmk/via",
                "has the channel QMK and VIA use, so it may run QMK".into(),
            )?;
        }
        for i in &self.interfaces {
            writeln!(f, "interface {} (class {})", i.number, i.class)?;
            if i.descriptors.is_empty() {
                writeln!(f, "  no HID descriptor")?;
            }
            for d in &i.descriptors {
                let names: Vec<_> = usages(d).into_iter().map(usage_text).collect();
                writeln!(f, "  usages: {}", names.join(", "))?;
                for row in d.chunks(24) {
                    let bytes: Vec<_> = row.iter().map(|b| format!("{b:02x}")).collect();
                    writeln!(f, "  {}", bytes.join(" "))?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SETTINGS: [u8; 9] = [0x06, 0xff, 0xff, 0x09, 0x02, 0xa1, 0x01, 0xc0, 0x00];

    /// A made-up sysfs tree, removed again when the test ends.
    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("gimmictl-{name}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn device(&self, port: &str, id: (&str, &str), descriptor: &[u8]) {
            let dir = self.0.join(port);
            let hid = dir.join(format!("{port}:1.2/0003:X.0001"));
            fs::create_dir_all(&hid).unwrap();
            for (name, value) in [
                ("idVendor", id.0),
                ("idProduct", id.1),
                ("bcdDevice", "0103"),
                ("product", "Key\x1b[31mboard"),
                ("serial", "SECRET"),
            ] {
                fs::write(dir.join(name), format!("{value}\n")).unwrap();
            }
            fs::write(hid.parent().unwrap().join("bInterfaceNumber"), "02\n").unwrap();
            fs::write(hid.join("report_descriptor"), descriptor).unwrap();
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reads_top_level_usages() {
        assert_eq!(usages(&SETTINGS[..8]), [(0xffff, 2)]);
        // Keyboard with a nested collection, then media keys.
        let two = [
            0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0xc0, 0xc0, 0x05, 0x0c,
            0x09, 0x01, 0xa1, 0x01, 0xc0,
        ];
        assert_eq!(usages(&two), [(1, 6), (0x0c, 1)]);
        // A four-byte usage brings its page; a long item is skipped.
        let long = [
            0xfe, 0x02, 0x00, 0xa1, 0x01, 0x0b, 0x61, 0x00, 0x60, 0xff, 0xa1, 0x01, 0xc0,
        ];
        assert_eq!(usages(&long), [(0xff60, 0x61)]);
    }

    #[test]
    fn survives_broken_descriptors() {
        for bad in [&[0x06, 0xff][..], &[0xfe], &[0xfe, 9, 0], &[0xc0, 0xc0]] {
            assert_eq!(usages(bad), []);
        }
    }

    #[test]
    fn reports_known_and_unlisted_devices() {
        let tree = Tree::new("examine");
        tree.device("1-1", ("342d", "e3f3"), &SETTINGS);
        tree.device("1-2", ("3794", "ffff"), &SETTINGS);
        tree.device("1-3", ("046d", "c52b"), &SETTINGS); // another vendor
        let devices = scan(&tree.0).unwrap();
        assert_eq!(devices.len(), 2);
        let known = devices[0].to_string();
        assert!(known.contains("GMMK 3 HE 75% ISO"));
        assert!(known.contains("0103 (main firmware)"));
        assert!(known.contains("ffff/0002 on interface 02"));
        assert!(devices[1].to_string().contains("not in gimmictl's list"));
        for text in devices.iter().map(|d| d.to_string()) {
            assert!(!text.contains("SECRET"));
            assert!(!text.contains('\x1b'));
        }
    }

    #[test]
    fn notices_qmk_and_a_missing_settings_channel() {
        let tree = Tree::new("examine-qmk");
        let qmk = [0x06, 0x60, 0xff, 0x09, 0x61, 0xa1, 0x01, 0xc0];
        tree.device("1-1", ("320f", "5044"), &qmk);
        tree.device("1-2", ("3794", "b010"), &qmk);
        let devices = scan(&tree.0).unwrap();
        let pro = devices[0].to_string();
        assert!(pro.contains("ff01/0001 not found") && pro.contains("may run QMK"));
        assert!(!devices[1].to_string().contains("QMK"));
    }
}
