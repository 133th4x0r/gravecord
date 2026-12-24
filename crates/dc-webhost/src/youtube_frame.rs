//! What runs inside the frame of a YouTube card's player ([`crate::WebHost::youtube_player`]).
//!
//! `controls=0` only turns YouTube's control bar off: a paused or hovered player still draws the title, the channel,
//! the share arrow, "More videos", the logo and a round button over the picture. The card has all of that itself, so
//! the frame leaves out everything but the picture, its captions and what belongs to an advertisement.

/// Runs in every frame of the page before the frame's own scripts, and does nothing outside of YouTube's.
///
/// The rule names what stays instead of what goes, as YouTube renames its overlays: from the body down to the video,
/// whatever stands beside the way to the video is not drawn. While an advertisement plays nothing is hidden at all.
/// The sheet is adopted, not added to the document, so that neither the page's policy nor its scripts take it away.
/// Where a part of the rule is not known, or the page has no video, the frame looks as YouTube made it. The player's
/// error text stays as well: a refusal it reports closes the player, and one it does not report is said there alone.
pub(crate) const SCRIPT: &str = r#"(function(){
if(window===window.top||!/(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname))return;
try{
const sheet=new CSSStyleSheet();
sheet.replaceSync('html:not(:has(.ad-showing)) :is(body:has(video),body :has(video))>:not(video,:has(video,.video-ads,[class*="ytp-ad"]),.video-ads,[class*="ytp-ad"],[class*="caption"],[class*="ytp-error"]){display:none!important}');
document.adoptedStyleSheets=[...document.adoptedStyleSheets,sheet];
}catch(_){}
})();"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_runs_in_youtubes_frame_alone() {
        let guard = SCRIPT.find("if(window===window.top||").expect("a guard");
        let sheet = SCRIPT.find("CSSStyleSheet").expect("the sheet");
        assert!(guard < sheet);
        assert!(SCRIPT.contains(r"/(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname))return;"));
    }

    #[test]
    fn the_picture_its_captions_and_advertisements_stay() {
        let rule = &SCRIPT[SCRIPT.find("html:not").expect("the rule")..];
        assert!(rule.starts_with("html:not(:has(.ad-showing)) "));
        let stay = &rule[rule.find(">:not(").expect("what stays")..rule.find('{').expect("its end")];
        for kept in [
            "video",
            ":has(video,.video-ads,[class*=\"ytp-ad\"])",
            ",.video-ads,[class*=\"ytp-ad\"],",
            "[class*=\"caption\"]",
            "[class*=\"ytp-error\"]",
        ] {
            assert!(stay.contains(kept), "{kept}");
        }
    }
}
