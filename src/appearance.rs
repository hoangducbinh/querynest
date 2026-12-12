use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Appearance {
    pub background: String,
    pub surface: String,
    pub text: String,
    pub accent: String,
    pub ui_font: String,
    pub code_font: String,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            background: "#252526".into(),
            surface: "#1E1E1E".into(),
            text: "#D4D4D4".into(),
            accent: "#007ACC".into(),
            ui_font: ".SystemUIFont".into(),
            code_font: if cfg!(target_os = "macos") {
                ".SF NS Mono"
            } else if cfg!(target_os = "windows") {
                "Consolas"
            } else {
                "DejaVu Sans Mono"
            }
            .into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeChoice {
    LightPlus,
    GithubLight,
    SolarizedLight,
    Dracula,
    Monokai,
    CementGray,
    #[default]
    #[serde(other)]
    DarkPlus,
}

impl ThemeChoice {
    pub fn is_light(self) -> bool {
        matches!(
            self,
            Self::LightPlus | Self::GithubLight | Self::SolarizedLight
        )
    }

    pub fn appearance(self) -> Appearance {
        use ThemeChoice::*;
        let mut preset = Appearance::default();
        let colors = match self {
            DarkPlus => return preset,
            LightPlus => ["#F3F3F3", "#FFFFFF", "#202020", "#005FB8"],
            GithubLight => ["#F6F8FA", "#FFFFFF", "#24292F", "#0969DA"],
            SolarizedLight => ["#EEE8D5", "#FDF6E3", "#475B62", "#176B94"],
            Dracula => ["#21222C", "#282A36", "#F8F8F2", "#BD93F9"],
            Monokai => ["#20211C", "#272822", "#F8F8F2", "#A6E22E"],
            CementGray => ["#494A47", "#3B3C39", "#F0EFEB", "#B7C9D3"],
        };
        preset.background = colors[0].into();
        preset.surface = colors[1].into();
        preset.text = colors[2].into();
        preset.accent = colors[3].into();
        preset
    }

    pub const OPTIONS: [(Self, &'static str); 7] = [
        (Self::DarkPlus, "VS Code Dark+"),
        (Self::Dracula, "Dracula"),
        (Self::Monokai, "Monokai"),
        (Self::LightPlus, "VS Code Light+"),
        (Self::GithubLight, "GitHub Light"),
        (Self::SolarizedLight, "Solarized Light"),
        (Self::CementGray, "Cement Gray"),
    ];
}

impl Appearance {
    #[cfg(test)]
    pub fn validate(&self) -> Result<(), String> {
        let values = [
            (&self.background, "Background"),
            (&self.surface, "Editor / panel"),
            (&self.text, "Text"),
            (&self.accent, "Accent"),
        ];
        for (value, label) in values {
            if parse_color(value).is_none() {
                return Err(format!("{label}: enter a color as #RRGGBB."));
            }
        }
        let text = parse_color(&self.text).unwrap();
        if contrast(text, parse_color(&self.background).unwrap()) < 4.5
            || contrast(text, parse_color(&self.surface).unwrap()) < 4.5
        {
            return Err(
                "Text needs more contrast against the background and editor (at least 4.5:1)."
                    .into(),
            );
        }
        if self.ui_font.trim().is_empty() || self.code_font.trim().is_empty() {
            return Err("Choose a font for both the interface and editor.".into());
        }
        Ok(())
    }
}

pub fn parse_color(value: &str) -> Option<u32> {
    let hex = value.trim().strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|ch| ch.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

pub fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let start = ((a >> shift) & 255u32) as f32;
        let end = ((b >> shift) & 255u32) as f32;
        (start + (end - start) * amount.clamp(0.0, 1.0)).round() as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

pub fn contrast(a: u32, b: u32) -> f64 {
    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let value = ((color >> shift) & 255u32) as f64 / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        channel(16) * 0.2126 + channel(8) * 0.7152 + channel(0) * 0.0722
    }
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_presets_and_partial_saved_settings_are_valid() {
        for (choice, _) in ThemeChoice::OPTIONS {
            choice.appearance().validate().unwrap();
            let saved = serde_json::to_string(&choice).unwrap();
            assert_eq!(serde_json::from_str::<ThemeChoice>(&saved).unwrap(), choice);
        }
        let partial: Appearance = serde_json::from_str(r##"{"accent":"#96A8C4"}"##).unwrap();
        assert_eq!(partial.surface, Appearance::default().surface);
        partial.validate().unwrap();
        assert_eq!(
            serde_json::from_str::<Appearance>(&serde_json::to_string(&partial).unwrap()).unwrap(),
            partial
        );
    }
    #[test]
    fn invalid_colors_and_unreadable_text_are_rejected() {
        assert_eq!(parse_color(" #aBc123 "), Some(0xabc123));
        for color in ["fff", "#FFF", "#ZZZZZZ", "#11111100"] {
            assert!(parse_color(color).is_none());
        }
        let mut appearance = Appearance::default();
        appearance.text = appearance.surface.clone();
        assert!(appearance.validate().is_err());
        assert_eq!(mix(0, 0xffffff, 0.0), 0);
        assert_eq!(mix(0, 0xffffff, 1.0), 0xffffff);
        assert_eq!(contrast(0, 0xffffff), 21.0);
    }
}
