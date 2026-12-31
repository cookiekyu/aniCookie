//! The colour themes you can choose under Settings.

use eframe::egui::Color32;

pub struct Colors {
    pub background: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub nav: Color32,
    pub nav_text: Color32,
    pub nav_active: Color32,
    pub nav_line: Color32,
    pub text: Color32,
    pub strong: Color32,
    pub weak: Color32,
    pub link: Color32,
    pub accent: Color32,
    /// Text on `accent`.
    pub on_accent: Color32,
    pub good: Color32,
    pub bad: Color32,
}

pub struct Palette {
    /// As saved in the settings file.
    pub id: &'static str,
    pub name: &'static str,
    pub colors: &'static Colors,
    /// For a theme that follows Windows: its light side, with `colors` as the dark one.
    pub light: Option<&'static Colors>,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const fn one(id: &'static str, name: &'static str, colors: &'static Colors) -> Palette {
    Palette { id, name, colors, light: None }
}

/// The first one is the default.
pub static PALETTES: [Palette; 12] = [
    Palette { id: "auto", name: "AniList", colors: &DARK, light: Some(&LIGHT) },
    one("hinano", "Tachibana Hinano", &HINANO),
    one("hinano-light", "Tachibana Hinano Light", &HINANO_LIGHT),
    one("catppuccin-mocha", "Catppuccin Mocha", &MOCHA),
    one("catppuccin-latte", "Catppuccin Latte", &LATTE),
    one("dracula", "Dracula", &DRACULA),
    one("tokyo-night", "Tokyo Night", &TOKYO_NIGHT),
    one("nord", "Nord", &NORD),
    one("gruvbox", "Gruvbox", &GRUVBOX),
    one("rose-pine", "Rosé Pine", &ROSE_PINE),
    one("one-dark", "One Dark", &ONE_DARK),
    one("monokai", "Monokai", &MONOKAI),
];

/// The default if there is no such theme, for example after going back to an older version.
pub fn find(id: &str) -> &'static Palette {
    PALETTES.iter().find(|p| p.id == id).unwrap_or(&PALETTES[0])
}

static DARK: Colors = Colors {
    background: hex(0x0b1622),
    panel: hex(0x151f2e),
    raised: hex(0x1e2a38),
    nav: hex(0x152232),
    nav_text: hex(0xa0b1c5),
    nav_active: hex(0xf0f6fc),
    nav_line: hex(0x3db4f2),
    text: hex(0x9fadbd),
    strong: hex(0xe0e9f2),
    weak: hex(0x8596a5),
    link: hex(0x3db4f2),
    accent: hex(0x2b6cd2),
    on_accent: hex(0xffffff),
    good: hex(0x7bd555),
    bad: hex(0xf06e82),
};

/// The navigation bar is dark here too, as on AniList.
static LIGHT: Colors = Colors {
    background: hex(0xedf1f5),
    panel: hex(0xfafafa),
    raised: hex(0xdde6ee),
    nav: hex(0x2b2d42),
    nav_text: hex(0xa0b1c5),
    nav_active: hex(0xf0f6fc),
    nav_line: hex(0x3db4f2),
    text: hex(0x506276),
    strong: hex(0x212d3b),
    weak: hex(0x5c6d80),
    link: hex(0x0c70b2),
    accent: hex(0x2b6cd2),
    on_accent: hex(0xffffff),
    good: hex(0x2e7d23),
    bad: hex(0xc82846),
};

/// Tachibana Hinano of VSPO!: her member colour #FA96C8, on the dark brown side of her hair,
/// with the lavender and white of her outfit.
static HINANO: Colors = Colors {
    background: hex(0x1c1619),
    panel: hex(0x282024),
    raised: hex(0x3a2d34),
    nav: hex(0x32262c),
    nav_text: hex(0xd3bfca),
    nav_active: hex(0xfff5fa),
    nav_line: hex(0xfa96c8),
    text: hex(0xd6c6d0),
    strong: hex(0xfdf3f8),
    weak: hex(0xad98a4),
    link: hex(0xc9b8f5),
    accent: hex(0xfa96c8),
    on_accent: hex(0x32202a),
    good: hex(0x9be0b4),
    bad: hex(0xff7d92),
};

/// The same colours with her white outfit as the page and her dark hair as the bar.
static HINANO_LIGHT: Colors = Colors {
    background: hex(0xf6edf4),
    panel: hex(0xfffbfd),
    raised: hex(0xf5d9e8),
    nav: hex(0x3a2b32),
    nav_text: hex(0xd3bfca),
    nav_active: hex(0xfff5fa),
    nav_line: hex(0xfa96c8),
    text: hex(0x644d59),
    strong: hex(0x32242b),
    weak: hex(0x7a616d),
    link: hex(0xb02a72),
    accent: hex(0xfa96c8),
    on_accent: hex(0x32202a),
    good: hex(0x27764a),
    bad: hex(0xc22744),
};

static MOCHA: Colors = Colors {
    background: hex(0x181825),
    panel: hex(0x1e1e2e),
    raised: hex(0x313244),
    nav: hex(0x11111b),
    nav_text: hex(0xa6adc8),
    nav_active: hex(0xcdd6f4),
    nav_line: hex(0xcba6f7),
    text: hex(0xbac2de),
    strong: hex(0xcdd6f4),
    weak: hex(0x9399b2),
    link: hex(0x89b4fa),
    accent: hex(0xcba6f7),
    on_accent: hex(0x11111b),
    good: hex(0xa6e3a1),
    bad: hex(0xf38ba8),
};

static LATTE: Colors = Colors {
    background: hex(0xe6e9ef),
    panel: hex(0xeff1f5),
    raised: hex(0xccd0da),
    nav: hex(0xdce0e8),
    nav_text: hex(0x5c5f77),
    nav_active: hex(0x4c4f69),
    nav_line: hex(0x8839ef),
    text: hex(0x4c4f69),
    strong: hex(0x35374b),
    weak: hex(0x5c5f77),
    link: hex(0x1b5ad6),
    accent: hex(0x8839ef),
    on_accent: hex(0xffffff),
    good: hex(0x2b701c),
    bad: hex(0xc20d36),
};

static DRACULA: Colors = Colors {
    background: hex(0x21222c),
    panel: hex(0x282a36),
    raised: hex(0x44475a),
    nav: hex(0x191a21),
    nav_text: hex(0xbfc3d9),
    nav_active: hex(0xf8f8f2),
    nav_line: hex(0xff79c6),
    text: hex(0xd8dae6),
    strong: hex(0xf8f8f2),
    weak: hex(0x99a2c4),
    link: hex(0x8be9fd),
    accent: hex(0xbd93f9),
    on_accent: hex(0x21222c),
    good: hex(0x50fa7b),
    bad: hex(0xff7070),
};

static TOKYO_NIGHT: Colors = Colors {
    background: hex(0x16161e),
    panel: hex(0x1a1b26),
    raised: hex(0x292e42),
    nav: hex(0x1f2335),
    nav_text: hex(0xa9b1d6),
    nav_active: hex(0xc0caf5),
    nav_line: hex(0xbb9af7),
    text: hex(0xa9b1d6),
    strong: hex(0xc0caf5),
    weak: hex(0x828bb8),
    link: hex(0x7dcfff),
    accent: hex(0x7aa2f7),
    on_accent: hex(0x16161e),
    good: hex(0x9ece6a),
    bad: hex(0xf7768e),
};

static NORD: Colors = Colors {
    background: hex(0x2e3440),
    panel: hex(0x3b4252),
    raised: hex(0x4c566a),
    nav: hex(0x272c36),
    nav_text: hex(0xd8dee9),
    nav_active: hex(0xeceff4),
    nav_line: hex(0x88c0d0),
    text: hex(0xd8dee9),
    strong: hex(0xeceff4),
    weak: hex(0xb4bed0),
    link: hex(0x8fbcbb),
    accent: hex(0x88c0d0),
    on_accent: hex(0x2e3440),
    good: hex(0xa3be8c),
    bad: hex(0xe8a0a7),
};

static GRUVBOX: Colors = Colors {
    background: hex(0x1d2021),
    panel: hex(0x282828),
    raised: hex(0x3c3836),
    nav: hex(0x32302f),
    nav_text: hex(0xd5c4a1),
    nav_active: hex(0xfbf1c7),
    nav_line: hex(0xfe8019),
    text: hex(0xd5c4a1),
    strong: hex(0xfbf1c7),
    weak: hex(0xa89984),
    link: hex(0x83a598),
    accent: hex(0xfabd2f),
    on_accent: hex(0x1d2021),
    good: hex(0xb8bb26),
    bad: hex(0xff6b58),
};

static ROSE_PINE: Colors = Colors {
    background: hex(0x191724),
    panel: hex(0x1f1d2e),
    raised: hex(0x312e47),
    nav: hex(0x26233a),
    nav_text: hex(0xb5b1cf),
    nav_active: hex(0xe0def4),
    nav_line: hex(0xebbcba),
    text: hex(0xc6c3dc),
    strong: hex(0xe0def4),
    weak: hex(0x908caa),
    link: hex(0xc4a7e7),
    accent: hex(0xebbcba),
    on_accent: hex(0x191724),
    good: hex(0x9ccfd8),
    bad: hex(0xeb6f92),
};

static ONE_DARK: Colors = Colors {
    background: hex(0x21252b),
    panel: hex(0x282c34),
    raised: hex(0x3a404b),
    nav: hex(0x1b1e23),
    nav_text: hex(0xabb2bf),
    nav_active: hex(0xe6e8ec),
    nav_line: hex(0x61afef),
    text: hex(0xb9c0cc),
    strong: hex(0xe6e8ec),
    weak: hex(0x9299a6),
    link: hex(0x56b6c2),
    accent: hex(0x61afef),
    on_accent: hex(0x1b1e23),
    good: hex(0x98c379),
    bad: hex(0xee7c85),
};

static MONOKAI: Colors = Colors {
    background: hex(0x1e1f1c),
    panel: hex(0x272822),
    raised: hex(0x3e3d32),
    nav: hex(0x171814),
    nav_text: hex(0xcfcfc2),
    nav_active: hex(0xf8f8f2),
    nav_line: hex(0xf92672),
    text: hex(0xd6d6ca),
    strong: hex(0xf8f8f2),
    weak: hex(0xa59f85),
    link: hex(0x66d9ef),
    accent: hex(0xa6e22e),
    on_accent: hex(0x1e1f1c),
    good: hex(0xa6e22e),
    bad: hex(0xff6090),
};

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let [r, g, b, _] = eframe::egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn every_theme_is_readable() {
        let mut hard = Vec::new();
        for (i, p) in PALETTES.iter().enumerate() {
            assert!(PALETTES[..i].iter().all(|q| q.id != p.id && q.name != p.name), "{} is there twice", p.id);
            for c in std::iter::once(p.colors).chain(p.light) {
                let under_pointer = c.accent.lerp_to_gamma(c.link, 0.35);
                for (what, text, on) in [
                    ("text on background", c.text, c.background),
                    ("text on panel", c.text, c.panel),
                    ("text on button", c.text, c.raised),
                    ("strong on background", c.strong, c.background),
                    ("strong on panel", c.strong, c.panel),
                    ("button", c.strong, crate::theme::clear_fill(c)),
                    ("strong on button", c.strong, c.raised),
                    ("weak on background", c.weak, c.background),
                    ("weak on panel", c.weak, c.panel),
                    ("link on background", c.link, c.background),
                    ("link on panel", c.link, c.panel),
                    ("good on panel", c.good, c.panel),
                    ("bad on panel", c.bad, c.panel),
                    ("bad on button", c.bad, c.raised),
                    ("accent", c.on_accent, c.accent),
                    ("accent under the pointer", c.on_accent, under_pointer),
                    ("nav", c.nav_text, c.nav),
                    ("active nav", c.nav_active, c.nav),
                ] {
                    // Error messages are on `raised`, but short and rare; the pointer is only there for a moment.
                    let least = match what {
                        "bad on button" => 3.0,
                        "accent under the pointer" => 3.5,
                        "strong on background" | "strong on panel" => 7.0,
                        "button" => 5.5,
                        _ => 4.5,
                    };
                    let found = contrast(text, on);
                    if found < least {
                        hard.push(format!("{}: {what} {found:.2}", p.id));
                    }
                }
            }
        }
        assert!(hard.is_empty(), "{hard:#?}");
        assert_eq!(find("no such theme").id, "auto");
    }
}
