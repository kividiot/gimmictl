//! Finds the keyboard through sysfs and exchanges 64-byte feature reports over hidraw.
use crate::{
    models::{self, Model},
    protocol::Report,
};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};

/// Usage page 0xFFFF, usage 2: the settings interface.
const SETTINGS_DESCRIPTOR: [u8; 5] = [0x06, 0xff, 0xff, 0x09, 0x02];
const WIRE_LEN: usize = 65; // report ID 0 + 64 bytes
/// Same pause inglorious-core-linux leaves after each command.
const SETTLE: Duration = Duration::from_millis(550);

/// _IOC(_IOC_READ | _IOC_WRITE, 'H', nr, len)
const fn hid_ioctl(nr: u64, len: usize) -> u64 {
    (3 << 30) | ((len as u64) << 16) | ((b'H' as u64) << 8) | nr
}
const HIDIOCSFEATURE: u64 = hid_ioctl(6, WIRE_LEN);
const HIDIOCGFEATURE: u64 = hid_ioctl(7, WIRE_LEN);

pub struct Found {
    pub node: PathBuf,
    pub id: (u16, u16),
    pub model: &'static Model,
    usb: PathBuf,
}

/// Vendor and product from a uevent line like `HID_ID=0003:0000342D:0000E3F3` (0003 is USB).
fn usb_id(uevent: &str) -> Option<(u16, u16)> {
    let id = uevent
        .lines()
        .find_map(|l| l.strip_prefix("HID_ID=0003:"))?;
    let (vendor, product) = id.split_once(':')?;
    let hex = |s| {
        u32::from_str_radix(s, 16)
            .ok()
            .and_then(|v| u16::try_from(v).ok())
    };
    Some((hex(vendor)?, hex(product)?))
}

/// Reads sysfs only; nothing is sent to the keyboard.
pub fn find() -> Result<Found, String> {
    let mut found = Vec::new();
    for entry in fs::read_dir("/sys/class/hidraw")
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let device = entry.path().join("device");
        let Some(id) = fs::read_to_string(device.join("uevent"))
            .ok()
            .and_then(|u| usb_id(&u))
        else {
            continue;
        };
        let Some(model) = models::find(id) else {
            continue;
        };
        if !fs::read(device.join("report_descriptor"))
            .is_ok_and(|d| d.starts_with(&SETTINGS_DESCRIPTOR))
        {
            continue;
        }
        // <usb device>/<interface>/<hid device>
        let Ok(hid) = fs::canonicalize(&device) else {
            continue;
        };
        let Some(usb) = hid.ancestors().nth(2) else {
            continue;
        };
        found.push(Found {
            node: Path::new("/dev").join(entry.file_name()),
            id,
            model,
            usb: usb.into(),
        });
    }
    match found.len() {
        0 => Err("no supported keyboard found (see `gimmictl models`)".into()),
        1 => Ok(found.remove(0)),
        n => Err(format!(
            "{n} matching keyboards found; leave only one plugged in"
        )),
    }
}

impl Found {
    pub fn port(&self) -> String {
        self.usb
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into()
    }

    /// Polling interval the typing interface advertises, e.g. "125us".
    pub fn interval(&self) -> Result<String, String> {
        let path = self.usb.join(format!("{}:1.0/ep_81/interval", self.port()));
        fs::read_to_string(&path)
            .map(|s| s.trim().to_string())
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn open(&self) -> Result<Keyboard, String> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.node)
            .map(Keyboard)
            .map_err(|e| {
                let hint = if e.kind() == io::ErrorKind::PermissionDenied {
                    " (install 70-gimmictl.rules, see README.md)"
                } else {
                    ""
                };
                format!("cannot open {}: {e}{hint}", self.node.display())
            })
    }
}

pub struct Keyboard(File);

impl Keyboard {
    fn ioctl(&self, request: u64, wire: &mut [u8; WIRE_LEN]) -> Result<(), String> {
        // SAFETY: the fd is open and `wire` is exactly the length encoded in `request`.
        let n = unsafe { libc::ioctl(self.0.as_raw_fd(), request as _, wire.as_mut_ptr()) };
        match n {
            n if n < 0 => Err(format!(
                "keyboard I/O failed: {}",
                io::Error::last_os_error()
            )),
            n if n as usize != WIRE_LEN => Err(format!("short transfer: {n} of {WIRE_LEN} bytes")),
            _ => Ok(()),
        }
    }

    pub fn send(&self, report: &Report) -> Result<(), String> {
        let mut wire = to_wire(report);
        self.ioctl(HIDIOCSFEATURE, &mut wire)?;
        sleep(SETTLE);
        Ok(())
    }

    pub fn query(&self, report: &Report) -> Result<Report, String> {
        let reply = self.query_unchecked(report)?;
        if reply[0] != report[0] {
            return Err(format!(
                "reply is for command {:02x}, expected {:02x}",
                reply[0], report[0]
            ));
        }
        Ok(reply)
    }

    /// For commands whose reply does not start with the command they answer.
    pub fn query_unchecked(&self, report: &Report) -> Result<Report, String> {
        self.send(report)?;
        let mut wire = [0; WIRE_LEN];
        self.ioctl(HIDIOCGFEATURE, &mut wire)?;
        let mut reply = [0; 64];
        reply.copy_from_slice(&wire[1..]);
        Ok(reply)
    }
}

pub fn to_wire(report: &Report) -> [u8; WIRE_LEN] {
    let mut wire = [0; WIRE_LEN];
    wire[1..].copy_from_slice(report);
    wire
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_usb_id() {
        let uevent = "DRIVER=hid-generic\nHID_ID=0003:0000342D:0000E3F3\nHID_NAME=x";
        assert_eq!(usb_id(uevent), Some((0x342d, 0xe3f3)));
        assert_eq!(usb_id("HID_ID=0005:0000342D:0000E3E3"), None); // Bluetooth
    }

    #[test]
    fn ioctl_numbers() {
        assert_eq!(HIDIOCSFEATURE, 0xC041_4806);
        assert_eq!(HIDIOCGFEATURE, 0xC041_4807);
    }

    #[test]
    fn wire_starts_with_report_id_zero() {
        let mut r = [0; 64];
        r[0] = 4;
        assert_eq!(to_wire(&r)[..2], [0, 4]);
    }
}
