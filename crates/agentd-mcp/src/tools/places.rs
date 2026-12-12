//! Named places: a pose with a word attached, kept between sessions.
//!
//! A map-frame point outlives a reboot; an odom point does not. A place therefore records the
//! frame it was saved in and is refused when that frame is not available now — a "kitchen" that
//! silently resolves to wherever the robot booted is worse than one that says it is gone.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{GotoArgs, Output, Tools};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Place {
    frame: String,
    x: f64,
    y: f64,
    yaw: f64,
    /// Seconds since the epoch, so a place can say how old it is.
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

fn load(path: &PathBuf) -> Places {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save(path: &PathBuf, places: &Places) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(places)
        .map_err(|error| format!("could not write places: {error}"))?;
    std::fs::write(path, text)
        .map_err(|error| format!("could not write {}: {error}", path.display()))
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

impl Tools {
    /// Remember where the duck is, list what it knows, forget one, or go to one.
    pub async fn place(&self, args: PlaceArgs) -> Output {
        let path = match self.places_path() {
            Ok(path) => path,
            Err(why) => return Output::fail(why),
        };
        let mut places = load(&path);
        match args.action.as_str() {
            "list" => {
                if places.is_empty() {
                    return Output::ok("no places yet: `place remember` with a name".to_owned());
                }
                let now = now_s();
                let lines = places
                    .iter()
                    .map(|(name, place)| {
                        format!(
                            "{name}  {}  x {:+.2} y {:+.2} yaw {:+.2}  {} s ago",
                            place.frame,
                            place.x,
                            place.y,
                            place.yaw,
                            now.saturating_sub(place.saved_at)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Output::ok(lines)
            }
            "remember" => {
                self.warm().await;
                let Some(name) = args.name.as_deref().filter(|name| !name.is_empty()) else {
                    return Output::fail("`place remember` needs a `name`");
                };
                let frame = args.frame.as_deref().unwrap_or("map");
                let here = match frame {
                    "map" => match self.duck.map() {
                        None => {
                            return Output::fail(
                                "this robot has no mapd, so a place cannot outlive the boot; \
                                 `place remember` with `frame: odom` keeps it for this session",
                            );
                        }
                        Some(map) => match map.position(Duration::from_millis(600)).await {
                            Ok(pose) => (pose.x, pose.y, pose.yaw),
                            Err(why) => return Output::fail(why),
                        },
                    },
                    "odom" => match self.duck.state() {
                        Some(state) => (
                            state.odom.position[0],
                            state.odom.position[1],
                            state.odom.yaw,
                        ),
                        None => return Output::fail("no telemetry yet"),
                    },
                    other => {
                        return Output::fail(format!("no frame `{other}`. The two are: map, odom"));
                    }
                };
                places.insert(
                    name.to_owned(),
                    Place {
                        frame: frame.to_owned(),
                        x: here.0,
                        y: here.1,
                        yaw: here.2,
                        saved_at: now_s(),
                    },
                );
                match save(&path, &places) {
                    Ok(()) => Output::ok(format!(
                        "remembered `{name}` at {} x {:+.2} y {:+.2} yaw {:+.2}",
                        frame, here.0, here.1, here.2
                    )),
                    Err(why) => Output::fail(why),
                }
            }
            "forget" => {
                let Some(name) = args.name.as_deref().filter(|name| !name.is_empty()) else {
                    return Output::fail("`place forget` needs a `name`");
                };
                if places.remove(name).is_none() {
                    return Output::fail(format!("no place `{name}`"));
                }
                match save(&path, &places) {
                    Ok(()) => Output::ok(format!("forgot `{name}`")),
                    Err(why) => Output::fail(why),
                }
            }
            "goto" => {
                let Some(name) = args.name.as_deref().filter(|name| !name.is_empty()) else {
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
                    return Output::fail(format!(
                        "`{name}` was saved in the map frame, and this robot has no mapd"
                    ));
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
            other => Output::fail(format!(
                "no place action `{other}`. The four are: remember, forget, list, goto"
            )),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct PlaceArgs {
    /// remember, forget, list, or goto.
    pub action: String,
    /// The name of the place. Required by everything except `list`.
    pub name: Option<String>,
    /// The frame `remember` stores in: `map` (default, survives reboots) or `odom`.
    pub frame: Option<String>,
}
