//! USRBG (Vencord `src/plugins/usrbg`, GPL-3.0-or-later): the list of USRBG banners (`usrbg.is-hardly.online/users`)
//! is fetched once while the plugin is on. A person on it gets that banner in profiles (`getPreviewBanner`), unless
//! they have a banner of their own and `nitroFirst` is the Nitro banner; with `voiceBackground` their voice tile
//! (without a camera or stream) shows it as its background, covering it, in place of the tile's colour. The plugin
//! card has "Get your own USRBG banner". Not part of the pinned client.

use super::super::Root;
use crate::plugins::State;
use dc_state::Id;
use serde_json::Value;
use std::cell::{Cell, RefCell};

const ID: &str = "USRBG";
const API_URL: &str = "https://usrbg.is-hardly.online/users";
pub(in crate::ui) const KEY: &str = "plugin-usrbg";
const GUIDE: &str = "https://github.com/AutumnVN/usrbg#how-to-request-your-own-usrbg-banner";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Settings {
    nitro_first: bool,
    voice_background: bool,
}

fn settings_of(state: &State) -> Option<Settings> {
    if !state.is_on(ID) {
        return None;
    }
    let key = |name: &str| state.value(ID, name);
    let flag = |name: &str| state.value(ID, name) == Value::Bool(true);
    Some(Settings {
        nitro_first: key("nitroFirst") != Value::Bool(false),
        voice_background: flag("voiceBackground"),
    })
}

fn current() -> Option<Settings> {
    if crate::plugins::bypassed() {
        return None;
    }
    crate::plugins::with(settings_of)
}

/// Entries per etag index block (1 offset per 64 users instead of 1 per user).
const ETAG_BLOCK: usize = 64;
const TAG_MASK: u8 = 0b1100_0000;
const LEN_MASK: u8 = 0b0011_1111;
const TAG_RAW: u8 = 0b0000_0000;
const TAG_HEX_LOWER: u8 = 0b0100_0000;
const TAG_HEX_UPPER: u8 = 0b1000_0000;
const TAG_RAW_LONG: u8 = 0b1100_0000;

fn hex_nibble_lower(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn hex_nibble_upper(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn encode_etag(out: &mut Vec<u8>, etag: &str) {
    let bytes = etag.as_bytes();
    if !bytes.is_empty() && bytes.len() <= LEN_MASK as usize {
        if bytes.iter().all(|&b| hex_nibble_lower(b).is_some()) {
            out.push(TAG_HEX_LOWER | (bytes.len() as u8));
            for pair in bytes.chunks(2) {
                let hi = hex_nibble_lower(pair[0]).unwrap_or(0);
                let lo = pair.get(1).and_then(|&b| hex_nibble_lower(b)).unwrap_or(0);
                out.push((hi << 4) | lo);
            }
            return;
        }
        if bytes.iter().all(|&b| hex_nibble_upper(b).is_some()) {
            out.push(TAG_HEX_UPPER | (bytes.len() as u8));
            for pair in bytes.chunks(2) {
                let hi = hex_nibble_upper(pair[0]).unwrap_or(0);
                let lo = pair.get(1).and_then(|&b| hex_nibble_upper(b)).unwrap_or(0);
                out.push((hi << 4) | lo);
            }
            return;
        }
    }
    if bytes.len() <= LEN_MASK as usize {
        out.push(TAG_RAW | (bytes.len() as u8));
        out.extend_from_slice(bytes);
    } else {
        out.push(TAG_RAW_LONG);
        let mut len = bytes.len();
        loop {
            let mut b = (len & 0x7f) as u8;
            len >>= 7;
            if len != 0 {
                b |= 0x80;
            }
            out.push(b);
            if len == 0 {
                break;
            }
        }
        out.extend_from_slice(bytes);
    }
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Option<usize> {
    let mut value = 0usize;
    let mut shift = 0u32;
    loop {
        let byte = *buf.get(*pos)?;
        *pos += 1;
        value |= ((byte & 0x7f) as usize) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift >= usize::BITS {
            return None;
        }
    }
}

fn skip_etag(buf: &[u8], pos: &mut usize) -> Option<()> {
    let header = *buf.get(*pos)?;
    *pos += 1;
    let payload = match header & TAG_MASK {
        TAG_RAW => (header & LEN_MASK) as usize,
        TAG_HEX_LOWER | TAG_HEX_UPPER => ((header & LEN_MASK) as usize).div_ceil(2),
        TAG_RAW_LONG => read_varint(buf, pos)?,
        _ => return None,
    };
    *pos = pos.checked_add(payload)?;
    Some(())
}

fn decode_etag(buf: &[u8], mut pos: usize) -> Option<String> {
    const LOWER: &[u8; 16] = b"0123456789abcdef";
    const UPPER: &[u8; 16] = b"0123456789ABCDEF";
    let header = *buf.get(pos)?;
    pos += 1;
    match header & TAG_MASK {
        TAG_RAW => {
            let len = (header & LEN_MASK) as usize;
            let slice = buf.get(pos..pos + len)?;
            std::str::from_utf8(slice).ok().map(str::to_owned)
        }
        TAG_RAW_LONG => {
            let len = read_varint(buf, &mut pos)?;
            let slice = buf.get(pos..pos + len)?;
            std::str::from_utf8(slice).ok().map(str::to_owned)
        }
        tag @ (TAG_HEX_LOWER | TAG_HEX_UPPER) => {
            let len = (header & LEN_MASK) as usize;
            let bytes = buf.get(pos..pos + len.div_ceil(2))?;
            let table = if tag == TAG_HEX_LOWER { LOWER } else { UPPER };
            let mut out = String::with_capacity(len);
            for i in 0..len {
                let b = bytes[i / 2];
                let nibble = if i % 2 == 0 { b >> 4 } else { b & 0x0f };
                out.push(table[nibble as usize] as char);
            }
            Some(out)
        }
        _ => None,
    }
}

/// `UsrbgApiReturn`. The list names every user with a banner (about a hundred thousand), so it is kept packed: the
/// ids sorted, and etags nibble-packed in 64-entry blocks without a per-user offset table.
#[derive(Clone, Debug, Default, PartialEq)]
struct Data {
    endpoint: String,
    bucket: String,
    prefix: String,
    users: Box<[Id]>,
    /// Start offset in `etags` for every `ETAG_BLOCK`-th entry in `users`.
    block_offsets: Box<[u32]>,
    etags: Box<[u8]>,
}

impl Data {
    fn etag(&self, user: Id) -> Option<String> {
        let index = self.users.binary_search(&user).ok()?;
        let mut pos = *self.block_offsets.get(index / ETAG_BLOCK)? as usize;
        for _ in 0..(index % ETAG_BLOCK) {
            skip_etag(&self.etags, &mut pos)?;
        }
        decode_etag(&self.etags, pos)
    }
}

thread_local! {
    static DATA: RefCell<Option<Data>> = const { RefCell::new(None) };
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

fn parse(body: &Value) -> Option<Data> {
    let mut pairs: Vec<(Id, &str)> = body["users"]
        .as_object()?
        .iter()
        .filter_map(|(id, etag)| Some((id.parse().ok()?, etag.as_str()?)))
        .collect();
    pairs.sort_unstable_by_key(|(id, _)| *id);
    pairs.dedup_by_key(|(id, _)| *id);
    let mut users = Vec::with_capacity(pairs.len());
    let mut block_offsets = Vec::with_capacity(pairs.len().div_ceil(ETAG_BLOCK));
    let mut etags = Vec::with_capacity(pairs.len() * 14);
    for (idx, (id, etag)) in pairs.into_iter().enumerate() {
        if idx % ETAG_BLOCK == 0 {
            block_offsets.push(u32::try_from(etags.len()).ok()?);
        }
        encode_etag(&mut etags, etag);
        users.push(id);
    }
    Some(Data {
        endpoint: body["endpoint"].as_str()?.to_owned(),
        bucket: body["bucket"].as_str()?.to_owned(),
        prefix: body["prefix"].as_str()?.to_owned(),
        users: users.into_boxed_slice(),
        block_offsets: block_offsets.into_boxed_slice(),
        etags: etags.into_boxed_slice(),
    })
}

/// `getImageUrl`.
fn image_url(data: &Data, user: Id) -> Option<String> {
    let etag = data.etag(user)?;
    Some(format!(
        "{}/{}/{}{user}?{etag}",
        data.endpoint, data.bucket, data.prefix
    ))
}

/// `patchBannerUrl`: the USRBG banner to show instead, if any (`has_banner`: the profile's own banner).
pub(in crate::ui) fn usrbg_banner(user: Id, has_banner: bool) -> Option<String> {
    let settings = current()?;
    if has_banner && settings.nitro_first {
        return None;
    }
    DATA.with(|data| {
        data.borrow()
            .as_ref()
            .and_then(|data| image_url(data, user))
    })
}

/// `getVoiceBackgroundStyles`: the banner behind a voice tile, with `voiceBackground`.
pub(in crate::ui) fn usrbg_voice_background(user: Id) -> Option<String> {
    current().filter(|settings| settings.voice_background)?;
    DATA.with(|data| {
        data.borrow()
            .as_ref()
            .and_then(|data| image_url(data, user))
    })
}

impl Root {
    /// `start`: the list is fetched the first time the plugin is seen on.
    pub(in crate::ui) fn usrbg_prepare(&mut self) {
        if ASKED.with(Cell::get) || current().is_none() {
            return;
        }
        ASKED.with(|asked| asked.set(true));
        let _ = self.requests.send(crate::net::Request::FetchPublicJson {
            key: KEY.to_owned(),
            url: API_URL.to_owned(),
        });
    }

    /// The list arrived (`res.ok`): banners of the profiles already open are asked for. True when the key was ours.
    pub(in crate::ui) fn usrbg_fetched(
        &mut self,
        key: &str,
        body: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if key != KEY {
            return false;
        }
        if let Some(data) = parse(body) {
            DATA.with(|cell| *cell.borrow_mut() = Some(data));
            let users: Vec<Id> = self
                .fetched
                .keys()
                .filter_map(|key| key.strip_prefix("profile:")?.parse().ok())
                .collect();
            for user in users {
                if let Some(body) = self.fetched.get(&format!("profile:{user}")).cloned()
                    && let Some((key, url)) =
                        super::super::profile_art::banner_source(user, self.guild, &body)
                {
                    self.request_image(key, url);
                }
            }
            cx.notify();
        }
        true
    }

    /// The plugin card's `settingsAboutComponent`: the link button to USRBG's guide.
    pub(in crate::ui) fn usrbg_settings(&self, cx: &mut gpui::Context<Self>) -> gpui::AnyElement {
        use super::super::{color, icon};
        use gpui::{
            InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
            div, px,
        };
        div()
            .id("usrbg-guide")
            .min_h(px(38.))
            .px(px(15.))
            .py(px(7.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .cursor_pointer()
            .border_1()
            .border_color(color("--control-secondary-border-default"))
            .bg(color("--control-secondary-background-default"))
            .text_color(color("--control-secondary-text-default"))
            .text_size(px(16.))
            .child("Get your own USRBG banner")
            .child(icon(
                "link_external_small",
                16.,
                "--control-secondary-text-default",
            ))
            .on_click(cx.listener(|_, _, _, cx| cx.open_url(GUIDE)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn banners_follow_the_list_and_nitro_first() {
        let data = parse(&json!({
            "endpoint": "https://e", "bucket": "b", "prefix": "p/",
            "users": {"9": "nine", "5": "tag", "7": ""}
        }))
        .unwrap();
        assert_eq!(image_url(&data, 5).as_deref(), Some("https://e/b/p/5?tag"));
        assert_eq!(image_url(&data, 9).as_deref(), Some("https://e/b/p/9?nine"));
        assert_eq!(image_url(&data, 7).as_deref(), Some("https://e/b/p/7?"));
        assert_eq!(image_url(&data, 6), None);
        let mut state = State::default();
        assert_eq!(settings_of(&state), None);
        state.set_enabled(ID, true);
        assert_eq!(
            settings_of(&state),
            Some(Settings {
                nitro_first: true,
                voice_background: true
            })
        );
    }

    #[test]
    fn packed_etags_roundtrip_hex_arbitrary_and_multi_block() {
        let mut users = serde_json::Map::new();
        let long_etag = "x".repeat(90);
        let cases: Vec<(Id, String)> = (0..150u64)
            .map(|i| {
                let etag = match i % 6 {
                    0 => format!("{i:032x}"),
                    1 => format!("{i:017x}"),
                    2 => format!("{i:016X}"),
                    3 => String::new(),
                    4 => format!("non-hex-{i}-ü"),
                    _ => long_etag.clone(),
                };
                (1000 + i * 3, etag)
            })
            .collect();
        for (id, etag) in &cases {
            users.insert(id.to_string(), Value::String(etag.clone()));
        }
        let data = parse(&json!({
            "endpoint": "https://e", "bucket": "b", "prefix": "p/",
            "users": users
        }))
        .unwrap();
        assert_eq!(data.block_offsets.len(), 3);
        for (id, etag) in &cases {
            assert_eq!(data.etag(*id).as_deref(), Some(etag.as_str()));
        }
        assert_eq!(data.etag(1001), None);
    }
}
