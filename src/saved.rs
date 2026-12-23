//! Remembers the actuation gimmictl last sent, because the keyboard cannot report it. This is not
//! what the keyboard has if something else changed it since. No I/O with the keyboard here.
use crate::actuation::{parse_rapid_trigger, parse_travel, Actuation};
use std::{env, fs, io::ErrorKind, path::Path, path::PathBuf};

const HEADER: &str = "\
# The actuation gimmictl last sent, per keyboard model, profile and layer.
# Changing this file does not change the keyboard.
";

/// `$XDG_DATA_HOME/gimmictl/actuation`, normally in `~/.local/share`.
pub fn path() -> Result<PathBuf, String> {
    let dir = |name| env::var_os(name).map(PathBuf::from);
    dir("XDG_DATA_HOME")
        .filter(|d| d.is_absolute())
        .or_else(|| Some(dir("HOME")?.join(".local/share")))
        .map(|d| d.join("gimmictl/actuation"))
        .ok_or_else(|| "HOME is not set".into())
}

/// Start of the line for one model and 0-based profile and layer.
fn key((vendor, product): (u16, u16), (profile, layer): (u8, u8)) -> String {
    format!(
        "{vendor:04x}:{product:04x} profile={} layer={} ",
        profile + 1,
        layer + 1
    )
}

fn to_text((point, rapid): Actuation) -> String {
    let rapid = rapid.map_or("off".into(), |r| {
        format!("{},{}", r.press.number(), r.release.number())
    });
    format!("point={} rapid={rapid}", point.number())
}

fn from_text(s: &str) -> Option<Actuation> {
    let (point, rapid) = s.trim_end().strip_prefix("point=")?.split_once(" rapid=")?;
    let rapid = match rapid {
        "off" => None,
        _ => Some(parse_rapid_trigger(rapid).ok()?),
    };
    Some((parse_travel(point).ok()?, rapid))
}

fn read(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(HEADER.into()),
        result => result.map_err(|e| format!("{}: {e}", path.display())),
    }
}

/// What was last sent, if anything.
pub fn load(path: &Path, id: (u16, u16), active: (u8, u8)) -> Result<Option<Actuation>, String> {
    let text = read(path)?;
    let key = key(id, active);
    let Some(value) = text.lines().find_map(|l| l.strip_prefix(&key)) else {
        return Ok(None);
    };
    from_text(value)
        .map(Some)
        .ok_or_else(|| format!("{}: cannot read \"{value}\"", path.display()))
}

/// Replaces what was last sent; `None` forgets it. Leaves all other lines alone.
pub fn store(
    path: &Path,
    id: (u16, u16),
    active: (u8, u8),
    sent: Option<Actuation>,
) -> Result<(), String> {
    let key = key(id, active);
    let mut lines = read(path)?
        .lines()
        .filter(|l| !l.starts_with(&key))
        .map(String::from)
        .collect::<Vec<_>>();
    lines.extend(sent.map(|a| key + &to_text(a)));
    // Through a second file, so that a crash cannot leave half a file.
    let new = path.with_extension("new");
    path.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&new, lines.join("\n") + "\n"))
        .and_then(|()| fs::rename(&new, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: (u16, u16) = (0x342d, 0xe3f3);

    fn temporary(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("gimmictl-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn remembers_each_profile_and_layer() {
        let dir = temporary("remembers");
        let path = dir.join("new/actuation");
        let plain = (parse_travel("1.5").unwrap(), None);
        let rapid = (
            parse_travel("0.2").unwrap(),
            Some(parse_rapid_trigger("0.3,3.7").unwrap()),
        );
        assert_eq!(load(&path, ID, (0, 0)), Ok(None));
        store(&path, ID, (0, 0), Some(rapid)).unwrap();
        store(&path, ID, (2, 1), Some(rapid)).unwrap();
        store(&path, ID, (0, 0), Some(plain)).unwrap();
        assert_eq!(load(&path, ID, (0, 0)), Ok(Some(plain)));
        assert_eq!(load(&path, ID, (2, 1)), Ok(Some(rapid)));
        assert_eq!(load(&path, ID, (2, 0)), Ok(None));
        assert_eq!(load(&path, (1, 2), (0, 0)), Ok(None));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!(
                "{HEADER}342d:e3f3 profile=3 layer=2 point=0.2 rapid=0.3,3.7\n\
                 342d:e3f3 profile=1 layer=1 point=1.5 rapid=off\n"
            )
        );
        store(&path, ID, (0, 0), None).unwrap();
        assert_eq!(load(&path, ID, (0, 0)), Ok(None));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reports_damage_and_keeps_other_lines() {
        let dir = temporary("damage");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("actuation");
        fs::write(
            &path,
            "# mine\n342d:e3f3 profile=1 layer=1 point=9 rapid=off\n",
        )
        .unwrap();
        assert!(load(&path, ID, (0, 0)).is_err());
        store(&path, ID, (0, 0), None).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "# mine\n");
        assert!(store(&path.join("below-a-file"), ID, (0, 0), None).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
