use crate::tof::{Reading, Zone};
use duck_ipc_proto::{ModelResult, PoseState, RobotState};
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub half_cone_deg: f64,
    pub low_deg: f64,
    pub high_deg: f64,
    pub max_m: f64,
    pub clearance_m: f64,
}
impl Default for Band {
    fn default() -> Self {
        Self::FRONT
    }
}
impl Band {
    pub const FRONT: Self = Self { half_cone_deg: 25.0, low_deg: -30.0, high_deg: 20.0, max_m: 1.2, clearance_m: 0.06 };
}
pub fn front_m(state: &RobotState, model: &ModelResult, reading: &Reading, band: Band) -> Option<f64> {
    let sensor: &PoseState = match &state.frames {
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
    let trunk = state.odom.position[2];
    let sensor_h = (trunk > 0.03).then(|| trunk + dot(sensor.pos, up));
    let low_sin = band.low_deg.to_radians().sin();
    let high_sin = band.high_deg.to_radians().sin();
    let cone_cos = band.half_cone_deg.to_radians().cos();
    let cone_tan = band.half_cone_deg.to_radians().tan();
    // dot(R*b, axis) == dot(b, R^T*axis): rotate the three axes once instead of every beam.
    let quat = unit_quat(sensor.quat);
    let (up_s, forward_s, left_s) = (unrotate(quat, up), unrotate(quat, forward), unrotate(quat, left));
    let cells = usize::from(reading.rows) * usize::from(reading.cols);
    let mut best: Option<f64> = None;
    for index in 0..cells {
        let Zone::Range(mm) = reading.zone_at(index) else {
            continue;
        };
        let Some(beam) = beams.get(index) else {
            continue;
        };
        let beam = *beam;
        let up_dot = dot(beam, up_s).clamp(-1.0, 1.0);
        if up_dot < low_sin || up_dot > high_sin {
            continue;
        }
        let along = dot(beam, forward_s);
        let sideways = dot(beam, left_s);
        if if cone_cos > 0.0 {
            along <= 0.0 || sideways.abs() > along * cone_tan
        } else {
            along < sideways.hypot(along) * cone_cos
        } {
            continue;
        }
        let metres = f64::from(mm) / 1000.0;
        if metres > band.max_m {
            continue;
        }
        // Clearance is horizontal distance to the floor: reject beams whose hit is above the floor plane.
        if let Some(h) = sensor_h {
            let down = -up_dot;
            if down > 0.05 && metres + band.clearance_m >= h / down {
                continue;
            }
        }
        best = Some(best.map_or(metres, |seen| seen.min(metres)));
    }
    best
}
fn up(state: &RobotState) -> [f64; 3] {
    let down = normalize(state.safety.gravity);
    if dot(down, down) < 0.5 {
        return [0.0, 0.0, 1.0];
    }
    [-down[0], -down[1], -down[2]]
}
fn horizontal_forward(up: [f64; 3]) -> [f64; 3] {
    let x = [1.0, 0.0, 0.0];
    let along = dot(x, up);
    let flat = normalize([x[0] - up[0] * along, x[1] - up[1] * along, x[2] - up[2] * along]);
    if dot(flat, flat) < 0.5 { normalize(cross(up, [0.0, 1.0, 0.0])) } else { flat }
}
fn unit_quat(q: [f64; 4]) -> [f64; 4] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n < 1e-12 { [1.0, 0.0, 0.0, 0.0] } else { [q[0] / n, q[1] / n, q[2] / n, q[3] / n] }
}
fn unrotate(quat: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    rotate([quat[0], -quat[1], -quat[2], -quat[3]], v)
}
fn rotate(quat: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let [w, x, y, z] = quat;
    let t = [2.0 * (y * v[2] - z * v[1]), 2.0 * (z * v[0] - x * v[2]), 2.0 * (x * v[1] - y * v[0])];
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
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let n = dot(v, v).sqrt();
    if n < 1e-9 { [0.0, 0.0, 0.0] } else { [v[0] / n, v[1] / n, v[2] / n] }
}
#[cfg(test)]
mod tests {
    use super::*;
    use duck_ipc_proto::{FramesState, LoopState, MoveState, OdomState, SafetyState};
    fn mounted(yaw_turns: f64, pitch_down_deg: f64) -> [f64; 4] {
        let yaw = quat_axis([0.0, 0.0, 1.0], yaw_turns * std::f64::consts::TAU);
        let pitch = quat_axis([0.0, 1.0, 0.0], pitch_down_deg.to_radians());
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
    fn standing(trunk: f64, offset: f64, yaw_turns: f64, pitch_deg: f64) -> RobotState {
        RobotState {
            t: 0.0,
            movement: MoveState { requested: [0.0; 3], applied: [0.0; 3], source: None, limited_by: Vec::new() },
            head: [0.0; 4],
            policy: "walk".to_owned(),
            safety: SafetyState { fallen: false, limp: false, gravity: [0.0, 0.0, -1.0], gain: None, picked_up: false },
            control_loop: LoopState { hz: 50.0, missed: 0 },
            joints: Vec::new(),
            targets: Vec::new(),
            velocities: Vec::new(),
            currents_ma: Vec::new(),
            impact_guard: Vec::new(),
            odom: OdomState { position: [0.0, 0.0, trunk], yaw: 0.0 },
            theremin: None,
            laser: None,
            soccer: None,
            follow: None,
            autonomous: false,
            chorale: None,
            t_ns: 0,
            imu: None,
            frames: Some(FramesState {
                tof: PoseState { pos: [0.06, 0.0, offset], quat: mounted(yaw_turns, pitch_deg) },
                ..FramesState::default()
            }),
            skeleton: Vec::new(),
            hearing: None,
        }
    }
    fn beams() -> ModelResult {
        let mut beams = Vec::new();
        for row in 0..8 {
            for column in 0..8 {
                let az = (f64::from(column) - 3.5) / 3.5 * 22.5_f64.to_radians();
                let el = (3.5 - f64::from(row)) / 3.5 * 22.5_f64.to_radians();
                beams.push([el.cos() * az.cos(), el.cos() * az.sin(), el.sin()]);
            }
        }
        ModelResult { tof_beams: beams, ..ModelResult::default() }
    }
    fn open() -> Reading {
        Reading { rows: 8, cols: 8, distance_mm: vec![0; 64], status: vec![255; 64], ..Reading::default() }
    }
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
        let state = standing(0.116, 0.02, 0.0, 20.0);
        let mut r = open();
        put(&mut r, zone_near(&state, 0.0), 600);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), Some(0.6));
    }
    #[test]
    fn the_floor_underfoot_is_not_an_obstacle() {
        let state = standing(0.116, 0.02, 0.0, 20.0);
        let mut r = open();
        let zone = zone_near(&state, -20.0);
        put(&mut r, zone, 398);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), None);
        let mut closer = open();
        put(&mut closer, zone, 298);
        assert_eq!(front_m(&state, &beams(), &closer, Band::FRONT), Some(0.298));
    }
    #[test]
    fn a_leg_hanging_below_the_band_is_ignored() {
        let state = standing(0.0, 0.0, 0.0, 20.0);
        let mut r = open();
        put(&mut r, zone_near(&state, -55.0), 200);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), None);
    }
    #[test]
    fn a_zone_outside_the_cone_is_ignored() {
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
        let v = rotate(mounted(0.25, 0.0), [1.0, 0.0, 0.0]);
        assert!(v[0].abs() < 1e-9, "{v:?}");
        assert!((v[1] - 1.0).abs() < 1e-9, "{v:?}");
    }
    #[test]
    fn a_trunk_that_reports_no_height_skips_the_floor_test() {
        let state = standing(0.0, 0.0, 0.0, 0.0);
        let mut r = open();
        put(&mut r, zone_near(&state, 0.0), 900);
        assert_eq!(front_m(&state, &beams(), &r, Band::FRONT), Some(0.9));
    }
}
