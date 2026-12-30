//! Deterministic keyboard edges; input arrives through stock ViceHook callbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub mods: u8,
    pub key: u32,
}
pub const CTRL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;
// Persist Windows key names independently of the active keyboard layout.
const OEM_KEYS: &[(u32, &str)] = &[
    (0xba, "OEM1"),
    (0xbb, "Plus"),
    (0xbc, "Comma"),
    (0xbd, "Minus"),
    (0xbe, "Period"),
    (0xbf, "OEM2"),
    (0xc0, "OEM3"),
    (0xdb, "OEM4"),
    (0xdc, "OEM5"),
    (0xdd, "OEM6"),
    (0xde, "OEM7"),
    (0xe2, "OEM102"),
];

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn MapVirtualKeyW(code: u32, mode: u32) -> u32;
}

impl Chord {
    /// No shortcut. No key press produces this chord.
    pub const NONE: Self = Self { mods: 0, key: 0 };
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.eq_ignore_ascii_case("none") {
            return Ok(Self::NONE);
        }
        let mut mods = 0;
        let mut key = None;
        for part in text.split('+').map(str::trim) {
            let upper = part.to_ascii_uppercase();
            let bit = match upper.as_str() {
                "CTRL" | "CONTROL" => CTRL,
                "SHIFT" => SHIFT,
                "ALT" => ALT,
                _ => 0,
            };
            if bit != 0 {
                if mods & bit != 0 {
                    return Err("Repeated modifier".into());
                }
                mods |= bit;
                continue;
            }
            let k = if upper.len() == 1 && upper.as_bytes()[0].is_ascii_alphanumeric() {
                u32::from(upper.as_bytes()[0])
            } else if let Some(n) = upper
                .strip_prefix('F')
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|n| (1..=24).contains(n))
            {
                0x6f + n
            } else {
                match upper.as_str() {
                    "SPACE" => 0x20,
                    "INSERT" => 0x2d,
                    "DELETE" => 0x2e,
                    "HOME" => 0x24,
                    "END" => 0x23,
                    "PAGEUP" => 0x21,
                    "PAGEDOWN" => 0x22,
                    "," => 0xbc,
                    "." => 0xbe,
                    "-" => 0xbd,
                    _ => OEM_KEYS
                        .iter()
                        .find(|(_, name)| name.eq_ignore_ascii_case(part))
                        .map(|&(vk, _)| vk)
                        .ok_or("Unsupported key")?,
                }
            };
            if key.replace(k).is_some() {
                return Err("Use one main key".into());
            }
        }
        let chord = Self {
            mods,
            key: key.ok_or("A main key is required")?,
        };
        chord.validate()?;
        Ok(chord)
    }
    pub fn validate(self) -> Result<(), String> {
        if self.mods & !7 != 0
            || !((0x30..=0x5a).contains(&self.key) && (self.key <= 0x39 || self.key >= 0x41)
                || (0x70..=0x87).contains(&self.key)
                || OEM_KEYS.iter().any(|&(vk, _)| vk == self.key)
                || matches!(self.key, 0x20..=0x24 | 0x2d | 0x2e))
        {
            return Err("Unsupported or reserved key".into());
        }
        if self.key == 0x2d {
            return Err("Insert is reserved for ViceHook plugin reload".into());
        }
        if self.mods & ALT != 0 && matches!(self.key, 0x73 | 0x20) {
            return Err("Reserved Windows shortcut".into());
        }
        // BMT's ATM editor accepts these keys regardless of Ctrl/Shift (Alt is ignored).
        if self.mods & (CTRL | ALT) == (CTRL | ALT) && self.key == 0x2e {
            return Err("Reserved Windows shortcut".into());
        }
        if self.mods & ALT == 0
            && ((0x30..=0x39).contains(&self.key) || matches!(self.key, 0x24 | 0x23 | 0x2e))
        {
            return Err("Conflicts with BetterMoneyTransfer ATM editing".into());
        }
        Ok(())
    }
    pub fn label(self) -> String {
        self.format_key(true)
    }
    pub fn ini_name(self) -> String {
        self.format_key(false)
    }
    fn format_key(self, display: bool) -> String {
        if self == Self::NONE {
            return "None".into();
        }
        let mut s = String::new();
        for (bit, label) in [(CTRL, "Ctrl+"), (SHIFT, "Shift+"), (ALT, "Alt+")] {
            if self.mods & bit != 0 {
                s.push_str(label)
            }
        }
        s.push_str(&match self.key {
            0x70..=0x87 => format!("F{}", self.key - 0x6f),
            0x30..=0x39 | 0x41..=0x5a => char::from_u32(self.key).unwrap().to_string(),
            0x20 => "Space".into(),
            0x21 => "PageUp".into(),
            0x22 => "PageDown".into(),
            0x23 => "End".into(),
            0x24 => "Home".into(),
            0x2d => "Insert".into(),
            0x2e => "Delete".into(),
            vk => {
                let name = OEM_KEYS
                    .iter()
                    .find(|&&(key, _)| key == vk)
                    .map_or("?", |&(_, name)| name);
                // MAPVK_VK_TO_CHAR. Fall back to the stable name for dead keys and separators.
                #[cfg(windows)]
                if display && name != "?" {
                    let mapped = unsafe { MapVirtualKeyW(vk, 2) };
                    if let Some(ch) =
                        char::from_u32(mapped).filter(|c| !c.is_control() && *c != '+')
                    {
                        return format!("{s}{ch}");
                    }
                }
                let _ = display;
                name.into()
            }
        });
        s
    }
}
#[derive(Clone)]
pub struct Keys {
    down: [bool; 256],
}
impl Default for Keys {
    fn default() -> Self {
        Self { down: [false; 256] }
    }
}
impl Keys {
    pub fn event(&mut self, key: u32, repeat: bool, up: bool) -> Option<Chord> {
        let i = usize::try_from(key).ok().filter(|i| *i < 256)?;
        let was = self.down[i];
        self.down[i] = !up;
        if up || was || repeat || matches!(key,0|0x10..=0x12|0xa0..=0xa5|0x5b|0x5c) {
            return None;
        }
        if self.down[0x5b] || self.down[0x5c] {
            return None;
        }
        let held = |keys: &[usize]| keys.iter().any(|k| self.down[*k]);
        Some(Chord {
            key,
            mods: (u8::from(held(&[0x11, 0xa2, 0xa3])) * CTRL)
                | (u8::from(held(&[0x10, 0xa0, 0xa1])) * SHIFT)
                | (u8::from(held(&[0x12, 0xa4, 0xa5])) * ALT),
        })
    }
    pub fn clear(&mut self) {
        self.down.fill(false)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oem_capture_and_ini_roundtrip() {
        for &(vk, _) in OEM_KEYS {
            let mut keys = Keys::default();
            keys.event(0x11, false, false);
            let chord = keys.event(vk, false, false).unwrap();
            assert_eq!(chord.mods, CTRL);
            assert_eq!(Chord::parse(&chord.ini_name()), Ok(chord));
            assert_ne!(chord.label(), "Ctrl+?");
            assert_eq!(keys.event(vk, true, false), None);
        }
        assert_eq!(Chord::parse(".").unwrap().key, 0xbe);
        assert_eq!(Chord::parse(",").unwrap().key, 0xbc);
        assert!(Chord::parse("OEM99").is_err());
    }
    #[test]
    fn chords_edges_and_modifier_equality() {
        let c = Chord::parse("Ctrl+Shift+F7").unwrap();
        assert_eq!(c.label(), "Ctrl+Shift+F7");
        let mut k = Keys::default();
        k.event(0xa3, false, false);
        k.event(0xa0, false, false);
        assert_eq!(k.event(0x76, false, false), Some(c));
        assert_eq!(k.event(0x76, false, false), None);
        k.event(0x76, false, true);
        k.event(0xa4, false, false);
        assert_ne!(k.event(0x76, false, false), Some(c));
        k.clear();
        assert_eq!(k.event(0x76, true, false), None);
        for s in [
            "Ctrl",
            "Ctrl+F7+F8",
            "Escape",
            "Alt+F4",
            "1",
            "Ctrl+1",
            "Ctrl+Ctrl+F7",
            "Ctrl+Insert",
        ] {
            assert!(Chord::parse(s).is_err(), "{s}")
        }
        assert!(Chord::parse("Alt+1").is_ok());
        assert!(Chord::parse("Q").is_ok());
        assert!(Chord::parse("Ctrl+Alt+Delete").is_err());
        for s in ["None", "none"] {
            assert_eq!(Chord::parse(s), Ok(Chord::NONE));
        }
        assert_eq!(Chord::NONE.label(), "None");
        assert!(Chord::parse("Ctrl+None").is_err());
        k.clear();
        assert_eq!(k.event(0, false, false), None);
        k.event(0x5b, false, false);
        assert_eq!(k.event(0x51, false, false), None);
    }
}
