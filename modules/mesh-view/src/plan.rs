//! What to draw of a model, in how many draws, and the numbers each takes.

/// Bytes of the shader's `Look`.
pub const LOOK_BYTES: usize = 272;
/// The runs that are each a draw of their own; with more, those that share
/// their pictures share a draw.
pub const RUNS: usize = 64;
/// The most draws one picture takes; the host's own bound.
pub const DRAWS: usize = 4096;

/// A picture as a material uses it: which one, its scale and offset, its turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub index: u32,
    pub place: [f32; 4],
    pub turn: f32,
}

/// Base color, metal and roughness, normal, occlusion, emissive.
pub type Pictures = [Option<Picture>; 5];

/// One group of the model with what its material needs.
#[derive(Clone, Debug)]
pub struct Part {
    pub index: u32,
    pub count: u32,
    pub material: u32,
    /// Its material lets light through.
    pub clear: bool,
    pub pictures: Pictures,
}

/// One draw: a run of indices in one material, or, where a model has more runs
/// than a pass has draws, all the runs that share their pictures.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub first_run: u32,
    pub runs: u32,
    /// Where its run begins, and it's drawn from the index buffer: a corner
    /// several triangles share is worked out once. Without one the shader
    /// looks each corner's run and index up.
    pub index: Option<u32>,
    pub vertices: u32,
    pub clear: bool,
    pub pictures: Pictures,
}

impl Part {
    /// Whether `next`, of that look, goes on where this one ends.
    fn follows(&self, clear: bool, pictures: &Pictures, next: &Self) -> bool {
        let same = self.clear == clear && self.pictures == *pictures && self.material == next.material;
        same && self.index + self.count == next.index
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The indices on the cable it was made for.
    pub indices: u64,
    /// Each run's first vertex in its draw, its first index and its material.
    pub runs: Vec<[u32; 4]>,
    pub draws: Vec<Drawn>,
    /// The groups drawn without their pictures, past the host's bound.
    pub plain: usize,
}

impl Plan {
    /// Everything on the cable in the first material.
    pub fn whole(indices: u64) -> Self {
        let count = u32::try_from(indices).unwrap_or(u32::MAX);
        let drawn = Drawn { first_run: 0, runs: 1, index: Some(0), vertices: count, clear: false, pictures: [None; 5] };
        Self { indices, runs: vec![[0; 4]], draws: vec![drawn], plain: 0 }
    }

    /// The model's groups, solid ones first and clear ones over them, or all
    /// in one where the model named is not the one on the cable.
    pub fn of(parts: &[Part], indices: u64) -> Self {
        let held: Vec<&Part> = parts.iter().filter(|part| part.count > 0).collect();
        if held.is_empty() || held.iter().map(|part| u64::from(part.count)).sum::<u64>() != indices {
            return Self::whole(indices);
        }
        let mut sets: Vec<(bool, Pictures, Vec<&Part>)> = Vec::new();
        for part in held {
            match sets.iter_mut().find(|(clear, pictures, _)| *clear == part.clear && *pictures == part.pictures) {
                Some((_, _, with)) => with.push(part),
                None => sets.push((part.clear, part.pictures, vec![part])),
            }
        }
        // Every run a draw of its own where they are few.
        let mut runs: Vec<(bool, Pictures, Part)> = Vec::new();
        for (clear, pictures, with) in &sets {
            for part in with {
                match runs.last_mut().filter(|(.., last)| last.follows(*clear, pictures, part)) {
                    Some((.., last)) => last.count += part.count,
                    None => runs.push((*clear, *pictures, (*part).clone())),
                }
            }
        }
        if runs.len() <= RUNS {
            runs.sort_by_key(|(clear, ..)| *clear);
            let mut plan = Self { indices, runs: Vec::new(), draws: Vec::new(), plain: 0 };
            for (clear, pictures, part) in runs {
                let (first_run, index) = (plan.runs.len() as u32, Some(part.index));
                plan.runs.push([0, part.index, part.material, 0]);
                plan.draws.push(Drawn { first_run, runs: 1, index, vertices: part.count, clear, pictures });
            }
            return plan;
        }
        let mut plain = 0;
        if sets.len() > DRAWS {
            // Two draws stay for the rest, one solid and one clear.
            let rest = sets.split_off(DRAWS - 2);
            plain = rest.iter().map(|(_, _, with)| with.len()).sum();
            for clear in [false, true] {
                let with: Vec<&Part> =
                    rest.iter().filter(|set| set.0 == clear).flat_map(|set| set.2.iter().copied()).collect();
                if !with.is_empty() {
                    sets.push((clear, [None; 5], with));
                }
            }
        }
        sets.sort_by_key(|(clear, ..)| *clear);
        let mut plan = Self { indices, runs: Vec::new(), draws: Vec::new(), plain };
        for (clear, pictures, with) in sets {
            let first_run = plan.runs.len() as u32;
            let mut vertices = 0;
            for part in &with {
                plan.runs.push([vertices, part.index, part.material, 0]);
                vertices += part.count;
            }
            plan.draws.push(Drawn { first_run, runs: with.len() as u32, index: None, vertices, clear, pictures });
        }
        plan
    }

    pub fn run_bytes(&self) -> Vec<u8> {
        self.runs.iter().flatten().flat_map(|word| word.to_le_bytes()).collect()
    }
}

/// Each picture's size here: at most `largest` a side, all of them within
/// `bytes` at four bytes a texel, halved together until they are.
pub fn fitted(sizes: &[(u32, u32)], largest: u32, bytes: u64) -> Vec<(u32, u32)> {
    let scaled = |halvings: u32| -> Vec<(u32, u32)> {
        let fit = |&(width, height): &(u32, u32)| {
            let mut size = (width.max(1), height.max(1));
            let longest = size.0.max(size.1);
            if longest > largest {
                let side = |value: u32| ((u64::from(value) * u64::from(largest) / u64::from(longest)) as u32).max(1);
                size = (side(size.0), side(size.1));
            }
            ((size.0 >> halvings).max(1), (size.1 >> halvings).max(1))
        };
        sizes.iter().map(fit).collect()
    };
    let whole = |sizes: &[(u32, u32)]| sizes.iter().map(|(w, h)| u64::from(*w) * u64::from(*h) * 4).sum::<u64>();
    (0..13).map(scaled).find(|sizes| whole(sizes) <= bytes).unwrap_or_else(|| scaled(13))
}

pub struct Camera {
    pub right: [f32; 3],
    pub forward: [f32; 3],
    pub eye: [f32; 3],
    /// The camera counts in the model's own size.
    pub whole: bool,
    pub slope: f32,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
    pub light: f32,
    pub turn: f32,
    pub fill: f32,
    /// From where within a pixel the picture is looked at, as a part of the
    /// picture's width and height.
    pub within: [f32; 2],
}

impl Camera {
    /// Forward by right: up, in a left-handed world.
    fn up(&self) -> [f32; 3] {
        let (f, r) = (self.forward, self.right);
        [f[1] * r[2] - f[2] * r[1], f[2] * r[0] - f[0] * r[2], f[0] * r[1] - f[1] * r[0]]
    }

    /// The shader's `Look` for one draw, with the pictures that are `there` and
    /// those of them that read as linear light, for a pass of `samples`, and
    /// with the vertices' own colors where they are `colored`.
    pub fn look(&self, drawn: &Drawn, there: [bool; 5], light: [bool; 5], samples: u32, colored: bool) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(LOOK_BYTES);
        let mut put = |values: [f32; 4]| bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        let row = |[x, y, z]: [f32; 3], w: f32| [x, y, z, w];
        put(row(self.right, 2.0 * self.within[0]));
        put(row(self.up(), 2.0 * self.within[1]));
        put(row(self.forward, 0.0));
        put(row(self.eye, f32::from(u8::from(self.whole))));
        // A picture taller than wide steps back, so the sides stay in it too.
        let slope = if self.whole { self.slope / self.aspect.min(1.0) } else { self.slope };
        put([slope, self.aspect, self.near, self.far]);
        put([self.light, self.turn, self.fill, samples as f32]);
        let bits = |held: [bool; 5]| held.iter().enumerate().fold(0, |bits, (at, held)| bits | u32::from(*held) << at);
        let held = bits(there) | u32::from(colored) << 5 | bits(light) << 8;
        put([drawn.first_run, drawn.runs, held, u32::from(drawn.index.is_some())].map(f32::from_bits));
        for used in drawn.pictures {
            put(used.map_or([1.0, 1.0, 0.0, 0.0], |used| used.place));
        }
        for used in drawn.pictures {
            put([used.map_or(0.0, |used| used.turn), 0.0, 0.0, 0.0]);
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(index: u32, count: u32, material: u32, picture: Option<u32>, clear: bool) -> Part {
        let picture = picture.map(|index| Picture { index, place: [1.0, 1.0, 0.0, 0.0], turn: 0.0 });
        Part { index, count, material, clear, pictures: [picture, None, None, None, None] }
    }

    #[test]
    fn each_run_is_a_draw_by_indices_and_clear_ones_come_last() {
        let parts = [
            part(0, 6, 0, None, true),
            part(6, 3, 1, Some(4), false),
            part(9, 9, 2, None, false),
            part(18, 3, 3, Some(4), false),
            part(21, 0, 3, None, false),
        ];
        let plan = Plan::of(&parts, 21);
        assert_eq!(plan.runs, [[0, 6, 1, 0], [0, 18, 3, 0], [0, 9, 2, 0], [0, 0, 0, 0]]);
        let brief: Vec<_> = plan.draws.iter().map(|d| (d.first_run, d.runs, d.index, d.vertices, d.clear)).collect();
        let runs = [(0, Some(6), 3, false), (1, Some(18), 3, false), (2, Some(9), 9, false), (3, Some(0), 6, true)];
        assert_eq!(brief, runs.map(|(run, index, count, clear)| (run, 1, index, count, clear)));
        assert_eq!(plan.run_bytes().len(), 64);
    }

    #[test]
    fn runs_that_go_on_in_one_material_are_one_draw() {
        let parts = [part(0, 6, 1, Some(2), false), part(6, 3, 1, Some(2), false), part(9, 3, 2, Some(2), false)];
        let plan = Plan::of(&parts, 12);
        assert_eq!(plan.runs, [[0, 0, 1, 0], [0, 9, 2, 0]]);
        assert_eq!(plan.draws.iter().map(|drawn| drawn.vertices).collect::<Vec<_>>(), [9, 3]);
    }

    #[test]
    fn more_runs_than_draws_share_a_draw_by_their_pictures() {
        let parts: Vec<Part> = (0..100).map(|n| part(n * 3, 3, n, Some(n % 2), false)).collect();
        let plan = Plan::of(&parts, 300);
        let brief: Vec<_> = plan.draws.iter().map(|d| (d.first_run, d.runs, d.index, d.vertices)).collect();
        assert_eq!(brief, [(0, 50, None, 150), (50, 50, None, 150)]);
        assert_eq!(plan.runs[51], [3, 9, 3, 0]);
    }

    #[test]
    fn a_hundred_materials_each_keep_their_pictures() {
        let parts: Vec<Part> = (0..100).map(|n| part(n * 3, 3, n, Some(n), false)).collect();
        let plan = Plan::of(&parts, 300);
        assert_eq!((plan.draws.len(), plan.plain), (100, 0));
    }

    #[test]
    fn another_models_groups_are_not_used() {
        assert_eq!(Plan::of(&[part(0, 6, 0, None, false)], 9), Plan::whole(9));
        assert_eq!(Plan::of(&[], 9).draws[0].vertices, 9);
    }

    #[test]
    fn past_the_bound_the_rest_is_drawn_plain_and_every_index_once() {
        let parts: Vec<Part> = (0..5000).map(|n| part(n * 3, 3, n, Some(n), n % 2 == 1)).collect();
        let plan = Plan::of(&parts, 15000);
        assert_eq!((plan.draws.len(), plan.plain), (DRAWS, 906));
        assert_eq!(plan.draws.iter().map(|drawn| drawn.vertices).sum::<u32>(), 15000);
        assert!(plan.draws.windows(2).all(|pair| pair[0].clear <= pair[1].clear));
        let mut starts: Vec<u32> = plan.runs.iter().map(|run| run[1]).collect();
        starts.sort_unstable();
        assert_eq!(starts, (0..5000).map(|n| n * 3).collect::<Vec<_>>());
    }

    #[test]
    fn pictures_are_made_smaller_together_until_they_fit() {
        assert_eq!(fitted(&[(8192, 4096), (1, 0)], 4096, 1 << 30), [(4096, 2048), (1, 1)]);
        assert_eq!(fitted(&[(1024, 1024); 4], 4096, 4 << 20), [(512, 512); 4]);
    }

    #[test]
    fn the_look_is_as_long_as_the_shader_reads_it_and_up_is_up() {
        let camera = Camera {
            right: [1.0, 0.0, 0.0],
            forward: [0.0, 0.0, 1.0],
            eye: [0.0, 0.0, -3.0],
            whole: true,
            slope: 0.4,
            aspect: 1.5,
            near: 0.01,
            far: 100.0,
            light: 1.0,
            turn: 0.0,
            fill: 0.3,
            within: [0.25, -0.5],
        };
        assert_eq!(camera.up(), [0.0, 1.0, 0.0]);
        let look = camera.look(&Plan::whole(3).draws[0], [true, false, false, false, true], [true, false, false, false, false], 4, true);
        assert_eq!(look.len(), LOOK_BYTES);
        assert_eq!(look[104..108], (17u32 | 1 << 5 | 1 << 8).to_le_bytes());
        assert_eq!(look[108..112], 1u32.to_le_bytes(), "by its indices");
        assert_eq!(look[92..96], 4f32.to_le_bytes());
    }
}
