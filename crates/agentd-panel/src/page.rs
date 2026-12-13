use axum::response::Html;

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
        assert!(PAGE.contains("/api/chat"), "the page cannot talk to the server");
    }

    #[test]
    fn the_page_never_hardcodes_a_skill() {
        for skill in ["sit_toggle", "standup", "kick_left", "roulade", "sidekick"] {
            assert!(!PAGE.contains(skill), "the page hardcodes the skill `{skill}`; ask /api/skills instead");
        }
        assert!(PAGE.contains("/api/skills"), "the page never asks for skills");
    }
}
