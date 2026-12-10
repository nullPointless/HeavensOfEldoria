//! Procedural pixel-art textures: every tile is generated deterministically
//! at startup — zero binary assets, trivially swappable later.
//!
//! All tiles are 16×16 RGBA and uploaded as layers of a texture array with
//! a CPU-generated mip chain.

use eldoria_core::Tile;

/// Tile resolution per axis.
pub const TILE_SIZE: usize = 16;

/// A deterministic per-tile RNG (xorshift).
#[derive(Clone)]
struct TileRng(u64);

impl TileRng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    fn f32(&mut self) -> f32 {
        self.next() as f32 / u32::MAX as f32
    }

    fn range(&mut self, n: u32) -> u32 {
        self.next() % n.max(1)
    }
}

/// A 16×16 RGBA canvas.
#[derive(Clone)]
struct Canvas {
    px: Vec<[u8; 4]>,
    rng: TileRng,
}

impl Canvas {
    fn new(seed: u64) -> Self {
        Self {
            px: vec![[0, 0, 0, 0]; TILE_SIZE * TILE_SIZE],
            rng: TileRng::new(seed),
        }
    }

    fn put(&mut self, x: i32, y: i32, c: [u8; 4]) {
        if (0..TILE_SIZE as i32).contains(&x) && (0..TILE_SIZE as i32).contains(&y) {
            self.px[(y * TILE_SIZE as i32 + x) as usize] = c;
        }
    }

    fn get(&self, x: i32, y: i32) -> [u8; 4] {
        self.px[(y * TILE_SIZE as i32 + x) as usize]
    }

    /// Vary a base color per pixel by ±`v` (keeps hue relationships).
    fn noise_fill(&mut self, base: [u8; 3], v: u8) {
        for y in 0..TILE_SIZE as i32 {
            for x in 0..TILE_SIZE as i32 {
                let d = (self.rng.range(v as u32 + 1) as i32 - v as i32 / 2) as i8;
                let clamp = |c: i32| (c.clamp(0, 255)) as u8;
                let c = [
                    clamp(base[0] as i32 + d as i32),
                    clamp(base[1] as i32 + d as i32),
                    clamp(base[2] as i32 + d as i32),
                    255,
                ];
                self.put(x, y, c);
            }
        }
    }

    /// Sprinkle darker speckles.
    fn speckles(&mut self, count: u32, dark: u8) {
        for _ in 0..count {
            let x = self.rng.range(16) as i32;
            let y = self.rng.range(16) as i32;
            let [r, g, b, _] = self.get(x, y);
            let f = |c: u8| c.saturating_sub(dark);
            self.put(x, y, [f(r), f(g), f(b), 255]);
        }
    }

    /// A horizontal 1px darker line.
    fn hline(&mut self, y: i32, x0: i32, x1: i32, dark: u8) {
        for x in x0..=x1 {
            let [r, g, b, _] = self.get(x, y);
            let f = |c: u8| c.saturating_sub(dark);
            self.put(x, y, [f(r), f(g), f(b), 255]);
        }
    }

    fn vline(&mut self, x: i32, y0: i32, y1: i32, dark: u8) {
        for y in y0..=y1 {
            let [r, g, b, _] = self.get(x, y);
            let f = |c: u8| c.saturating_sub(dark);
            self.put(x, y, [f(r), f(g), f(b), 255]);
        }
    }

    /// An irregular blob (used for ores, lumps).
    fn blob(&mut self, cx: i32, cy: i32, radius: f32, c: [u8; 4], jitter: u8) {
        for dy in -3..=3 {
            for dx in -3..=3 {
                let dist = ((dx * dx + dy * dy) as f32).sqrt();
                let wob = (self.rng.range(jitter as u32 + 1) as i32 - jitter as i32 / 2) as f32;
                if dist + wob <= radius {
                    let d =
                        (self.rng.range(jitter as u32 + 1) as i32 - jitter as i32 / 2) as i8;
                    let clamp = |v: i32| v.clamp(0, 255) as u8;
                    self.put(
                        cx + dx,
                        cy + dy,
                        [
                            clamp(c[0] as i32 + d as i32),
                            clamp(c[1] as i32 + d as i32),
                            clamp(c[2] as i32 + d as i32),
                            255,
                        ],
                    );
                }
            }
        }
    }

    fn data(&self) -> &[[u8; 4]] {
        &self.px
    }
}

fn stone_base(c: &mut Canvas) {
    c.noise_fill([125, 125, 125], 14);
    c.speckles(18, 22);
    // A few short cracks.
    for _ in 0..3 {
        let x = c.rng.range(13) as i32;
        let y = c.rng.range(13) as i32;
        let len = 2 + c.rng.range(3) as i32;
        for i in 0..len {
            c.hline(y + i, x + i, x + i, 26);
        }
    }
}

fn planks(c: &mut Canvas, base: [u8; 3]) {
    c.noise_fill(base, 12);
    // Board seams every 4 pixels.
    for y in [3, 7, 11, 15] {
        c.hline(y, 0, 15, 40);
    }
    // Vertical joints, staggered.
    for (i, y) in [0, 4, 8, 12].iter().enumerate() {
        let x = 3 + (i as i32 * 5 + 2) % 10;
        c.vline(x, *y, y + 3, 32);
    }
    // Grain.
    c.speckles(14, 16);
}

fn grass_top(c: &mut Canvas) {
    c.noise_fill([98, 160, 60], 22);
    c.speckles(26, 24);
    c.speckles(12, 10);
}

fn grass_side(c: &mut Canvas) {
    // Dirt base.
    c.noise_fill([134, 96, 67], 18);
    c.speckles(16, 20);
    // Green fringe with a jagged edge.
    for x in 0..16 {
        let depth = 2 + c.rng.range(3) as i32;
        for y in 0..depth {
            let d = c.rng.range(24) as i32 - 12;
            let g = (120 + d).clamp(0, 255) as u8;
            let r = (86 + d / 2).clamp(0, 255) as u8;
            let b = (44 + d / 2).clamp(0, 255) as u8;
            c.put(x, y, [r, g, b, 255]);
        }
    }
}

fn log_top(c: &mut Canvas) {
    c.noise_fill([176, 142, 92], 10);
    // Concentric rings.
    for r in [6, 4, 2] {
        for a in 0..64 {
            let t = a as f32 / 64.0 * std::f32::consts::TAU;
            let x = 7.5 + r as f32 * t.cos();
            let y = 7.5 + r as f32 * t.sin();
            c.put(x as i32, y as i32, [120, 88, 52, 255]);
        }
    }
    // Center dot.
    c.blob(8, 8, 1.4, [96, 68, 40, 255], 8);
}

fn leaves(c: &mut Canvas) {
    for y in 0..16 {
        for x in 0..16 {
            if c.rng.f32() < 0.16 {
                continue; // hole
            }
            let d = c.rng.range(30) as i32;
            let g = (96 + d).clamp(0, 255) as u8;
            c.put(x, y, [30, g, 30, 255]);
        }
    }
    // A few bright highlights.
    c.speckles(10, 0);
    for _ in 0..10 {
        let x = c.rng.range(16) as i32;
        let y = c.rng.range(16) as i32;
        if c.get(x, y)[3] > 0 {
            c.put(x, y, [58, 150, 58, 255]);
        }
    }
}

fn water(c: &mut Canvas) {
    c.noise_fill([52, 100, 205], 10);
    // Horizontal wave lines.
    for y in [2, 7, 12] {
        for x in 0..16 {
            if c.rng.f32() < 0.65 {
                c.put(x, y, [88, 140, 235, 255]);
            }
        }
    }
}

fn tool_icon(c: &mut Canvas, head: [u8; 3], kind: char) {
    let head = [head[0], head[1], head[2], 255u8];
    for i in 0..9 {
        let x = 3 + i;
        let y = 12 - i;
        c.put(x, y, [104, 74, 44, 255]);
        c.put(x + 1, y, [88, 60, 34, 255]);
    }
    match kind {
        'p' => {
            // Pickaxe head: an arc across the top-left.
            c.put(7, 2, head);
            c.put(8, 2, head);
            c.put(9, 2, head);
            c.put(6, 3, head);
            c.put(10, 3, head);
            c.put(5, 4, head);
            c.put(11, 5, head);
            c.put(4, 5, head);
        }
        'a' => {
            // Axe head: L block at the upper end.
            for dy in 0..4 {
                for dx in 0..3 {
                    c.put(10 + dx, 2 + dy, head);
                }
            }
            c.put(9, 3, head);
        }
        's' => {
            // Shovel head: small blade at the top.
            c.put(12, 2, head);
            c.put(13, 2, head);
            c.put(12, 3, head);
            c.put(13, 3, head);
            c.put(12, 4, head);
            c.put(11, 3, head);
        }
        _ => {}
    }
}

fn flower(c: &mut Canvas, petal: [u8; 3], center: [u8; 3], tall: bool) {
    let petal = [petal[0], petal[1], petal[2], 255u8];
    let center = [center[0], center[1], center[2], 255u8];
    let stem_top = if tall { 6 } else { 8 };
    // Stem.
    for y in stem_top..15 {
        c.put(7, y, [62, 118, 44, 255]);
    }
    c.put(8, stem_top + 2, [80, 140, 56, 255]);
    // Petals.
    let bloom = if tall { 4 } else { 6 };
    c.blob(7, bloom, 2.2, petal, 14);
    c.put(7, bloom, center);
    c.put(8, bloom, center);
}

fn tall_grass(c: &mut Canvas) {
    for _ in 0..7 {
        let x = 1 + c.rng.range(13) as i32;
        let height = 5 + c.rng.range(8) as i32;
        let lean = c.rng.range(3) as i32 - 1;
        let green = 100 + c.rng.range(60) as u8;
        for i in 0..height {
            c.put(x + (i / 4) * lean, 15 - i, [50, green, 36, 255]);
        }
    }
}

fn fern(c: &mut Canvas) {
    // A fern frond: several arching blades from a rooted base.
    for _ in 0..5 {
        let base_x = 6 + c.rng.range(4) as i32;
        let height = 7 + c.rng.range(6) as i32;
        let lean = c.rng.range(3) as i32 - 1;
        let green = 92 + c.rng.range(46) as u8;
        for i in 0..height {
            let x = base_x + (i * lean) / 4;
            // Fronds are wider near the middle of each blade.
            let thick = if i > 1 && i < height - 2 { 1 } else { 0 };
            c.put(x, 15 - i, [44, green, 34, 255]);
            if thick > 0 {
                c.put(x + 1, 15 - i, [38, green - 12, 28, 255]);
                c.put(x - 1, 15 - i, [50, green + 6, 40, 255]);
            }
        }
    }
}
fn torch(c: &mut Canvas) {
    // Stick.
    for y in 6..15 {
        c.put(7, y, [110, 78, 46, 255]);
        c.put(8, y, [92, 62, 34, 255]);
    }
    // Coal tip.
    c.put(7, 4, [255, 216, 96, 255]);
    c.put(8, 4, [255, 216, 96, 255]);
    c.put(7, 5, [244, 156, 52, 255]);
    c.put(8, 5, [244, 156, 52, 255]);
    c.put(7, 3, [255, 160, 60, 255]);
    c.put(8, 3, [255, 160, 60, 255]);
}

/// Generate one tile's pixels.
fn generate_tile(tile: Tile) -> [[u8; 4]; TILE_SIZE * TILE_SIZE] {
    let mut c = Canvas::new(0x5EED_0000 + tile.layer() as u64);
    match tile {
        Tile::GrassTop => grass_top(&mut c),
        Tile::GrassSide => grass_side(&mut c),
        Tile::Dirt => {
            c.noise_fill([134, 96, 67], 20);
            c.speckles(22, 22);
        }
        Tile::Stone => stone_base(&mut c),
        Tile::Cobblestone => {
            c.noise_fill([96, 96, 96], 10);
            // Rounded stones.
            for _ in 0..7 {
                let x = 1 + c.rng.range(13) as i32;
                let y = 1 + c.rng.range(13) as i32;
                c.blob(x, y, 2.6, [138, 138, 138, 255], 22);
            }
            c.speckles(10, 18);
        }
        Tile::Sand => {
            c.noise_fill([219, 207, 163], 12);
            c.speckles(10, 14);
        }
        Tile::Bedrock => {
            c.noise_fill([58, 58, 58], 30);
            c.speckles(26, 26);
        }
        Tile::OakLogSide => {
            // Vertical bark stripes.
            for x in 0..16 {
                let dark = c.rng.f32() < 0.4;
                let base = if dark { [86, 62, 38] } else { [112, 84, 50] };
                for y in 0..16 {
                    let d = c.rng.range(16) as i32 - 8;
                    let cl = |v: i32| v.clamp(0, 255) as u8;
                    c.put(
                        x,
                        y,
                        [cl(base[0] + d), cl(base[1] + d), cl(base[2] + d), 255],
                    );
                }
            }
        }
        Tile::OakLogTop => log_top(&mut c),
        Tile::OakLeaves => leaves(&mut c),
        Tile::OakPlanks => planks(&mut c, [158, 122, 74]),
        Tile::CraftingTableTop => {
            planks(&mut c, [158, 122, 74]);
            // Tool-grid border.
            c.hline(0, 0, 15, 60);
            c.hline(15, 0, 15, 60);
            for x in 0..16 {
                c.vline(x, 0, 0, 0);
            }
            c.vline(0, 0, 15, 60);
            c.vline(15, 0, 15, 60);
            c.hline(7, 3, 11, 50);
            c.vline(7, 3, 11, 50);
        }
        Tile::CraftingTableSide => {
            planks(&mut c, [146, 110, 66]);
            // Saw + hammer marks.
            c.hline(3, 3, 7, 70);
            c.hline(4, 3, 7, 70);
            c.blob(11, 4, 1.8, [70, 70, 74, 255], 10);
            c.vline(11, 5, 9, 60);
        }
        Tile::CoalOre => {
            stone_base(&mut c);
            c.blob(4, 5, 2.4, [38, 38, 40, 255], 12);
            c.blob(11, 9, 2.6, [30, 30, 32, 255], 10);
            c.blob(9, 3, 1.8, [46, 46, 50, 255], 8);
        }
        Tile::IronOre => {
            stone_base(&mut c);
            c.blob(4, 5, 2.4, [216, 175, 147, 255], 16);
            c.blob(11, 9, 2.4, [206, 164, 140, 255], 14);
            c.blob(9, 3, 1.8, [226, 186, 158, 255], 10);
        }
        Tile::Water => water(&mut c),
        Tile::Torch => torch(&mut c),
        Tile::TallGrass => tall_grass(&mut c),
        Tile::Fern => fern(&mut c),
        Tile::Poppy => flower(&mut c, [200, 42, 42], [40, 30, 30], false),
        Tile::Dandelion => flower(&mut c, [238, 210, 60], [220, 170, 40], false),
        Tile::AzureBluet => flower(&mut c, [235, 240, 244], [246, 210, 90], true),
        Tile::Cornflower => flower(&mut c, [72, 96, 200], [58, 48, 130], true),
        Tile::OxeyeDaisy => flower(&mut c, [238, 236, 228], [246, 214, 66], false),
        Tile::Stick => {
            for i in 0..9 {
                c.put(3 + i, 12 - i, [110, 78, 46, 255]);
                c.put(4 + i, 12 - i, [90, 62, 36, 255]);
            }
        }
        Tile::CoalIcon => {
            c.blob(8, 8, 4.2, [40, 40, 44, 255], 14);
            c.put(6, 6, [78, 78, 84, 255]);
        }
        Tile::RawIronIcon => {
            c.blob(8, 8, 4.2, [216, 175, 147, 255], 16);
            c.put(6, 6, [235, 205, 180, 255]);
        }
        Tile::WoodenPickaxe => tool_icon(&mut c, [158, 122, 74], 'p'),
        Tile::StonePickaxe => tool_icon(&mut c, [126, 126, 126], 'p'),
        Tile::WoodenAxe => tool_icon(&mut c, [158, 122, 74], 'a'),
        Tile::StoneAxe => tool_icon(&mut c, [126, 126, 126], 'a'),
        Tile::WoodenShovel => tool_icon(&mut c, [158, 122, 74], 's'),
        Tile::StoneShovel => tool_icon(&mut c, [126, 126, 126], 's'),
    }
    c.data().try_into().expect("tile size")
}

/// Generate every tile as RGBA pixels.
pub fn generate_all_tiles() -> Vec<[[u8; 4]; TILE_SIZE * TILE_SIZE]> {
    Tile::ALL.iter().map(|t| generate_tile(*t)).collect()
}

/// CPU box-filter mip chain: level 0 is the full tile, then 8, 4, 2, 1.
pub fn generate_mips(tiles: &[[[u8; 4]; TILE_SIZE * TILE_SIZE]]) -> Vec<Vec<[u8; 4]>> {
    let mut mips = Vec::with_capacity(5);
    let mut current: Vec<[u8; 4]> = tiles.iter().flatten().copied().collect();
    let (mut w, mut h) = (TILE_SIZE, TILE_SIZE);
    mips.push(current.clone());
    while w > 1 && h > 1 {
        let (nw, nh) = (w / 2, h / 2);
        let mut next = Vec::with_capacity(tiles.len() * nw * nh);
        for tile in current.chunks(w * h) {
            for y in 0..nh {
                for x in 0..nw {
                    let i = y * 2 * w + x * 2;
                    let a = tile[i];
                    let b = tile[i + 1];
                    let c = tile[i + w];
                    let d = tile[i + w + 1];
                    let avg = |q: [u8; 4], e: [u8; 4], r: [u8; 4], s: [u8; 4]| {
                        let mix = |k: usize| {
                            ((q[k] as u32 + e[k] as u32 + r[k] as u32 + s[k] as u32) / 4) as u8
                        };
                        // Alpha cutout stays hard so leaves don't fade.
                        let alpha = if u32::from(q[3])
                            + u32::from(e[3])
                            + u32::from(r[3])
                            + u32::from(s[3])
                            > 2 * 255
                        {
                            255
                        } else {
                            0
                        };
                        [mix(0), mix(1), mix(2), alpha]
                    };
                    next.push(avg(a, b, c, d));
                }
            }
        }
        current = next;
        mips.push(current.clone());
        w = nw;
        h = nh;
    }
    // Flatten: mips[level] is a contiguous array over all tiles.
    mips
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_tiles_have_the_right_shape_and_opaque_content() {
        let tiles = generate_all_tiles();
        assert_eq!(tiles.len(), Tile::ALL.len());
        for (i, t) in tiles.iter().enumerate() {
            assert_eq!(t.len(), TILE_SIZE * TILE_SIZE, "tile {i}");
        }
        // A few known-opaque tiles must be fully opaque.
        for tile in [
            Tile::Stone,
            Tile::Dirt,
            Tile::GrassTop,
            Tile::Sand,
            Tile::OakPlanks,
        ] {
            let px = &tiles[tile.layer() as usize];
            assert!(
                px.iter().all(|p| p[3] == 255),
                "{tile:?} must be fully opaque"
            );
        }
        // Cutout tiles must contain transparency.
        for tile in [
            Tile::OakLeaves,
            Tile::Torch,
            Tile::TallGrass,
            Tile::Fern,
            Tile::Poppy,
            Tile::AzureBluet,
            Tile::Cornflower,
            Tile::OxeyeDaisy,
        ] {
            let px = &tiles[tile.layer() as usize];
            assert!(
                px.iter().any(|p| p[3] == 0),
                "{tile:?} must contain transparent pixels"
            );
            assert!(
                px.iter().any(|p| p[3] == 255),
                "{tile:?} must contain solid pixels"
            );
        }
    }

    #[test]
    fn generation_is_deterministic() {
        let a = generate_all_tiles();
        let b = generate_all_tiles();
        assert_eq!(a.len(), b.len());
        for (ta, tb) in a.iter().zip(b.iter()) {
            assert_eq!(ta, tb);
        }
    }

    #[test]
    fn mips_have_correct_dimensions() {
        let tiles = generate_all_tiles();
        let mips = generate_mips(&tiles);
        assert_eq!(mips.len(), 5); // 16, 8, 4, 2, 1
        let n = tiles.len();
        assert_eq!(mips[0].len(), n * 16 * 16);
        assert_eq!(mips[1].len(), n * 8 * 8);
        assert_eq!(mips[2].len(), n * 4 * 4);
        assert_eq!(mips[3].len(), n * 2 * 2);
        assert_eq!(mips[4].len(), n);
    }
}
