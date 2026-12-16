use super::{GotoArgs, Output, Tools, args};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Place {
    frame: String,
    x: f64,
    y: f64,
    yaw: f64,
    saved_at: u64,
}
type Places = BTreeMap<String, Place>;
pub(crate) fn places_file() -> Result<PathBuf, String> {
    let root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .ok_or_else(|| "no home directory to keep places in".to_owned())?;
    Ok(root.join("agentd/places.json"))
}
fn load(path: &PathBuf) -> Result<Places, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|e| format!("{} is not valid places JSON: {e}", path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Places::new()),
        Err(error) => Err(format!("could not read {}: {error}", path.display())),
    }
}
fn save(path: &PathBuf, places: &Places) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(places).map_err(|e| format!("could not write places: {e}"))?;
    std::fs::write(path, text).map_err(|e| format!("could not write {}: {e}", path.display()))
}
fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|e| e.as_secs()).unwrap_or(0)
}
impl Tools {
    pub async fn place(&self, args: PlaceArgs) -> Output {
        let path = match self.places_path() {
            Ok(p) => p,
            Err(why) => return Output::fail(why),
        };
        let mut places = match load(&path) {
            Ok(places) => places,
            Err(why) => return Output::fail(why),
        };
        match args.action.as_str() {
            "list" => {
                if places.is_empty() {
                    return Output::ok("no places yet: `place remember` with a name".to_owned());
                }
                let now = now_s();
                Output::ok(
                    places
                        .iter()
                        .map(|(name, p)| {
                            format!(
                                "{name}  {}  x {:+.2} y {:+.2} yaw {:+.2}  {} s ago",
                                p.frame,
                                p.x,
                                p.y,
                                p.yaw,
                                now.saturating_sub(p.saved_at)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            }
            "remember" => {
                self.warm().await;
                let Some(name) = args.name.as_deref().filter(|n| !n.is_empty()) else {
                    return Output::fail("`place remember` needs a `name`");
                };
                let frame = args.frame.as_deref().unwrap_or("map");
                let here = match frame {
                    "map" => match self.duck.map() {
                        None => {
                            return Output::fail(
                                "this robot has no mapd, so a place cannot outlive the boot; use `frame: odom`",
                            );
                        }
                        Some(map) => match map.position(Duration::from_millis(600)).await {
                            Ok(p) => (p.x, p.y, p.yaw),
                            Err(why) => return Output::fail(why),
                        },
                    },
                    "odom" => match self.duck.state() {
                        Some(s) => (s.odom.position[0], s.odom.position[1], s.odom.yaw),
                        None => return Output::fail("no telemetry yet"),
                    },
                    other => return Output::fail(format!("no frame `{other}`. The two are: map, odom")),
                };
                places.insert(
                    name.to_owned(),
                    Place { frame: frame.to_owned(), x: here.0, y: here.1, yaw: here.2, saved_at: now_s() },
                );
                save(&path, &places).map_or_else(Output::fail, |_| {
                    Output::ok(format!(
                        "remembered `{name}` at {} x {:+.2} y {:+.2} yaw {:+.2}",
                        frame, here.0, here.1, here.2
                    ))
                })
            }
            "forget" => {
                let Some(name) = args.name.as_deref().filter(|n| !n.is_empty()) else {
                    return Output::fail("`place forget` needs a `name`");
                };
                if places.remove(name).is_none() {
                    return Output::fail(format!("no place `{name}`"));
                }
                save(&path, &places).map_or_else(Output::fail, |_| Output::ok(format!("forgot `{name}`")))
            }
            "goto" => {
                let Some(name) = args.name.as_deref().filter(|n| !n.is_empty()) else {
                    return Output::fail("`place goto` needs a `name`");
                };
                let Some(place) = places.get(name).cloned() else {
                    let known = if places.is_empty() {
                        "none are saved".to_owned()
                    } else {
                        places.keys().cloned().collect::<Vec<_>>().join(", ")
                    };
                    return Output::fail(format!("no place `{name}`. Saved: {known}"));
                };
                if place.frame == "map" && self.duck.map().is_none() {
                    return Output::fail(format!("`{name}` was saved in map frame, and this robot has no mapd"));
                }
                self.goto(GotoArgs {
                    x: place.x,
                    y: place.y,
                    yaw: Some(place.yaw),
                    frame: Some(place.frame),
                    timeout_s: None,
                })
                .await
            }
            other => Output::fail(format!("no place action `{other}`. Use remember, forget, list or goto")),
        }
    }
}
args! { default PlaceArgs {
        /// remember, forget, list or goto.
        action: String,
        /// Place name.
        name: Option<String>,
        /// map (default) or odom.
        frame: Option<String>,
    }
}
