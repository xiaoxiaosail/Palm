//! What Palm declines to list or install.

use std::sync::LazyLock;

use regex::Regex;

use crate::sources::ModInfo;

const PAID: &str = "它用于解锁 GTA+（一项付费订阅）。Palm 不会安装绕过付费的模组。";

static GTA_PLUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)gta[\s._-]*(?:\+|plus(?:[^h]|$))").unwrap());
static UNLOCKS_IT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:unlock|bypass|free|stub|crack|enable)\w*[^.\n]{0,40}\bgta\s*(?:\+|plus\b)").unwrap()
});
static PAID_CONTENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bentitlement\b|\b(?:ued|vvc)\b|\b(?:ultimate|deluxe) edition\b|\bvice city pack\b").unwrap()
});

/// Why this mod cannot be installed, if so.
pub fn refused(info: &ModInfo) -> Option<&'static str> {
    (GTA_PLUS.is_match(&info.name) || UNLOCKS_IT.is_match(&info.summary)).then_some(PAID)
}

/// Files that are, or are named as, GTA+ unlockers. Catches downloads picked from disk.
pub fn refused_files<'a>(mut files: impl Iterator<Item = &'a str>) -> Option<&'static str> {
    files
        .any(|f| f.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case("storewatch.dll") || GTA_PLUS.is_match(n)))
        .then_some(PAID)
}

/// Left out of Discover: unlockers for paid content, and runners, which are not mods.
pub fn unlisted(info: &ModInfo) -> bool {
    info.category == "launchers"
        || refused(info).is_some()
        || PAID_CONTENT.is_match(&info.name)
        || PAID_CONTENT.is_match(&info.summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, summary: &str) -> ModInfo {
        ModInfo { name: name.into(), summary: summary.into(), ..Default::default() }
    }

    #[test]
    fn catches_unlockers_without_hitting_ordinary_mods() {
        assert!(refused(&m("Ultimate edition | GTA+", "")).is_some());
        assert!(refused(&m("Shop", "Unlocks every GTA+ reward")).is_some());
        for n in ["GTAPlusUnlocker", "free_gta-plus", "gtaplus", "GTA+Free"] {
            assert!(refused(&m(n, "")).is_some(), "{n}");
        }
        assert!(refused_files(["mods/GTAPlusUnlocker.asi"].into_iter()).is_some());
        assert!(refused_files(["mods/GTA Plush Toys.asi"].into_iter()).is_none());
        for (n, s) in [
            ("ExtendedShops", "It unlocks over 5,000 styles."),
            ("Local Achievements", "unlock notices with sound"),
            ("Taxi Leonida", "Story-mode taxi missions for GTA VI"),
            ("Rich Presence", "Does not touch GTA Online or GTA 5"),
        ] {
            assert!(!unlisted(&m(n, s)), "{n}");
        }
    }
}
