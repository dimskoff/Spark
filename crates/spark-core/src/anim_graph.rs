//! Animation on top of clips: a state machine with parameters and blends, root motion and inverse kinematics.
//!
//! The parts here are plain data; [`crate::animation`] runs them for a model instance.

use std::collections::BTreeMap;

use glam::{Quat, Vec3};

/// How a condition compares a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
}

/// `"speed > 0.1"`, `"grounded"` (not zero), `"!grounded"` (zero).
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub param: String,
    pub compare: Compare,
    pub value: f32,
}

impl Condition {
    pub fn parse(text: &str) -> Result<Self, String> {
        let t = text.trim();
        // Two-character operators first.
        const OPS: [(&str, Compare); 6] = [
            ("<=", Compare::LessEqual),
            (">=", Compare::GreaterEqual),
            ("==", Compare::Equal),
            ("~=", Compare::NotEqual),
            ("<", Compare::Less),
            (">", Compare::Greater),
        ];
        let name = |s: &str| {
            let s = s.trim();
            let ok = !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_');
            if ok { Ok(s.to_string()) } else { Err(format!("condition '{text}': '{s}' is not a parameter name")) }
        };
        for (op, compare) in OPS {
            if let Some((l, r)) = t.split_once(op) {
                let value = match r.trim() {
                    "true" => 1.0,
                    "false" => 0.0,
                    r => r
                        .parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| format!("condition '{text}': '{r}' is not a number"))?,
                };
                return Ok(Self { param: name(l)?, compare, value });
            }
        }
        match t.strip_prefix('!') {
            Some(p) => Ok(Self { param: name(p)?, compare: Compare::Equal, value: 0.0 }),
            None => Ok(Self { param: name(t)?, compare: Compare::NotEqual, value: 0.0 }),
        }
    }

    fn holds(&self, v: f32) -> bool {
        match self.compare {
            Compare::Less => v < self.value,
            Compare::LessEqual => v <= self.value,
            Compare::Greater => v > self.value,
            Compare::GreaterEqual => v >= self.value,
            Compare::Equal => v == self.value,
            Compare::NotEqual => v != self.value,
        }
    }
}

/// What a state plays.
#[derive(Clone, Debug, PartialEq)]
pub enum Motion {
    Clip(usize),
    /// Clips along one parameter, sorted by value: between two of them both play, in step with each other.
    Blend {
        param: String,
        points: Vec<(f32, usize)>,
    },
    /// Two-dimensional blend space. Samples are (x, y, clip).
    Blend2D {
        x: String,
        y: String,
        points: Vec<(f32, f32, usize)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub name: String,
    pub motion: Motion,
    pub speed: f32,
    pub looping: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    /// `None` = from any state.
    pub from: Option<usize>,
    pub to: usize,
    pub when: Vec<Condition>,
    /// Waits until this share of the clip has played (1 = its end).
    pub after: Option<f32>,
    /// Cross-fade (seconds).
    pub fade: f32,
}

/// A state machine of one model instance.
#[derive(Clone, Debug, PartialEq)]
pub struct Machine {
    pub states: Vec<State>,
    pub transitions: Vec<Transition>,
    pub params: BTreeMap<String, f32>,
    /// Parameters that fall back to 0 when a transition uses them.
    pub triggers: Vec<String>,
    pub current: usize,
}

impl Machine {
    /// Every parameter named by a blend or a condition exists (0 at first).
    pub fn new(states: Vec<State>, transitions: Vec<Transition>, triggers: Vec<String>, initial: usize) -> Self {
        let mut params: BTreeMap<String, f32> = triggers.iter().map(|t| (t.clone(), 0.0)).collect();
        for s in &states {
            match &s.motion {
                Motion::Blend { param, .. } => {
                    params.insert(param.clone(), 0.0);
                }
                Motion::Blend2D { x, y, .. } => {
                    params.insert(x.clone(), 0.0);
                    params.insert(y.clone(), 0.0);
                }
                Motion::Clip(_) => {}
            }
        }
        for c in transitions.iter().flat_map(|t| &t.when) {
            params.insert(c.param.clone(), 0.0);
        }
        Self { states, transitions, params, triggers, current: initial }
    }

    /// The transition to take now; `progress` is how much of the current state has played (0..1, 1 = done once).
    pub fn step(&mut self, progress: f32) -> Option<(usize, f32)> {
        let t = self.transitions.iter().find(|t| {
            t.from.is_none_or(|f| f == self.current)
                && (t.to != self.current || t.from.is_some())
                && t.after.is_none_or(|a| progress >= a)
                && t.when.iter().all(|c| c.holds(self.params.get(&c.param).copied().unwrap_or(0.0)))
        })?;
        let (to, fade) = (t.to, t.fade);
        for c in &t.when {
            if self.triggers.contains(&c.param) {
                self.params.insert(c.param.clone(), 0.0);
            }
        }
        self.current = to;
        Some((to, fade))
    }

    /// The clips of a state with their weights (sum 1).
    pub fn weights(&self, state: usize) -> Vec<(usize, f32)> {
        match &self.states[state].motion {
            Motion::Clip(c) => vec![(*c, 1.0)],
            Motion::Blend { param, points } => {
                let v = self.params.get(param).copied().unwrap_or(0.0);
                let Some(next) = points.iter().position(|p| p.0 >= v) else { return vec![(points[points.len() - 1].1, 1.0)] };
                if next == 0 || points[next].0 == v {
                    return vec![(points[next].1, 1.0)];
                }
                let (a, b) = (points[next - 1], points[next]);
                let k = (v - a.0) / (b.0 - a.0);
                vec![(a.1, 1.0 - k), (b.1, k)]
            }
            Motion::Blend2D { x, y, points } => {
                let (x, y) = (self.params.get(x).copied().unwrap_or(0.0), self.params.get(y).copied().unwrap_or(0.0));
                let mut weights = BTreeMap::<usize, f64>::new();
                for &(px, py, clip) in points {
                    let distance = (f64::from(x) - f64::from(px)).powi(2) + (f64::from(y) - f64::from(py)).powi(2);
                    if distance < 1e-12 {
                        return vec![(clip, 1.0)];
                    }
                    *weights.entry(clip).or_default() += 1.0 / distance;
                }
                let total: f64 = weights.values().sum();
                weights.into_iter().map(|(clip, weight)| (clip, (weight / total) as f32)).collect()
            }
        }
    }
}

/// Inverse kinematics of one bone chain, applied after the clips.
#[derive(Clone, Debug, PartialEq)]
pub enum Ik {
    /// `upper` and `lower` bend so that `end` reaches `target` (world space); `pole` is where the knee / elbow points.
    TwoBone { upper: usize, lower: usize, end: usize, target: Vec3, pole: Option<Vec3>, weight: f32 },
    /// A bone turns its `axis` (its own space) to `target`, at most `limit` radians away from the clip.
    LookAt { bone: usize, axis: Vec3, target: Vec3, limit: f32, weight: f32 },
}

/// World-space turns of the upper and the lower bone that bring `end` to `target`. The lower turn includes the upper.
pub fn solve_two_bone(root: Vec3, mid: Vec3, end: Vec3, target: Vec3, pole: Option<Vec3>) -> (Quat, Quat) {
    let (a, b) = (mid.distance(root), end.distance(mid));
    let reach = target - root;
    let (least, most) = ((a - b).abs() + 1e-4, a + b - 1e-4);
    // Bones too short to bend, or a place that is no number (`<=` is false for NaN): nothing to solve.
    if !(least <= most && reach.length() >= 1e-5 && reach.is_finite()) {
        return (Quat::IDENTITY, Quat::IDENTITY);
    }
    let d = reach.length().clamp(least, most);
    let dir = reach.normalize();
    // The direction in which the joint sticks out, at a right angle to the line to the target.
    let out = |p: Vec3| p - dir * p.dot(dir);
    let mut bend = out(pole.unwrap_or(mid) - root);
    if bend.length_squared() < 1e-8 {
        bend = out(mid - root);
    }
    let bend = if bend.length_squared() < 1e-8 { dir.any_orthonormal_vector() } else { bend.normalize() };
    // Law of cosines: where the joint lies along the line.
    let along = (a * a - b * b + d * d) / (2.0 * d);
    let height = (a * a - along * along).max(0.0).sqrt();
    let new_mid = root + dir * along + bend * height;
    let new_end = root + dir * d;
    let upper = Quat::from_rotation_arc((mid - root).normalize(), (new_mid - root).normalize());
    let lower_dir = upper * (end - mid).normalize();
    let lower = Quat::from_rotation_arc(lower_dir, (new_end - new_mid).normalize()) * upper;
    (upper, lower)
}

/// The world-space turn that points `forward` at `target`, limited and weighted.
pub fn solve_look_at(from: Vec3, forward: Vec3, target: Vec3, limit: f32, weight: f32) -> Quat {
    let (Some(f), Some(to)) = (forward.try_normalize(), (target - from).try_normalize()) else { return Quat::IDENTITY };
    let (axis, angle) = Quat::from_rotation_arc(f, to).to_axis_angle();
    Quat::from_axis_angle(axis, angle.min(limit.max(0.0)) * weight.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions() {
        let c = |t: &str| Condition::parse(t).unwrap();
        assert!(c("speed > 0.5").holds(1.0) && !c("speed>0.5").holds(0.5));
        assert!(c("a >= 1").holds(1.0) && c("a <= 1").holds(1.0) && c("a == true").holds(1.0) && c("a ~= 2").holds(1.0));
        assert!(c("on").holds(1.0) && !c("on").holds(0.0) && c("!on").holds(0.0));
        for bad in ["", "speed >", "> 1", "a b", "x > fast", "x > inf"] {
            assert!(Condition::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_machine_moves_and_uses_up_triggers() {
        let state = |name: &str, clip| State { name: name.into(), motion: Motion::Clip(clip), speed: 1.0, looping: true };
        let t = |from, to, when: &str, after| Transition {
            from,
            to,
            when: if when.is_empty() { vec![] } else { vec![Condition::parse(when).unwrap()] },
            after,
            fade: 0.2,
        };
        let mut m = Machine::new(
            vec![state("idle", 0), state("walk", 1), state("hit", 2)],
            vec![
                t(None, 2, "hit", None),
                t(Some(0), 1, "speed > 0.1", None),
                t(Some(1), 0, "speed <= 0.1", None),
                t(Some(2), 0, "", Some(1.0)),
            ],
            vec!["hit".into()],
            0,
        );
        assert_eq!(m.step(0.0), None);
        m.params.insert("speed".into(), 1.0);
        assert_eq!(m.step(0.0), Some((1, 0.2)));
        m.params.insert("hit".into(), 1.0);
        assert_eq!(m.step(0.0), Some((2, 0.2)));
        assert_eq!(m.params["hit"], 0.0, "used up");
        assert_eq!(m.step(0.5), None, "waits for the end of the clip");
        assert_eq!(m.step(1.0), Some((0, 0.2)));
    }

    #[test]
    fn blends_between_neighbours() {
        let motion = Motion::Blend { param: "v".into(), points: vec![(0.0, 7), (2.0, 8), (4.0, 9)] };
        let mut m = Machine::new(vec![State { name: "move".into(), motion, speed: 1.0, looping: true }], vec![], vec![], 0);
        for (v, want) in [
            (-1.0, vec![(7, 1.0)]),
            (1.0, vec![(7, 0.5), (8, 0.5)]),
            (2.0, vec![(8, 1.0)]),
            (3.5, vec![(8, 0.25), (9, 0.75)]),
            (9.0, vec![(9, 1.0)]),
        ] {
            m.params.insert("v".into(), v);
            assert_eq!(m.weights(0), want, "{v}");
        }
    }

    #[test]
    fn two_bones_reach_their_target() {
        let (root, mid, end) = (Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 1.0, 0.1), Vec3::new(0.0, 0.0, 0.0));
        for target in [Vec3::new(0.5, 0.8, 0.4), Vec3::new(-1.0, 1.5, 0.2), Vec3::new(0.0, 0.5, 0.0)] {
            let (u, l) = solve_two_bone(root, mid, end, target, Some(Vec3::new(0.0, 1.0, 5.0)));
            let new_mid = root + u * (mid - root);
            let new_end = new_mid + l * (end - mid);
            assert!(new_end.distance(target) < 1e-3, "{target}: {new_end}");
            assert!((new_mid.distance(root) - mid.distance(root)).abs() < 1e-4);
            assert!(new_mid.z > 0.0, "the knee points to the pole");
        }
        // Too far away: stretched towards it, finite.
        let (u, l) = solve_two_bone(root, mid, end, Vec3::new(50.0, 2.0, 0.0), None);
        let new_end = root + u * (mid - root) + l * (end - mid);
        assert!(new_end.is_finite() && new_end.x > 1.9);
        assert_eq!(solve_two_bone(root, root, end, Vec3::ONE, None), (Quat::IDENTITY, Quat::IDENTITY));
        // A model scaled to almost nothing, and places that are no numbers.
        let tiny = Vec3::Y * 5e-5;
        assert_eq!(solve_two_bone(Vec3::ZERO, tiny, tiny * 2.0, Vec3::X, None), (Quat::IDENTITY, Quat::IDENTITY));
        assert_eq!(solve_two_bone(root, mid, end, Vec3::NAN, None), (Quat::IDENTITY, Quat::IDENTITY));
        assert_eq!(solve_two_bone(Vec3::NAN, mid, end, Vec3::X, None), (Quat::IDENTITY, Quat::IDENTITY));
    }

    #[test]
    fn look_at_turns_and_stops_at_its_limit() {
        let q = solve_look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::X * 3.0, 10.0, 1.0);
        assert!((q * Vec3::NEG_Z).distance(Vec3::X) < 1e-5);
        let q = solve_look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::X * 3.0, 0.5, 1.0);
        assert!(((q * Vec3::NEG_Z).angle_between(Vec3::NEG_Z) - 0.5).abs() < 1e-4);
        assert_eq!(solve_look_at(Vec3::ONE, Vec3::ZERO, Vec3::X, 1.0, 1.0), Quat::IDENTITY);
    }
}
