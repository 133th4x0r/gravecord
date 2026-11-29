//! Questify (Equicord `src/equicordplugins/questify`, GPL-3.0-or-later):
//! pure decision helpers for hiding Quest surfaces, sorting/filtering, and auto-completion.

pub(crate) const ID: &str = "Questify";

/// Profile badge ids hidden by `disableOrbsAndQuestsBadges`.
pub(crate) const QUEST_PROFILE_BADGE_IDS: &[&str] = &["quest_completed", "orb_profile_badge"];

/// Slice 1 hide and declutter switches from Questify's `settings/store.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HideSettings {
    pub disable_quests_everything: bool,
    pub disable_relocation_notices: bool,
    pub disable_sponsored_banner: bool,
    pub disable_account_panel_promo: bool,
    pub disable_account_panel_quest_progress: bool,
    pub disable_orbs_and_quests_badges: bool,
}

impl Default for HideSettings {
    fn default() -> Self {
        Self {
            disable_quests_everything: false,
            disable_relocation_notices: true,
            disable_sponsored_banner: false,
            disable_account_panel_promo: true,
            disable_account_panel_quest_progress: false,
            disable_orbs_and_quests_badges: false,
        }
    }
}

impl HideSettings {
    /// Hides the Quests row in the Home (DMs) sidebar when everything is disabled.
    pub(crate) fn hides_home_quests_tab(self) -> bool {
        self.disable_quests_everything
    }

    /// Hides the Quests row in the Discover sidebar.
    pub(crate) fn hides_discovery_quests_tab(self) -> bool {
        self.disable_quests_everything || self.disable_relocation_notices
    }

    /// Hides the sponsored hero banner at the top of the Quests page.
    pub(crate) fn hides_sponsored_banner(self) -> bool {
        self.disable_quests_everything || self.disable_sponsored_banner
    }

    /// Blocks fetching Quest data from Discord when all Quest functionality is disabled.
    pub(crate) fn blocks_quest_fetch(self) -> bool {
        self.disable_quests_everything
    }

    /// Hides Quest & Orbs profile badges (`quest_completed`, `orb_profile_badge`).
    pub(crate) fn hides_profile_badge(self, badge_id: &str) -> bool {
        !self.disable_quests_everything
            && self.disable_orbs_and_quests_badges
            && QUEST_PROFILE_BADGE_IDS.contains(&badge_id)
    }

    /// Whether a quest card/bar may be shown above the account panel.
    /// `is_progress` is true for enrolled, active, or completed quests; false for unenrolled promos.
    pub(crate) fn allows_account_panel_quest(self, is_progress: bool) -> bool {
        if self.disable_quests_everything {
            return false;
        }
        if is_progress {
            !self.disable_account_panel_quest_progress
        } else {
            !self.disable_account_panel_promo
        }
    }

    /// Whether the entire account-panel Quest Bar is suppressed regardless of quest state.
    pub(crate) fn hides_entire_quest_bar(self) -> bool {
        self.disable_quests_everything
            || (self.disable_account_panel_promo && self.disable_account_panel_quest_progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_original_plugin() {
        let hide = HideSettings::default();
        assert!(!hide.hides_home_quests_tab());
        assert!(hide.hides_discovery_quests_tab());
        assert!(!hide.hides_sponsored_banner());
        assert!(!hide.blocks_quest_fetch());
        assert!(!hide.hides_profile_badge("quest_completed"));
        assert!(!hide.hides_profile_badge("orb_profile_badge"));
        assert!(!hide.allows_account_panel_quest(false));
        assert!(hide.allows_account_panel_quest(true));
        assert!(!hide.hides_entire_quest_bar());
    }

    #[test]
    fn disable_quests_everything_hides_all_quest_surfaces() {
        let hide = HideSettings {
            disable_quests_everything: true,
            ..HideSettings::default()
        };
        assert!(hide.hides_home_quests_tab());
        assert!(hide.hides_discovery_quests_tab());
        assert!(hide.hides_sponsored_banner());
        assert!(hide.blocks_quest_fetch());
        assert!(hide.hides_entire_quest_bar());
        assert!(!hide.allows_account_panel_quest(false));
        assert!(!hide.allows_account_panel_quest(true));
        // Matches upstream predicate: badges patch only runs when !disableQuestsEverything.
        assert!(!hide.hides_profile_badge("quest_completed"));
    }

    #[test]
    fn badges_switch_filters_only_quest_and_orb_badges() {
        let hide = HideSettings {
            disable_orbs_and_quests_badges: true,
            ..HideSettings::default()
        };
        assert!(hide.hides_profile_badge("quest_completed"));
        assert!(hide.hides_profile_badge("orb_profile_badge"));
        assert!(!hide.hides_profile_badge("premium"));
        assert!(!hide.hides_profile_badge("hypesquad_house_1"));
    }

    #[test]
    fn account_panel_switches_control_promo_and_progress_independently() {
        let promo_only = HideSettings {
            disable_account_panel_promo: false,
            disable_account_panel_quest_progress: true,
            ..HideSettings::default()
        };
        assert!(promo_only.allows_account_panel_quest(false));
        assert!(!promo_only.allows_account_panel_quest(true));
        assert!(!promo_only.hides_entire_quest_bar());

        let both = HideSettings {
            disable_account_panel_promo: true,
            disable_account_panel_quest_progress: true,
            ..HideSettings::default()
        };
        assert!(!both.allows_account_panel_quest(false));
        assert!(!both.allows_account_panel_quest(true));
        assert!(both.hides_entire_quest_bar());
    }
}
