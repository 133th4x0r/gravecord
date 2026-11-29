//! Questify UI hooks (Equicord `src/equicordplugins/questify`, GPL-3.0-or-later).

use crate::plugins::questify::{HideSettings, ID};
use crate::plugins::State;
use serde_json::Value;

pub(in crate::ui) fn read_hide_in(state: &State) -> Option<HideSettings> {
    if crate::plugins::bypassed() || !state.is_on(ID) {
        return None;
    }
    Some(HideSettings {
        disable_quests_everything: state.value(ID, "disableQuestsEverything") == Value::Bool(true),
        disable_relocation_notices: state.value(ID, "disableRelocationNotices")
            == Value::Bool(true),
        disable_sponsored_banner: state.value(ID, "disableSponsoredBanner") == Value::Bool(true),
        disable_account_panel_promo: state.value(ID, "disableAccountPanelPromo")
            == Value::Bool(true),
        disable_account_panel_quest_progress: state.value(ID, "disableAccountPanelQuestProgress")
            == Value::Bool(true),
        disable_orbs_and_quests_badges: state.value(ID, "disableOrbsAndQuestsBadges")
            == Value::Bool(true),
    })
}

fn check_hide(pred: impl FnOnce(HideSettings) -> bool) -> bool {
    let active = crate::plugins::with(read_hide_in).is_some_and(pred);
    if active {
        crate::plugins::note(ID);
    }
    active
}

pub(in crate::ui) fn disables_everything() -> bool {
    check_hide(|s| s.disable_quests_everything)
}

pub(in crate::ui) fn hides_home_quests_tab() -> bool {
    check_hide(HideSettings::hides_home_quests_tab)
}

pub(in crate::ui) fn hides_discovery_quests_tab() -> bool {
    check_hide(HideSettings::hides_discovery_quests_tab)
}

pub(in crate::ui) fn hides_sponsored_banner() -> bool {
    check_hide(HideSettings::hides_sponsored_banner)
}

pub(in crate::ui) fn blocks_quest_fetch() -> bool {
    check_hide(HideSettings::blocks_quest_fetch)
}

pub(in crate::ui) fn hides_profile_badge(badge_id: &str) -> bool {
    check_hide(|s| s.hides_profile_badge(badge_id))
}

pub(in crate::ui) fn hides_entire_quest_bar() -> bool {
    check_hide(HideSettings::hides_entire_quest_bar)
}

pub(in crate::ui) fn allows_account_panel_quest(is_progress: bool) -> bool {
    let Some(settings) = crate::plugins::with(read_hide_in) else {
        return true;
    };
    let allowed = settings.allows_account_panel_quest(is_progress);
    if !allowed {
        crate::plugins::note(ID);
    }
    allowed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_state_returns_none_and_on_state_reads_defaults() {
        assert!(read_hide_in(&State::default()).is_none());
        let mut st = State::default();
        st.set_enabled(ID, true);
        let hide = read_hide_in(&st).expect("enabled");
        assert_eq!(hide, HideSettings::default());
        st.set_value(ID, "disableOrbsAndQuestsBadges", &Value::Bool(true));
        let updated = read_hide_in(&st).expect("enabled");
        assert!(updated.hides_profile_badge("quest_completed"));
        assert!(updated.hides_profile_badge("orb_profile_badge"));
    }
}
