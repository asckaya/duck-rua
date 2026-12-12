//! The page itself: one string compiled into the binary.

use axum::response::Html;

/// The panel: one self-contained file built from `web/` by `bun run build`.
///
/// It is compiled in rather than served from disk so that a single binary is the whole robot
/// — no node, no `assets/` directory to lose during an upgrade. Rebuild with
/// `cd web && bun run build`; `cargo` never runs node.
const PAGE: &str = include_str!("../assets/index.html");

pub(crate) async fn page() -> Html<&'static str> {
    Html(PAGE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_a_page() {
        assert!(PAGE.contains("<!doctype html>"), "the panel is not HTML");
        assert!(
            PAGE.contains("/api/chat"),
            "the page cannot talk to the server"
        );
    }

    #[test]
    fn the_page_never_hardcodes_a_skill() {
        // Which skills exist is configuration. A page that spells one out grows a dead button
        // the first time a policy changes — that is how `sit_toggle` survived in the xiaozhi
        // config long after the skills were renamed.
        for skill in ["sit_toggle", "standup", "kick_left", "roulade", "sidekick"] {
            assert!(
                !PAGE.contains(skill),
                "the page hardcodes the skill `{skill}`; ask /api/skills instead"
            );
        }
        assert!(
            PAGE.contains("/api/skills"),
            "the page never asks for skills"
        );
    }
}
