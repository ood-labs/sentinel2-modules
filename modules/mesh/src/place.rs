//! How the node stands a model: its scale, the axis that is up in its file,
//! its faces turned over and its normals made new. The host's copy of the
//! file stays as it was read; the node's own buffers are changed on the card
//! before they go onto the cable.

/// Invocations a workgroup holds, and the most groups to a side.
const GROUP: u64 = 64;
const SIDE: u64 = 65_535;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub scale: f32,
    pub z_up: bool,
    pub over: bool,
    pub normals: bool,
}

impl Default for Place {
    fn default() -> Self {
        Self { scale: 1.0, z_up: false, over: false, normals: false }
    }
}

impl Place {
    /// As the file has it, so no pass runs.
    pub fn plain(&self) -> bool {
        *self == Self::default()
    }

    /// The shader's `Place` for `count` of what a pass goes over.
    pub fn bytes(&self, count: u64) -> Vec<u8> {
        let flags = u32::from(self.z_up) | u32::from(self.over) << 1 | u32::from(self.normals) << 2;
        let words = [self.scale.to_bits(), flags, u32::try_from(count).unwrap_or(u32::MAX), 0];
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    pub fn point(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let turned = if self.z_up { [x, -z, y] } else { [x, y, z] };
        turned.map(|lane| lane * self.scale)
    }

    /// A box between two corners, its corners again low and high.
    pub fn bounds(&self, low: [f32; 3], high: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        let (a, b) = (self.point(low), self.point(high));
        (std::array::from_fn(|axis| a[axis].min(b[axis])), std::array::from_fn(|axis| a[axis].max(b[axis])))
    }

    /// An object's sixteen numbers, column after column.
    pub fn transform(&self, held: &[f32]) -> Vec<f32> {
        let column = |column: &[f32]| match *column {
            [x, y, z, w] => {
                let [x, y, z] = self.point([x, y, z]);
                [x, y, z, w]
            }
            _ => [0.0; 4],
        };
        held.chunks(4).flat_map(column).collect()
    }
}

/// The workgroups that go over `count`, in as many rows as it takes.
pub fn workgroups(count: u64) -> (u32, u32) {
    let groups = count.div_ceil(GROUP).max(1);
    (groups.min(SIDE) as u32, groups.div_ceil(SIDE) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_z_up_stands_and_its_box_stays_a_box() {
        let place = Place { scale: 2.0, z_up: true, ..Default::default() };
        // Up in such a file is its Z, which the form holds the other way.
        assert_eq!(place.point([0.0, 0.0, -1.0]), [0.0, 2.0, 0.0]);
        assert_eq!(place.bounds([0.0, 0.0, -3.0], [1.0, 2.0, 0.0]), ([0.0, 0.0, 0.0], [2.0, 6.0, 4.0]));
        let mut still = vec![0.0; 16];
        for at in 0..4 {
            still[at * 5] = 1.0;
        }
        still[12..15].copy_from_slice(&[1.0, 2.0, 3.0]);
        let moved = place.transform(&still);
        assert_eq!(moved[12..16], [2.0, -6.0, 4.0, 1.0]);
        assert_eq!(moved[..4], [2.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn every_vertex_of_a_large_model_is_gone_over() {
        assert_eq!(workgroups(1), (1, 1));
        assert_eq!(workgroups(64 * 65_535), (65_535, 1));
        assert_eq!(workgroups(64 * 65_535 + 1), (65_535, 2));
        assert!(Place::default().plain());
        assert_eq!(Place { normals: true, over: true, ..Default::default() }.bytes(7)[4..12], [6, 0, 0, 0, 7, 0, 0, 0]);
    }
}
