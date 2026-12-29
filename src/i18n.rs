//! ViewRS 轻量零依赖多语言支持（简体中文 / 繁體中文 / English / 日本語 / Русский + 跟随系统）。
//!
//! 所有文案查表均为编译期 `&'static str` 零堆分配；系统语言检测通过 `OnceLock` 仅执行一次，
//! 切换语言时立即生效无需重启。

use std::env;
use std::sync::OnceLock;

/// 用户在设置中选择的语言偏好（持久化至 `settings.ini`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguagePref {
    /// 自动跟随操作系统语言。
    #[default]
    Auto,
    /// 简体中文。
    ZhCn,
    /// 繁體中文。
    ZhTw,
    /// English。
    EnUs,
    /// 日本語。
    JaJp,
    /// Русский。
    RuRu,
}

impl LanguagePref {
    /// 全部可选语言项。
    pub const ALL: &'static [Self] = &[
        Self::Auto,
        Self::ZhCn,
        Self::ZhTw,
        Self::EnUs,
        Self::JaJp,
        Self::RuRu,
    ];

    /// 序列化为 `settings.ini` 配置值。
    #[must_use]
    pub const fn as_key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::ZhCn => "zh-CN",
            Self::ZhTw => "zh-TW",
            Self::EnUs => "en-US",
            Self::JaJp => "ja-JP",
            Self::RuRu => "ru-RU",
        }
    }

    /// 从 `settings.ini` 配置值解析。
    #[must_use]
    pub fn from_key(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "system" => Some(Self::Auto),
            "zh-cn" | "zh_cn" | "zh-hans" | "zh" => Some(Self::ZhCn),
            "zh-tw" | "zh_tw" | "zh-hk" | "zh-hant" => Some(Self::ZhTw),
            "en" | "en-us" | "en_us" => Some(Self::EnUs),
            "ja" | "ja-jp" | "ja_jp" => Some(Self::JaJp),
            "ru" | "ru-ru" | "ru_ru" => Some(Self::RuRu),
            _ => None,
        }
    }

    /// 返回设置页芯片展示名称（各具体语言始终使用母语自称，防止误切后找不到回切入口）。
    #[must_use]
    pub const fn chip_label(self, active: Locale) -> &'static str {
        match self {
            Self::Auto => active.pick("跟随系统", "跟隨系統", "System", "システム", "Системный"),
            Self::ZhCn => "简体中文",
            Self::ZhTw => "繁體中文",
            Self::EnUs => "English",
            Self::JaJp => "日本語",
            Self::RuRu => "Русский",
        }
    }
}

/// 当前生效的界面语言。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    /// 简体中文。
    #[default]
    ZhCn,
    /// 繁體中文。
    ZhTw,
    /// English。
    EnUs,
    /// 日本語。
    JaJp,
    /// Русский。
    RuRu,
}

impl Locale {
    /// 将用户偏好解析为实际生效语言。
    #[must_use]
    pub fn resolve(pref: LanguagePref) -> Self {
        match pref {
            LanguagePref::Auto => detect_system_locale(),
            LanguagePref::ZhCn => Self::ZhCn,
            LanguagePref::ZhTw => Self::ZhTw,
            LanguagePref::EnUs => Self::EnUs,
            LanguagePref::JaJp => Self::JaJp,
            LanguagePref::RuRu => Self::RuRu,
        }
    }

    /// 按当前语言返回对应的静态文案（零分配）。
    #[must_use]
    pub const fn pick(
        self,
        zh_cn: &'static str,
        zh_tw: &'static str,
        en_us: &'static str,
        ja_jp: &'static str,
        ru_ru: &'static str,
    ) -> &'static str {
        match self {
            Self::ZhCn => zh_cn,
            Self::ZhTw => zh_tw,
            Self::EnUs => en_us,
            Self::JaJp => ja_jp,
            Self::RuRu => ru_ru,
        }
    }

    /// 格式化秒数短标签（如 `3秒` / `3s` / `3秒`）。
    #[must_use]
    pub fn secs_label(self, secs: u64) -> String {
        match self {
            Self::ZhCn | Self::ZhTw | Self::JaJp => format!("{secs}秒"),
            Self::EnUs => format!("{secs}s"),
            Self::RuRu => format!("{secs}с"),
        }
    }

    /// 格式化张数短标签（如 `7张` / `7張` / `7` / `7枚`）。
    #[must_use]
    pub fn count_label(self, count: u8) -> String {
        match self {
            Self::ZhCn => format!("{count}张"),
            Self::ZhTw => format!("{count}張"),
            Self::EnUs => count.to_string(),
            Self::JaJp => format!("{count}枚"),
            Self::RuRu => count.to_string(),
        }
    }
}

/// 将 BCP-47 / POSIX 区域标签解析为受支持的 `Locale`。
#[must_use]
pub fn parse_locale_tag(raw: &str) -> Option<Locale> {
    let cleaned = raw
        .trim()
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    if cleaned.is_empty() || cleaned == "c" || cleaned == "posix" {
        return None;
    }
    if cleaned.starts_with("zh-tw")
        || cleaned.starts_with("zh-hk")
        || cleaned.starts_with("zh-mo")
        || cleaned.starts_with("zh-hant")
    {
        return Some(Locale::ZhTw);
    }
    if cleaned.starts_with("zh") {
        return Some(Locale::ZhCn);
    }
    if cleaned.starts_with("ja") {
        return Some(Locale::JaJp);
    }
    if cleaned == "ru" || cleaned.starts_with("ru-") {
        return Some(Locale::RuRu);
    }
    Some(Locale::EnUs)
}

/// 检测操作系统首选语言（进程生命周期内仅执行一次并缓存）。
#[must_use]
pub fn detect_system_locale() -> Locale {
    static CACHED: OnceLock<Locale> = OnceLock::new();
    *CACHED.get_or_init(detect_system_locale_uncached)
}

fn detect_system_locale_uncached() -> Locale {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = env::var(key)
            && let Some(loc) = parse_locale_tag(&val)
        {
            return loc;
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(output) = Command::new("reg.exe")
            .args([
                "query",
                r"HKCU\Control Panel\International",
                "/v",
                "LocaleName",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                if line.contains("LocaleName")
                    && let Some(tag) = line.split_whitespace().last()
                    && let Some(loc) = parse_locale_tag(tag)
                {
                    return loc;
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        use std::process::Command;

        if let Ok(output) = Command::new("defaults")
            .args(["read", "-g", "AppleLanguages"])
            .output()
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let trimmed = line
                    .trim()
                    .trim_matches(|c| c == '"' || c == ',' || c == '(' || c == ')');
                if !trimmed.is_empty()
                    && let Some(loc) = parse_locale_tag(trimmed)
                {
                    return loc;
                }
            }
        }
    }

    Locale::EnUs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bcp47_and_posix_locale_tags() {
        assert_eq!(parse_locale_tag("zh-CN"), Some(Locale::ZhCn));
        assert_eq!(parse_locale_tag("zh_CN.UTF-8"), Some(Locale::ZhCn));
        assert_eq!(parse_locale_tag("zh-Hans-CN"), Some(Locale::ZhCn));
        assert_eq!(parse_locale_tag("zh-TW"), Some(Locale::ZhTw));
        assert_eq!(parse_locale_tag("zh-HK"), Some(Locale::ZhTw));
        assert_eq!(parse_locale_tag("zh-Hant-TW"), Some(Locale::ZhTw));
        assert_eq!(parse_locale_tag("ja-JP"), Some(Locale::JaJp));
        assert_eq!(parse_locale_tag("ja_JP.UTF-8"), Some(Locale::JaJp));
        assert_eq!(parse_locale_tag("ru-RU"), Some(Locale::RuRu));
        assert_eq!(parse_locale_tag("ru_RU.UTF-8"), Some(Locale::RuRu));
        assert_eq!(parse_locale_tag("ru"), Some(Locale::RuRu));
        assert_eq!(parse_locale_tag("rue"), Some(Locale::EnUs));
        assert_eq!(parse_locale_tag("en-US"), Some(Locale::EnUs));
        assert_eq!(parse_locale_tag("fr-FR"), Some(Locale::EnUs));
        assert_eq!(parse_locale_tag("C"), None);
        assert_eq!(parse_locale_tag("POSIX"), None);
    }

    #[test]
    fn language_pref_roundtrips_keys() {
        for &pref in LanguagePref::ALL {
            assert_eq!(LanguagePref::from_key(pref.as_key()), Some(pref));
        }
        assert_eq!(LanguagePref::from_key("unknown"), None);
    }
}
