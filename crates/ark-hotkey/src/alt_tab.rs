//! `LWin & Tab::AltTab` and the like: hotkeys that move through the windows
//! with Alt+Tab. The hook itself sends their keys, as AHK does.

use crate::keys::{Hotkey, Key, Mods};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AltTab {
    /// The next window.
    Next,
    /// The one before.
    Previous,
    /// Opens or closes the menu.
    Menu,
    /// Opens the menu, or goes to the next window if it is open.
    MenuNext,
    /// Closes the menu; the key does its own when there is none.
    Dismiss,
}

const SHIFT: u16 = 0xA0;
const ALT: u16 = 0xA4;
const TAB: u16 = 0x09;

/// Keys that a hotkey sends: virtual key and whether it goes up.
pub type Keys = Vec<(u16, bool)>;

/// What the first key of `a & b::AltTab` has to release when it goes up.
#[derive(Debug, Default, Clone, Copy)]
pub struct Put {
    pub alt: bool,
    pub shift: bool,
}

impl Put {
    pub fn release(self) -> Keys {
        [(ALT, self.alt), (SHIFT, self.shift)].into_iter().filter(|k| k.1).map(|k| (k.0, true)).collect()
    }
}

impl AltTab {
    pub fn from_name(name: &str) -> Option<AltTab> {
        Some(match name.to_ascii_lowercase().as_str() {
            "alttab" => AltTab::Next,
            "shiftalttab" => AltTab::Previous,
            "alttabmenu" => AltTab::Menu,
            "alttabandmenu" => AltTab::MenuNext,
            "alttabmenudismiss" => AltTab::Dismiss,
            _ => return None,
        })
    }

    /// `<^a::AltTab` is `LCtrl & a::AltTab`: Alt+Tab ends when that key goes up.
    pub fn adapt(self, hotkey: Hotkey) -> Result<Hotkey, &'static str> {
        let mods = &hotkey.mods;
        if !matches!(self, AltTab::Next | AltTab::Previous) || hotkey.prefix.is_some() || !mods.any() {
            return Ok(hotkey);
        }
        let wanted = [mods.ctrl, mods.alt, mods.shift, mods.win];
        let mut keys = Vec::new();
        for ((bit, left, right), wanted) in Mods::BITS.into_iter().zip(wanted) {
            let sides = (mods.left & bit != 0, mods.right & bit != 0);
            if wanted && sides == (false, false) {
                return Err("This AltTab hotkey must specify which key (L or R).");
            }
            keys.extend(sides.0.then_some(left));
            keys.extend(sides.1.then_some(right));
        }
        let [vk] = keys[..] else { return Err("This AltTab hotkey must have exactly one modifier/prefix.") };
        Ok(Hotkey { mods: Mods::default(), prefix: Some(Key { vk, name: format!("vk{vk:X}"), sc: 0 }), ..hotkey })
    }

    /// The keys to send; `menu` is whether the list of windows is open and
    /// `put` what the first key of the combination holds. `None`: the key does
    /// its own.
    pub fn keys(self, menu: &mut bool, put: Option<&mut Put>) -> Option<Keys> {
        let held = |keys: [u16; 2]| keys.into_iter().filter(|k| ark_win::key_down(*k as i32)).collect::<Vec<_>>();
        let (alt, ctrl, shift) = (held([0xA4, 0xA5]), held([0xA2, 0xA3]), held([0xA0, 0xA1]));
        let mut keys = Keys::new();
        let tab = [(TAB, false), (TAB, true)];
        let combination = matches!(self, AltTab::Next | AltTab::Previous) && put.is_some();
        if combination || matches!(self, AltTab::Menu | AltTab::MenuNext) && !*menu {
            // With Ctrl it would be another list; nobody presses it again.
            let opening = !combination;
            if opening {
                keys.extend(shift.iter().map(|k| (*k, true)));
                keys.extend(ctrl.iter().map(|k| (*k, true)));
            }
            if alt.is_empty() {
                keys.push((ALT, false));
            }
            if !opening {
                keys.extend(ctrl.iter().map(|k| (*k, true)));
            }
            if let Some(put) = put.filter(|_| combination) {
                put.alt = true;
                if self == AltTab::Previous {
                    put.shift = true;
                    if shift.is_empty() {
                        keys.push((SHIFT, false));
                    }
                } else if put.shift && !shift.is_empty() {
                    keys.push((SHIFT, true));
                }
            }
            keys.extend(tab);
            if opening {
                keys.extend(shift.iter().map(|k| (*k, false)));
            }
            *menu = true;
            return Some(keys);
        }
        if !*menu {
            return None;
        }
        match self {
            AltTab::Menu | AltTab::Dismiss => {
                *menu = false;
                keys.push((alt.first().copied().unwrap_or(ALT), true));
            }
            AltTab::Previous if shift.is_empty() => {
                keys.push((SHIFT, false));
                keys.extend(tab);
                keys.push((SHIFT, true));
            }
            _ => keys.extend(tab),
        }
        Some(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::parse_hotkey;

    #[test]
    fn the_first_key_of_an_alt_tab_has_to_be_one() {
        let adapted = |spec: &str, kind: AltTab| kind.adapt(parse_hotkey(spec).unwrap());
        let prefix = |spec: &str| adapted(spec, AltTab::Next).unwrap().prefix.map(|k| k.vk);
        assert_eq!(prefix("<^a"), Some(0xA2));
        assert_eq!(prefix("LWin & Tab"), Some(0x5B));
        assert_eq!(prefix("F1"), None);
        assert!(adapted("#a", AltTab::Previous).is_err() && adapted("<^<!a", AltTab::Next).is_err());
        assert!(adapted("#a", AltTab::Menu).is_ok());
        assert_eq!(AltTab::from_name("ALTTABMENU"), Some(AltTab::Menu));
    }

    #[test]
    fn alt_tab_without_a_menu_leaves_the_key_alone() {
        let mut open = false;
        assert_eq!(AltTab::Next.keys(&mut open, None), None);
        assert_eq!(AltTab::Dismiss.keys(&mut open, None), None);
        assert!(!open);
    }

    #[test]
    fn unknown_keys_are_told_by_name() {
        let error = |spec: &str| parse_hotkey(spec).unwrap_err();
        assert_eq!(error("^foo"), "Invalid key name.\n  Specifically: foo");
        assert_eq!(error("a & vk41sc01E"), "Invalid key name.\n  Specifically: vk41sc01E");
        assert_eq!(parse_hotkey("sc200").unwrap().key.sc, 0x200);
        assert_eq!(parse_hotkey("vk141").unwrap().key.vk, 0x41);
    }
}
