//! Colores de tema que cada app deja elegir en sus ajustes: el acento (cifras, anillo,
//! chips) y la pátina de los botones. Cada app guarda la clave en su tabla `settings`
//! (`theme`) y tiene su color por defecto (kcal `rust`, forge `cobalt`).

use crate::patina::Palette;

pub struct AccentTheme {
    /// Clave estable que se guarda en la base de datos.
    pub key: &'static str,
    pub name: &'static str,
    pub accent: [u8; 3],
    pub palette: Palette,
}

pub const SETTING_KEY: &str = "theme";

/// De cálido a frío.
pub const THEMES: &[AccentTheme] = &[
    // El de oxide::kcal.
    AccentTheme { key: "rust", name: "ÓXIDO", accent: [0xE8, 0x5D, 0x64], palette: Palette::RUST },
    AccentTheme {
        key: "copper",
        name: "COBRE",
        accent: [0xE8, 0x8A, 0x4F],
        palette: Palette { dark: [56.0, 26.0, 10.0], mid: [120.0, 58.0, 22.0], light: [182.0, 102.0, 50.0] },
    },
    AccentTheme {
        key: "brass",
        name: "LATÓN",
        accent: [0xE0, 0xB4, 0x4F],
        palette: Palette { dark: [52.0, 38.0, 10.0], mid: [112.0, 82.0, 24.0], light: [172.0, 134.0, 60.0] },
    },
    AccentTheme {
        key: "verdigris",
        name: "VERDÍN",
        accent: [0x5F, 0xC7, 0xA0],
        palette: Palette { dark: [10.0, 40.0, 32.0], mid: [24.0, 88.0, 70.0], light: [70.0, 150.0, 120.0] },
    },
    // El de oxide::forge.
    AccentTheme { key: "cobalt", name: "COBALTO", accent: [0x6F, 0xA3, 0xE8], palette: Palette::COBALT },
    AccentTheme {
        key: "amethyst",
        name: "AMATISTA",
        accent: [0xAE, 0x8F, 0xEC],
        palette: Palette { dark: [30.0, 20.0, 52.0], mid: [66.0, 44.0, 112.0], light: [122.0, 94.0, 172.0] },
    },
];

/// Índice del tema guardado; el de `default` si no hay ninguno o no se reconoce.
pub fn index_of(key: Option<&str>, default: &str) -> usize {
    let find = |k: &str| THEMES.iter().position(|t| t.key == k);
    key.and_then(find).or_else(|| find(default)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn luminance([r, g, b]: [u8; 3]) -> f64 {
        let ch = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
    }

    fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn keys_unique_and_lookup() {
        let keys: HashSet<_> = THEMES.iter().map(|t| t.key).collect();
        assert_eq!(keys.len(), THEMES.len());
        assert_eq!(THEMES[index_of(Some("brass"), "rust")].key, "brass");
        assert_eq!(THEMES[index_of(Some("nada"), "cobalt")].key, "cobalt");
        assert_eq!(THEMES[index_of(None, "rust")].key, "rust");
    }

    #[test]
    fn accents_readable() {
        // Texto en acento sobre el chip (#1F1F1F) y texto negro sobre el acento: ≥ 4,5:1.
        for t in THEMES {
            assert!(contrast(t.accent, [0x1F; 3]) >= 4.5, "{} sobre chip", t.key);
            assert!(contrast(t.accent, [0; 3]) >= 4.5, "negro sobre {}", t.key);
        }
    }
}
