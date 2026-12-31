#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    En,
    Zh,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::Zh => "zh",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "en" => Some(Language::En),
            "zh" | "zh-cn" | "zh_cn" => Some(Language::Zh),
            _ => None,
        }
    }
}

/// Pick the English or Chinese text for the active language.
pub fn tr(language: Language, en: &'static str, zh: &'static str) -> &'static str {
    match language {
        Language::En => en,
        Language::Zh => zh,
    }
}

pub const SQL_PLACEHOLDER_EN: &str = "-- Write SQL here, then press Ctrl+Enter to run";
pub const SQL_PLACEHOLDER_ZH: &str = "-- 在此编写 SQL，然后按 Ctrl+Enter 运行";
