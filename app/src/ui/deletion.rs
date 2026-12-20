//! What leaves the screen with the channel, thread or DM it shows: SelectedChannelStore (module 309010 `V`) and
//! RTCConnectionStore (495867 `k`) on `CHANNEL_DELETE` and `THREAD_DELETE`.

use super::Root;
use dc_state::{DeletedChannel, Id};
use gpui::Context;

impl Root {
    /// Opens `channel` of `guild`, or Home with `channel` when `guild` is None, in place of the route in view (`bG` of
    /// module 976860, `history.replace`): Back does not return to the route left.
    pub(super) fn replace_route(&mut self, guild: Option<Id>, channel: Option<Id>) {
        let replaying = std::mem::replace(&mut self.history.replaying, true);
        match guild {
            Some(guild) => self.select(guild, channel),
            None => self.select_home(channel),
        }
        self.history.replaying = replaying;
    }

    /// Where the view goes from a channel or thread of `guild` it can no longer show (309010 `V`): a thread to its
    /// parent while the parent can be shown, anything else to the server's default channel (`x`, `getDefaultChannel`).
    pub(super) fn channel_in_place_of(&self, guild: Id, parent: Option<Id>) -> Option<Id> {
        let known = self.stores.guild(guild)?;
        parent
            .filter(|parent| self.can_select_guild_channel(known, *parent))
            .or_else(|| self.default_guild_channel(known))
    }

    /// The channels and threads a dispatch removed leave everything that showed them.
    pub(super) fn channels_deleted(&mut self, deleted: &[DeletedChannel], cx: &mut Context<Self>) {
        if deleted.is_empty() {
            return;
        }
        let gone = |channel: Id| deleted.iter().any(|deleted| deleted.id == channel);
        // RTCConnectionStore ends the call in it. GatewayConnectionStore (225123) only resets its own state: no voice
        // state is sent.
        if self.call.as_ref().is_some_and(|call| gone(call.channel)) {
            self.end_voice(false, cx);
        }
        // SelectedChannelStore: a thread in view gives way to its parent, a channel to the server's default channel
        // and a DM to Friends (`/channels/@me`).
        let open = self
            .channel
            .and_then(|open| deleted.iter().find(|deleted| deleted.id == open))
            .copied();
        if let Some(open) = open {
            match (self.guild, open.guild) {
                (Some(guild), Some(of)) if guild == of => {
                    let next = self.channel_in_place_of(guild, open.parent);
                    self.replace_route(Some(guild), next);
                }
                (None, None) if !self.message_requests_active() => self.replace_route(None, None),
                _ => {}
            }
        }
        cx.notify();
    }
}
