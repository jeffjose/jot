//! Color themes: the terminal's sixteen colors, its ground, text,
//! cursor and selection, and jot's own chrome made from them. The
//! default is VS Code's 2026 Dark, as its terminal shows it.

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub name: &'static str,
    pub dark: bool,
    pub bg: u32,
    pub fg: u32,
    pub cursor: u32,
    pub selection: u32,
    /// Black, red, green, yellow, blue, magenta, cyan, white; then the
    /// bright eight.
    pub ansi: [u32; 16],
}

impl Theme {
    pub fn by_name(name: &str) -> &'static Theme {
        crate::themes::by_name(name)
    }

}

const fn t(name: &'static str, dark: bool, bg: u32, fg: u32, cursor: u32, selection: u32, ansi: [u32; 16]) -> Theme {
    Theme { name, dark, bg, fg, cursor, selection, ansi }
}

pub static THEMES: &[Theme] = &[
    // VS Code's 2026 themes, from theme-defaults/themes/2026-*.json: their
    // terminal ground, text, cursor and selection (its translucent blue
    // laid over the ground), and VS Code's own sixteen colors, which
    // neither changes.
    t("Default", true, 0x191A1B, 0xCCCCCC, 0xBFBFBF, 0x1F323B, [
        0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5,
        0x666666, 0xF14C4C, 0x23D18B, 0xF5F543, 0x3B8EEA, 0xD670D6, 0x29B8DB, 0xE5E5E5,
    ]),
    t("Default Light", false, 0xFAFAFD, 0x3B3B3B, 0x202020, 0xD5E4F6, [
        0x000000, 0xCD3131, 0x00BC00, 0x949800, 0x0451A5, 0xBC05BC, 0x0598BC, 0x555555,
        0x666666, 0xCD3131, 0x14CE14, 0xB5BA00, 0x0451A5, 0xBC05BC, 0x0598BC, 0xA5A5A5,
    ]),
    t("Dark Modern", true, 0x181818, 0xCCCCCC, 0xAEAFAD, 0x264F78, [
        0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5,
        0x666666, 0xF14C4C, 0x23D18B, 0xF5F543, 0x3B8EEA, 0xD670D6, 0x29B8DB, 0xE5E5E5,
    ]),
    t("Light Modern", false, 0xF8F8F8, 0x3B3B3B, 0x000000, 0xADD6FF, [
        0x000000, 0xCD3131, 0x00BC00, 0x949800, 0x0451A5, 0xBC05BC, 0x0598BC, 0x555555,
        0x666666, 0xCD3131, 0x14CE14, 0xB5BA00, 0x0451A5, 0xBC05BC, 0x0598BC, 0xA5A5A5,
    ]),
    t("Catppuccin Mocha", true, 0x1E1E2E, 0xCDD6F4, 0xF5E0DC, 0x45475A, [
        0x45475A, 0xF38BA8, 0xA6E3A1, 0xF9E2AF, 0x89B4FA, 0xF5C2E7, 0x94E2D5, 0xBAC2DE,
        0x585B70, 0xF38BA8, 0xA6E3A1, 0xF9E2AF, 0x89B4FA, 0xF5C2E7, 0x94E2D5, 0xA6ADC8,
    ]),
    t("Catppuccin Latte", false, 0xEFF1F5, 0x4C4F69, 0xDC8A78, 0xBCC0CC, [
        0x5C5F77, 0xD20F39, 0x40A02B, 0xDF8E1D, 0x1E66F5, 0xEA76CB, 0x179299, 0xACB0BE,
        0x6C6F85, 0xD20F39, 0x40A02B, 0xDF8E1D, 0x1E66F5, 0xEA76CB, 0x179299, 0xBCC0CC,
    ]),
    t("Tokyo Night", true, 0x1A1B26, 0xC0CAF5, 0xC0CAF5, 0x283457, [
        0x15161E, 0xF7768E, 0x9ECE6A, 0xE0AF68, 0x7AA2F7, 0xBB9AF7, 0x7DCFFF, 0xA9B1D6,
        0x414868, 0xF7768E, 0x9ECE6A, 0xE0AF68, 0x7AA2F7, 0xBB9AF7, 0x7DCFFF, 0xC0CAF5,
    ]),
    t("Dracula", true, 0x282A36, 0xF8F8F2, 0xF8F8F2, 0x44475A, [
        0x21222C, 0xFF5555, 0x50FA7B, 0xF1FA8C, 0xBD93F9, 0xFF79C6, 0x8BE9FD, 0xF8F8F2,
        0x6272A4, 0xFF6E6E, 0x69FF94, 0xFFFFA5, 0xD6ACFF, 0xFF92DF, 0xA4FFFF, 0xFFFFFF,
    ]),
    t("One Dark", true, 0x282C34, 0xABB2BF, 0x528BFF, 0x3E4451, [
        0x282C34, 0xE06C75, 0x98C379, 0xE5C07B, 0x61AFEF, 0xC678DD, 0x56B6C2, 0xABB2BF,
        0x5C6370, 0xE06C75, 0x98C379, 0xE5C07B, 0x61AFEF, 0xC678DD, 0x56B6C2, 0xFFFFFF,
    ]),
    t("GitHub Dark", true, 0x0D1117, 0xE6EDF3, 0x2F81F7, 0x264F78, [
        0x484F58, 0xFF7B72, 0x3FB950, 0xD29922, 0x58A6FF, 0xBC8CFF, 0x39C5CF, 0xB1BAC4,
        0x6E7681, 0xFFA198, 0x56D364, 0xE3B341, 0x79C0FF, 0xD2A8FF, 0x56D4DD, 0xFFFFFF,
    ]),
    t("Nord", true, 0x2E3440, 0xD8DEE9, 0xD8DEE9, 0x434C5E, [
        0x3B4252, 0xBF616A, 0xA3BE8C, 0xEBCB8B, 0x81A1C1, 0xB48EAD, 0x88C0D0, 0xE5E9F0,
        0x4C566A, 0xBF616A, 0xA3BE8C, 0xEBCB8B, 0x81A1C1, 0xB48EAD, 0x8FBCBB, 0xECEFF4,
    ]),
    t("Gruvbox Dark", true, 0x282828, 0xEBDBB2, 0xEBDBB2, 0x504945, [
        0x282828, 0xCC241D, 0x98971A, 0xD79921, 0x458588, 0xB16286, 0x689D6A, 0xA89984,
        0x928374, 0xFB4934, 0xB8BB26, 0xFABD2F, 0x83A598, 0xD3869B, 0x8EC07C, 0xEBDBB2,
    ]),
    t("Gruvbox Light", false, 0xFBF1C7, 0x3C3836, 0x3C3836, 0xD5C4A1, [
        0xFBF1C7, 0xCC241D, 0x98971A, 0xD79921, 0x458588, 0xB16286, 0x689D6A, 0x7C6F64,
        0x928374, 0x9D0006, 0x79740E, 0xB57614, 0x076678, 0x8F3F71, 0x427B58, 0x3C3836,
    ]),
    t("Solarized Dark", true, 0x002B36, 0x839496, 0x93A1A1, 0x073642, [
        0x073642, 0xDC322F, 0x859900, 0xB58900, 0x268BD2, 0xD33682, 0x2AA198, 0xEEE8D5,
        0x002B36, 0xCB4B16, 0x586E75, 0x657B83, 0x839496, 0x6C71C4, 0x93A1A1, 0xFDF6E3,
    ]),
    t("Solarized Light", false, 0xFDF6E3, 0x657B83, 0x586E75, 0xEEE8D5, [
        0x073642, 0xDC322F, 0x859900, 0xB58900, 0x268BD2, 0xD33682, 0x2AA198, 0xEEE8D5,
        0x002B36, 0xCB4B16, 0x586E75, 0x657B83, 0x839496, 0x6C71C4, 0x93A1A1, 0xFDF6E3,
    ]),
    t("Rosé Pine", true, 0x191724, 0xE0DEF4, 0x524F67, 0x403D52, [
        0x26233A, 0xEB6F92, 0x31748F, 0xF6C177, 0x9CCFD8, 0xC4A7E7, 0xEBBCBA, 0xE0DEF4,
        0x6E6A86, 0xEB6F92, 0x31748F, 0xF6C177, 0x9CCFD8, 0xC4A7E7, 0xEBBCBA, 0xE0DEF4,
    ]),
    t("Kanagawa", true, 0x1F1F28, 0xDCD7BA, 0xC8C093, 0x2D4F67, [
        0x090618, 0xC34043, 0x76946A, 0xC0A36E, 0x7E9CD8, 0x957FB8, 0x6A9589, 0xC8C093,
        0x727169, 0xE82424, 0x98BB6C, 0xE6C384, 0x7FB4CA, 0x938AA9, 0x7AA89F, 0xDCD7BA,
    ]),
    t("Monokai", true, 0x272822, 0xF8F8F2, 0xF8F8F0, 0x49483E, [
        0x272822, 0xF92672, 0xA6E22E, 0xF4BF75, 0x66D9EF, 0xAE81FF, 0xA1EFE4, 0xF8F8F2,
        0x75715E, 0xF92672, 0xA6E22E, 0xF4BF75, 0x66D9EF, 0xAE81FF, 0xA1EFE4, 0xF9F8F5,
    ]),
];

/// The colors the accent can be, by name: Radix's ninth step, as jog
/// names them. Indigo is jog's, and the menus'.
pub static ACCENTS: &[(&str, u32)] = &[
    ("indigo", 0x3E63DD),
    ("blue", 0x0090FF),
    ("iris", 0x5B5BD6),
    ("violet", 0x6E56CF),
    ("purple", 0x8E4EC6),
    ("plum", 0xAB4ABA),
    ("pink", 0xD6409F),
    ("crimson", 0xE93D82),
    ("ruby", 0xE54666),
    ("red", 0xE5484D),
    ("tomato", 0xE54D2E),
    ("orange", 0xF76B15),
    ("amber", 0xFFC53D),
    ("gold", 0x978365),
    ("brown", 0xAD7F58),
    ("grass", 0x46A758),
    ("green", 0x30A46C),
    ("jade", 0x29A383),
    ("teal", 0x12A594),
    ("cyan", 0x00A2C7),
];

/// An accent by name, or as RRGGBB; indigo when it is neither.
pub fn accent(name: &str) -> u32 {
    let name = name.trim().trim_start_matches('#');
    ACCENTS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, c)| *c)
        .or_else(|| (name.len() == 6).then(|| u32::from_str_radix(name, 16).ok()).flatten())
        .unwrap_or(ACCENTS[0].1)
}

/// The colors of jot's own windows (settings, the palette, menus),
/// made from a theme so they sit with it: light on a light theme.
#[derive(Clone, Copy)]
pub struct Chrome {
    pub panel: u32,
    pub side: u32,
    pub edge: u32,
    pub field: u32,
    pub hover: u32,
    pub text: u32,
    pub dim: u32,
    pub faint: u32,
}

impl Theme {
    pub fn chrome(&self) -> Chrome {
        let m = |share: u32| crate::canvas::mix(self.bg, self.fg, share);
        if self.dark {
            Chrome {
                panel: crate::canvas::mix(self.bg, 0xFFFFFF, 8),
                side: self.bg,
                edge: m(48),
                field: m(26),
                hover: m(40),
                text: crate::canvas::mix(self.fg, 0xFFFFFF, 90),
                dim: m(165),
                faint: m(105),
            }
        } else {
            Chrome {
                panel: crate::canvas::mix(self.bg, 0xFFFFFF, 200),
                side: m(10),
                edge: m(40),
                field: m(14),
                hover: m(28),
                text: self.fg,
                dim: m(165),
                faint: m(110),
            }
        }
    }
}

/// Accents far from each other and from the blues, in the order
/// workspaces are given them.
pub static AUTO: [&str; 11] = ["orange", "jade", "crimson", "amber", "violet", "cyan", "tomato", "grass", "plum", "teal", "pink"];

/// How light a color is, 0 to 1, as the eye has it (Rec. 709 weights on
/// sRGB): for words on it, dark or light.
pub fn luma(c: u32) -> f32 {
    let (r, g, b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

/// The colors a machine's badge may have: none that reads as how it is
/// (the user, 2026-12-16: red looked errored; no green, orange or red),
/// which its dot says (green reached, amber trying, red down).
pub static MACHINE_COLORS: [&str; 8] = ["indigo", "blue", "iris", "violet", "purple", "plum", "pink", "cyan"];

/// The color a machine's badge has when it was not given one (Settings ›
/// Machines): one of MACHINE_COLORS, by its host's name, the same from day
/// to day.
pub fn machine_tint(host: &str) -> u32 {
    let h = host.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    accent(MACHINE_COLORS[(h % MACHINE_COLORS.len() as u64) as usize])
}

/// The accent of AUTO a workspace named `name` is given, the colors in
/// `used` taken: as workspace_accents picks them.
pub fn give_tint(name: &str, used: &[u32]) -> &'static str {
    let h = name.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let start = (h % AUTO.len() as u64) as usize;
    (0..AUTO.len()).map(|k| AUTO[(start + k) % AUTO.len()]).find(|a| !used.contains(&accent(a))).unwrap_or(AUTO[start])
}

/// Each workspace's accent, and whether it was given one rather than
/// choosing it. The first has the default; each other without one of its
/// own gets one of AUTO, picked by its name so it keeps the same one from
/// day to day, and none the same as another's while there are enough.
pub fn workspace_accents(workspaces: &[(&str, Option<&str>)], default: u32, auto: bool) -> Vec<(u32, bool)> {
    let mut used: Vec<u32> = vec![default];
    used.extend(workspaces.iter().filter_map(|(_, a)| a.map(accent)));
    workspaces
        .iter()
        .enumerate()
        .map(|(i, (name, chosen))| match chosen {
            Some(a) => (accent(a), false),
            None if i == 0 || !auto => (default, false),
            None => {
                // FNV-1a: the same name, the same start, on every run.
                let h = name.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
                let start = (h % AUTO.len() as u64) as usize;
                let pick = (0..AUTO.len()).map(|k| accent(AUTO[(start + k) % AUTO.len()])).find(|c| !used.contains(c)).unwrap_or_else(|| accent(AUTO[start]));
                used.push(pick);
                (pick, true)
            }
        })
        .collect()
}

#[cfg(test)]
mod machine_tint_tests {
    use super::*;

    /// A machine's badge color is one of MACHINE_COLORS, by its name, the
    /// same each time; and how light a color is tells dark words from light.
    #[test]
    fn a_machine_keeps_its_color() {
        assert_eq!(machine_tint("skyfall"), machine_tint("skyfall"));
        for h in ["skyfall", "woodwind", "cinderblock", "gpu-01", "nas", "fakehost"] {
            assert!(MACHINE_COLORS.iter().any(|a| accent(a) == machine_tint(h)), "{h}");
        }
        for status in ["red", "ruby", "crimson", "tomato", "orange", "amber", "grass", "green", "jade"] {
            assert!(!MACHINE_COLORS.contains(&status), "{status}");
        }
        let many: std::collections::HashSet<u32> = ["skyfall", "woodwind", "cinderblock", "gpu-01", "nas"].iter().map(|h| machine_tint(h)).collect();
        assert!(many.len() >= 3, "{many:?}");
        assert!(luma(0xFFC53D) > 0.45 && luma(0x6E56CF) < 0.45);
    }
}
