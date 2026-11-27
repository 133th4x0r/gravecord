//! FakeNitro (Vencord `src/plugins/fakeNitro/index.tsx`, GPL-3.0-or-later), its stream quality part
//! (`enableStreamQualityBypass`): `canStreamQuality` of module 722178 answers yes, so the account counts as having
//! `STREAM_MID_QUALITY` and `STREAM_HIGH_QUALITY` and every row of the Go Live quality table (module 753070) is open,
//! and the rows' `guildPremiumTier` stops mattering, as the original's patch that removes it from the table. The
//! encoder then runs the pair as the pinned client does for a Nitro account (1440p 60 or Source at 9 Mb/s). The emoji
//! and sticker parts are not built.

use crate::plugins::State;

const ID: &str = "FakeNitro";

/// `canStreamQuality` answers yes while the plugin and its stream setting are on.
pub(in crate::ui) fn fake_nitro_stream_quality() -> bool {
    !crate::plugins::bypassed() && crate::plugins::with(stream_quality_in)
}

fn stream_quality_in(state: &State) -> bool {
    state.is_on(ID) && state.value(ID, "enableStreamQualityBypass").as_bool() == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn the_stream_bypass_needs_the_plugin_and_its_setting() {
        let mut state = State::default();
        assert!(!stream_quality_in(&state));
        state.set_enabled(ID, true);
        // The original's default is on.
        assert!(stream_quality_in(&state));
        state.set_value(ID, "enableStreamQualityBypass", &Value::Bool(false));
        assert!(!stream_quality_in(&state));
        state.set_value(ID, "enableStreamQualityBypass", &Value::Bool(true));
        state.set_enabled(ID, false);
        assert!(!stream_quality_in(&state));
    }
}
