//! The skeleton all fighters share. A motion's pose is angles; the disc's y points down and its fighters look along -z,
//! here they look along +Z, in metres.
use glam::{EulerRot, Mat3, Mat4, Quat, Vec3};
use ok_pak_common::rig::{Joint, Rig};

/// A metre in the disc's units.
pub const UNIT: f32 = 0.0032;
/// Numbers of a pose: where the hips are, nothing, and the turn of each bone.
pub const NUMBERS: usize = 60;
pub const JOINTS: usize = 15;
pub const HEAD: usize = 2;
pub const HAND: usize = 5;
const PARENT: [Option<usize>; JOINTS] = [
    None,
    Some(0),
    Some(1),
    Some(1),
    Some(3),
    Some(4),
    Some(1),
    Some(6),
    Some(7),
    Some(0),
    Some(9),
    Some(10),
    Some(0),
    Some(12),
    Some(13),
];
/// The disc's number of the bone each of ours is.
const PARTS: [usize; JOINTS] = [12, 2, 3, 5, 6, 7, 9, 10, 11, 13, 14, 15, 16, 17, 18];

pub type Pose = [i16; NUMBERS];

pub fn flip(v: Vec3) -> Vec3 {
    Vec3::new(v.x, -v.y, -v.z) * UNIT
}
/// Which of ours the disc's bone `part` is; none: of the whole fighter. The numbers after the feet are a staff's.
pub fn joint(part: usize) -> Option<usize> {
    match part {
        19..=40 => Some(HAND),
        _ => PARTS.iter().position(|p| *p == part),
    }
}

/// A pose as turns.
#[derive(Clone, Copy)]
pub struct Turns {
    pub hips: Vec3,
    /// Each to the bone it hangs on, but the upper arms to the chest: motions that share a pose turn collar and arm
    /// against each other.
    bones: [Quat; JOINTS],
    waist: Quat,
    collars: [Quat; 2],
}
impl Turns {
    pub fn of(p: &Pose) -> Self {
        let turn = |k: usize| {
            let a = |n: usize| f32::from(p[3 * k + n]) * std::f32::consts::TAU / 65536.;
            Quat::from_euler(EulerRot::ZYX, a(2), a(1), a(0))
        };
        let collars = [turn(5), turn(9)];
        let mut bones = [13, 3, 4, 6, 7, 8, 10, 11, 12, 14, 15, 16, 17, 18, 19].map(turn);
        (bones[3], bones[6]) = (collars[0] * bones[3], collars[1] * bones[6]);
        let [x, y, z] = [p[0], p[1], p[2]].map(f32::from);
        // (a few motions leave the height to the move)
        Self { hips: Vec3::new(x, if p[1] == 0 { -300. } else { y }, z), bones, waist: turn(2), collars }
    }
    /// Part way to another. Not by the angles: two that say nearly the same turn may be far apart.
    pub fn between(&self, to: &Self, t: f32) -> Self {
        Self {
            hips: self.hips.lerp(to.hips, t),
            bones: std::array::from_fn(|i| self.bones[i].slerp(to.bones[i], t)),
            waist: self.waist.slerp(to.waist, t),
            collars: std::array::from_fn(|i| self.collars[i].slerp(to.collars[i], t)),
        }
    }
}

/// Bones that turn as said and hang on each other. `waist`: how the body over the hips turns.
fn hang(hips: Vec3, waist: Quat, turns: [Quat; JOINTS], collars: [Quat; 2]) -> [Mat4; JOINTS] {
    let mut at = [hips; JOINTS];
    at[1] = hips + waist * Vec3::X * 25.;
    at[HEAD] = at[1] + turns[1] * Vec3::X * 58.;
    for (k, side) in [(0, 1.), (1, -1.)] {
        let (arm, leg) = (3 + 3 * k, 9 + 3 * k);
        at[arm] = at[1] + turns[1] * Vec3::new(44., 2., 24. * side) - collars[k] * Vec3::X * 43.5 * side;
        at[arm + 1] = at[arm] + turns[arm] * Vec3::X * 70.4;
        at[arm + 2] = at[arm + 1] + turns[arm + 1] * Vec3::X * 65.;
        at[leg] = hips + turns[0] * Vec3::new(57., 0., 27. * side);
        at[leg + 1] = at[leg] + turns[leg] * Vec3::X * 109.5;
        at[leg + 2] = at[leg + 1] + turns[leg + 1] * Vec3::X * 139.;
    }
    std::array::from_fn(|i| {
        let q = turns[i];
        Mat4::from_rotation_translation(Quat::from_xyzw(q.x, -q.y, -q.z, q.w), flip(at[i]))
    })
}

/// Where the bones are, over the place the fighter stands at.
pub fn bones(p: &Turns) -> [Mat4; JOINTS] {
    let mut t = p.bones;
    t[1] = p.waist * t[1];
    for i in 2..JOINTS {
        t[i] = t[PARENT[i].unwrap_or(0)] * t[i];
    }
    hang(p.hips, p.waist, t, p.collars.map(|c| t[1] * c))
}

/// Upright, with the arms out to the sides.
pub fn rig() -> Rig {
    use Joint::*;
    let axes = |x: Vec3, y: Vec3| Quat::from_mat3(&Mat3::from_cols(x, y, x.cross(y)));
    let chest = axes(Vec3::NEG_Y, Vec3::Z);
    let down = axes(Vec3::Y, Vec3::NEG_Z);
    let arms = [axes(Vec3::NEG_X, Vec3::NEG_Z), axes(Vec3::X, Vec3::NEG_Z)];
    let mut t = [down; JOINTS];
    (t[1], t[HEAD]) = (chest, axes(Vec3::NEG_Z, Vec3::NEG_X));
    t[3..6].fill(arms[0]);
    t[6..9].fill(arms[1]);
    let bind = hang(Vec3::Y * -327., chest, t, [Quat::from_rotation_x(0.); 2]);
    let kinds =
        [Hips, Chest, Head, ArmL, ElbowL, HandL, ArmR, ElbowR, HandR, ThighL, KneeL, FootL, ThighR, KneeR, FootR];
    Rig::new(bind.to_vec(), PARENT.to_vec(), kinds.map(Some).to_vec(), 1., None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_said_in_two_ways_stays_where_it_is() {
        let degrees = |v: [f32; 3]| v.map(|a| (a * 65536. / 360.) as i32 as i16);
        // the stance's collar and arm: turned a quarter and back, and with other angles
        let pose = |collar, arm| {
            let mut p = [0; NUMBERS];
            p[15..18].copy_from_slice(&degrees(collar));
            p[18..21].copy_from_slice(&degrees(arm));
            Turns::of(&p)
        };
        let (a, b) = (pose([-33., 90., 57.], [-130., 60., 92.]), pose([90., 90., -90.], [-132., -30., 92.]));
        let elbow = |t: &Turns| bones(t)[4].w_axis.truncate();
        let half = elbow(&a.between(&b, 0.5));
        assert!(elbow(&a).distance(elbow(&b)) < 0.03 && half.distance(elbow(&a)) < 0.03, "{half}");
    }
}
