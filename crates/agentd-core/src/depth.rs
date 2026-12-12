//! The head's depth sensor, turned into a distance a caller can act on.
//!
//! The sensor reports an 8×8 grid in its own frame. `robot.model` states the unit direction of
//! each zone, and `robot.state.frames.tof` states where the sensor is *this tick* — the head's
//! four joints included. Two published rotations therefore turn a zone into a ray in the trunk
//! frame: no forward kinematics of our own, and no guessing which cell means "left".
//!
//! The question left over is the one the raw numbers cannot answer: is this reading a thing, or
//! the floor? The head looks down, so most zones hit the ground a hand's width ahead of the duck.
//! A reading counts as a thing only when it is meaningfully **closer than the floor the same ray
//! would have hit**, and that floor is computed from `safety.gravity` (the trunk's tilt),
//! `odom.position[2]` (how high the trunk sits) and where the sensor is bolted — geometry the
//! daemon already publishes, not a threshold tuned until a demo stopped being embarrassing.

use duck_ipc_proto::{ModelResult, PoseState, RobotState};

use crate::tof::{Reading, Zone};

/// Which rays count as "in front", and how much closer than the floor a reading must be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    /// Half-width of the cone about the trunk's forward axis, degrees.
    pub half_cone_deg: f64,
    /// Elevation band, degrees, positive up. Below `low` the sensor sees its own legs and the
    /// ground under them; above `high` it is looking at the ceiling.
    pub low_deg: f64,
    pub high_deg: f64,
    /// Beyond this, a reading is not something to stop for.
    pub max_m: f64,
    /// How much closer than the floor a reading must be to count as an obstacle.
    pub clearance_m: f64,
}

impl Default for Band {
    fn default() -> Self {
        Self::FRONT
    }
}

impl Band {
    /// The band a walking duck cares about: a shoulder's width either side, from just under the
    /// look direction to the ceiling.
    pub const FRONT: Self = Self {
        half_cone_deg: 25.0,
        low_deg: -30.0,
        high_deg: 20.0,
        max_m: 1.2,
        clearance_m: 0.06,
    };
}

/// The nearest obstacle in `band`, in metres from the sensor, or `None` when the band holds
/// nothing but floor and air.
///
/// `None` is "I did not see anything close", not "there is nothing": a zone that returned
/// `NoTarget` is open all the way to the sensor's range, and an unusable zone is a hole. Both
/// are absent from the answer, and a caller that needs coverage should read [`Reading::valid`].
pub fn front_m(
    state: &RobotState,
    model: &ModelResult,
    reading: &Reading,
    band: Band,
) -> Option<f64> {
    let poses = state.frames.as_ref();
    let sensor: &PoseState = match poses {
        Some(frames) => &frames.tof,
        None => &model.frames_at_zero.tof,
    };
    let beams = &model.tof_beams;
    if beams.is_empty() || reading.rows == 0 {
        return None;
    }

    let up = up(state);
    let forward = horizontal_forward(up);
    let left = cross(up, forward);

    // Height of the sensor above the floor, along gravity. The trunk's own height is odometry;
    // a daemon that has not reported one (z ≈ 0) leaves the floor test switched off rather than
    // pretending the sensor is on the ground.
    let sensor_h = {
        let trunk = state.odom.position[2];
        (trunk > 0.03).then(|| trunk + dot(sensor.pos, up))
    };

    let mut best: Option<f64> = None;
    for row in 0..usize::from(reading.rows) {
        for column in 0..usize::from(reading.cols) {
            let Zone::Range(mm) = reading.zone(row, column) else {
                continue;
            };
            let Some(beam) = beams.get(row * usize::from(reading.cols) + column) else {
                continue;
            };
            let d = normalize(rotate(sensor.quat, *beam));
            let elevation = dot(d, up).clamp(-1.0, 1.0).asin().to_degrees();
            if elevation < band.low_deg || elevation > band.high_deg {
                continue;
            }
            let azimuth = dot(d, left).atan2(dot(d, forward)).to_degrees();
            if azimuth.abs() > band.half_cone_deg {
                continue;
            }
            let metres = f64::from(mm) / 1000.0;
            if metres > band.max_m {
                continue;
            }
            // The floor this ray would have hit. A ray aimed level has none: whatever it hits
            // is a thing by definition, and the `max_m` cap is the only bound.
            if let Some(h) = sensor_h {
                let down = -dot(d, up);
                if down > 0.05 {
                    let floor = h / down;
                    if metres + band.clearance_m >= floor {
                        continue;
                    }
                }
            }
            best = match best {
                Some(seen) if seen <= metres => Some(seen),
                _ => Some(metres),
            };
        }
    }
    best
}

/// The trunk's up axis, from projected gravity. A frame with no gravity reading is assumed
/// upright: `fallen` already covers the case where that assumption is wrong.
fn up(state: &RobotState) -> [f64; 3] {
    let g = state.safety.gravity;
    let down = normalize(g);
    if dot(down, down) < 0.5 {
        return [0.0, 0.0, 1.0];
    }
    [-down[0], -down[1], -down[2]]
}

/// The trunk's forward axis with its vertical component removed, so a pitched-up duck still
/// has a "front" a cone can be drawn around.
fn horizontal_forward(up: [f64; 3]) -> [f64; 3] {
    let x = [1.0, 0.0, 0.0];
    let along = dot(x, up);
    let flat = [
        x[0] - up[0] * along,
        x[1] - up[1] * along,
        x[2] - up[2] * along,
    ];
    let flat = normalize(flat);
    if dot(flat, flat) < 0.5 {
        // Pitch of 90°: "forward" is straight down. Pick any horizontal axis rather than
        // dividing by zero; the duck has bigger problems than this cone.
        return normalize(cross(up, [0.0, 1.0, 0.0]));
    }
    flat
}

fn rotate(quat: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    // Scalar-first `[w, x, y, z]`, per the proto's stated convention.
    let [w, x, y, z] = quat;
    let t = [
        2.0 * (y * v[2] - z * v[1]),
        2.0 * (z * v[0] - x * v[2]),
        2.0 * (x * v[1] - y * v[0]),
    ];
    [
        v[0] + w * t[0] + (y * t[2] - z * t[1]),
        v[1] + w * t[1] + (z * t[0] - x * t[2]),
        v[2] + w * t[2] + (x * t[1] - y * t[0]),
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let n = dot(v, v).sqrt();
    if n < 1e-9 {
        return [0.0, 0.0, 0.0];
    }
    [v[0] / n, v[1] / n, v[2] / n]
}

#[cfg(test)]
mod tests {
    use super::*;
    use duck_ipc_proto::{FramesState, LoopState, MoveState, OdomState, SafetyState};

    /// Yaw then pitch, as the head is actually mounted: the sensor looks down, so its own
    /// ±22.5° grid covers roughly -42° to +2° in the trunk frame.
    fn mounted(yaw_turns: f64, pitch_down_deg: f64) -> [f64; 4] {
        let yaw = quat_axis([0.0, 0.0, 1.0], yaw_turns * std::f64::consts::TAU);
        // Positive `pitch_down_deg` points the optical axis at the floor: a positive rotation
        // about +y takes +z to +x, which tips +x downward.
        let pitch = quat_axis([0.0, 1.0, 0.0], pitch_down_deg.to_radians());
        // q = yaw * pitch, scalar-first quaternion product.
        let [yw, yx, yy, yz] = yaw;
        let [pw, px, py, pz] = pitch;
        [
            yw * pw - yx * px - yy * py - yz * pz,
            yw * px + yx * pw + yy * pz - yz * py,
            yw * py - yx * pz + yy * pw + yz * px,
            yw * pz + yx * py - yy * px + yz * pw,
        ]
    }

    fn quat_axis(axis: [f64; 3], angle: f64) -> [f64; 4] {
        let s = (angle / 2.0).sin();
        [(angle / 2.0).cos(), axis[0] * s, axis[1] * s, axis[2] * s]
    }

    /// A duck standing at `trunk` metres, upright, with the sensor `offset` above the trunk and
    /// its optical axis pitched `pitch_deg` down.
    fn standing(trunk: f64, offset: f64, yaw_turns: f64, pitch_deg: f64) -> RobotState {
        RobotState {
            t: 0.0,
            movement: MoveState {
                requested: [0.0; 3],
                applied: [0.0; 3],
                source: None,
                limited_by: Vec::new(),
            },
            head: [0.0; 4],
            policy: "walk".to_owned(),
            safety: SafetyState {
                fallen: false,
                limp: false,
                gravity: [0.0, 0.0, -1.0],
                gain: None,
                picked_up: false,
            },
            control_loop: LoopState {
                hz: 50.0,
                missed: 0,
            },
            joints: Vec::new(),
            targets: Vec::new(),
            velocities: Vec::new(),
            currents_ma: Vec::new(),
            impact_guard: Vec::new(),
            odom: OdomState {
                position: [0.0, 0.0, trunk],
                yaw: 0.0,
            },
            theremin: None,
            laser: None,
            soccer: None,
            follow: None,
            autonomous: false,
            chorale: None,
            t_ns: 0,
            imu: None,
            frames: Some(FramesState {
                tof: PoseState {
                    pos: [0.06, 0.0, offset],
                    quat: mounted(yaw_turns, pitch_deg),
                },
                ..FramesState::default()
            }),
            skeleton: Vec::new(),
            hearing: None,
        }
    }

    /// 64 unit beams: one per zone, spread ±22.5° horizontally and vertically.
    fn beams() -> ModelResult {
        let mut beams = Vec::new();
        for row in 0..8 {
            for column in 0..8 {
                let az = (f64::from(column) - 3.5) / 3.5 * 22.5_f64.to_radians();
                let el = (3.5 - f64::from(row)) / 3.5 * 22.5_f64.to_radians();
                beams.push([el.cos() * az.cos(), el.cos() * az.sin(), el.sin()]);
            }
        }
        ModelResult {
            tof_beams: beams,
            ..ModelResult::default()
        }
    }

    /// A frame where every zone is `NoTarget` — open air — so a test only has to place the one
    /// reading it is about.
    fn open() -> Reading {
        Reading {
            rows: 8,
            cols: 8,
            distance_mm: vec![0; 64],
            status: vec![255; 64],
            ..Reading::default()
        }
    }

    /// The zone whose ray lands nearest `elevation_deg`, as the geometry computes it.
    fn zone_near(state: &RobotState, elevation_deg: f64) -> usize {
        let model = beams();
        let sensor = &state.frames.as_ref().unwrap().tof;
        let up = self::up(state);
        let mut best = (0usize, f64::MAX);
        for (index, beam) in model.tof_beams.iter().enumerate() {
            let d = normalize(rotate(sensor.quat, *beam));
            let elevation = dot(d, up).clamp(-1.0, 1.0).asin().to_degrees();
            let distance = (elevation - elevation_deg).abs();
            if distance < best.1 {
                best = (index, distance);
            }
        }
        best.0
    }

    fn put(reading: &mut Reading, index: usize, mm: i16) {
        reading.distance_mm[index] = mm;
        reading.status[index] = 5;
    }

    #[test]
    fn a_thing_at_wall_height_is_a_distance() {
        // Level ray, 0.6 m: the floor under it is 1.2 m away, so this is a wall.
        let state = standing(0.116, 0.02, 0.0, 20.0);
        let mut r = open();
        put(&mut r, zone_near(&state, 0.0), 600);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), Some(0.6));
    }

    #[test]
    fn the_floor_underfoot_is_not_an_obstacle() {
        // A ray 20° below level from 0.136 m of eye height (trunk 0.116 + mount 0.02) meets
        // the ground 0.40 m out. That is what bare floor returns, and it is not a thing.
        let state = standing(0.116, 0.02, 0.0, 20.0);
        let mut r = open();
        let zone = zone_near(&state, -20.0);
        put(&mut r, zone, 398);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), None);
        // Ten centimetres closer than the floor is a thing standing on it.
        let mut closer = open();
        put(&mut closer, zone, 298);
        assert_eq!(front_m(&state, &beams(), &closer, Band::FRONT), Some(0.298));
    }

    #[test]
    fn a_leg_hanging_below_the_band_is_ignored() {
        // Floor test off (a daemon that reports no trunk height), so only the band can reject
        // this: a 0.2 m return straight down is the duck's own leg.
        let state = standing(0.0, 0.0, 0.0, 20.0);
        let mut r = open();
        put(&mut r, zone_near(&state, -55.0), 200);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), None);
    }

    #[test]
    fn a_zone_outside_the_cone_is_ignored() {
        // With the head turned 30° the sensor's leftmost column sits 52.5° off the body's
        // forward axis — outside a 25° cone, so nothing there is "in front".
        let state = standing(0.116, 0.02, 30.0 / 360.0, 20.0);
        let model = beams();
        let sensor = &state.frames.as_ref().unwrap().tof;
        let up = self::up(&state);
        let forward = horizontal_forward(up);
        let left = cross(up, forward);
        let mut r = open();
        let mut outside = None;
        for (index, beam) in model.tof_beams.iter().enumerate() {
            let d = normalize(rotate(sensor.quat, *beam));
            let elevation = dot(d, up).clamp(-1.0, 1.0).asin().to_degrees();
            let azimuth = dot(d, left).atan2(dot(d, forward)).to_degrees();
            if elevation.abs() < 10.0 && azimuth > 30.0 {
                outside = Some(index);
            }
        }
        let inside = outside.expect("a beam to the side");
        put(&mut r, inside, 300);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), None);
    }

    #[test]
    fn the_nearest_of_several_things_wins() {
        let state = standing(0.116, 0.02, 0.0, 20.0);
        let mut r = open();
        put(&mut r, zone_near(&state, 0.0), 900);
        // 10° below level: the floor is 0.78 m out, so 0.45 m is a thing in front of it.
        put(&mut r, zone_near(&state, -10.0), 450);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), Some(0.45));
    }

    #[test]
    fn no_beams_is_no_answer() {
        let state = standing(0.116, 0.02, 0.0, -20.0);
        let empty = ModelResult::default();
        let mut r = open();
        put(&mut r, 0, 300);
        assert_eq!(front_m(&state, &empty, &r, Band::FRONT), None);
    }

    #[test]
    fn a_quarter_turn_maps_forward_to_the_left() {
        // Guards the quaternion helper against a transposed rotation: a 90° yaw about z takes
        // +x to +y.
        let v = rotate(mounted(0.25, 0.0), [1.0, 0.0, 0.0]);
        assert!(v[0].abs() < 1e-9, "{v:?}");
        assert!((v[1] - 1.0).abs() < 1e-9, "{v:?}");
    }

    #[test]
    fn a_trunk_that_reports_no_height_skips_the_floor_test() {
        // z = 0 (a daemon predating odometry's third component): the floor is unknowable, so
        // only the `max_m` cap applies and a 0.9 m reading in the band is taken at face value.
        let state = standing(0.0, 0.0, 0.0, 0.0);
        let mut r = open();
        put(&mut r, zone_near(&state, 0.0), 900);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), Some(0.9));
    }
}
