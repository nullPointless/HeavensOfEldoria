//! Procedural pixel-art textures: every tile is generated deterministically
//! at startup — zero binary assets, trivially swappable later.
//!
//! All tiles are 16×16 RGBA and uploaded as layers of a texture array with
//! a CPU-generated mip chain.
//!
//! The look targets classic voxel-game pixel art: each material has a
//! small *shade palette*, and pixels pick shades through low-frequency
//! value noise (clustered blotches with a light dithering hash) instead of
//! uniform per-pixel noise. That clustering is what separates "noisy" from
//! "textured".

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

/// Smooth 0..1 value noise on a coarse grid, bilinear-interpolated — the
/// clustering engine behind every tile's shading.
#[derive(Clone)]
struct ValueNoise {
    grid: [f32; 9 * 9],
    scale: f32,
}

impl ValueNoise {
    /// Noise with cells `scale` pixels wide (seeded per tile).
    fn new(rng: &mut TileRng, scale: f32) -> Self {
        let mut grid = [0.0f32; 81];
        for g in grid.iter_mut() {
            *g = rng.f32();
        }
        Self { grid, scale }
    }

    fn at(&self, x: f32, y: f32) -> f32 {
        let fx = x / self.scale;
        let fy = y / self.scale;
        let ix = fx.floor() as usize;
        let iy = fy.floor() as usize;
        let tx = fx - fx.floor();
        let ty = fy - fy.floor();
        let sx = tx * tx * (3.0 - 2.0 * tx);
        let sy = ty * ty * (3.0 - 2.0 * ty);
        let g = |ix: usize, iy: usize| self.grid[(iy.min(8)) * 9 + ix.min(8)];
        let a = g(ix, iy) + (g(ix + 1, iy) - g(ix, iy)) * sx;
        let b = g(ix, iy + 1) + (g(ix + 1, iy + 1) - g(ix, iy + 1)) * sx;
        a + (b - a) * sy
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

    /// Clustered palette fill: shades are picked by low-frequency noise
    /// (organic blotches) with a light dither so banding breaks up.
    /// `weights` tune how often each shade appears.
    fn fill_shades(&mut self, shades: &[[u8; 3]], weights: &[f32], noise_scale: f32) {
        let noise = ValueNoise::new(&mut self.rng, noise_scale);
        let total: f32 = weights.iter().sum();
        for y in 0..TILE_SIZE as i32 {
            for x in 0..TILE_SIZE as i32 {
                let n = noise.at(x as f32 + 0.5, y as f32 + 0.5) * 0.85 + self.rng.f32() * 0.15;
                let mut pick = n.clamp(0.0, 0.999) * total;
                let mut shade = shades[0];
                for (i, w) in weights.iter().enumerate() {
                    pick -= w;
                    if pick <= 0.0 {
                        shade = shades[i];
                        break;
                    }
                }
                self.put(x, y, [shade[0], shade[1], shade[2], 255]);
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

    /// Sprinkle lighter speckles.
    fn highlights(&mut self, count: u32, add: u8) {
        for _ in 0..count {
            let x = self.rng.range(16) as i32;
            let y = self.rng.range(16) as i32;
            let [r, g, b, _] = self.get(x, y);
            let f = |c: u8| c.saturating_add(add);
            self.put(x, y, [f(r), f(g), f(b), 255]);
        }
    }

    /// A horizontal run of darkened pixels.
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

    /// A single pixel brightened or darkened by a delta.
    fn shade_px(&mut self, x: i32, y: i32, d: i32) {
        let [r, g, b, _] = self.get(x, y);
        let cl = |v: i32| v.clamp(0, 255) as u8;
        self.put(
            x,
            y,
            [cl(r as i32 + d), cl(g as i32 + d), cl(b as i32 + d), 255],
        );
    }

    /// An irregular blob (used for ores, lumps).
    fn blob(&mut self, cx: i32, cy: i32, radius: f32, c: [u8; 4], jitter: u8) {
        for dy in -4..=4 {
            for dx in -4..=4 {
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

    /// A diamond-shaped crystal cluster, the classic ore marking: a 3-5
    /// pixel diamond with a bright upper-left facet.
    fn crystal(&mut self, cx: i32, cy: i32, c: [u8; 3], bright: [u8; 3]) {
        let put = |x: i32, y: i32, col: [u8; 3], s: &mut Self| {
            s.put(x, y, [col[0], col[1], col[2], 255]);
        };
        put(cx, cy - 1, c, self);
        put(cx - 1, cy, c, self);
        put(cx + 1, cy, c, self);
        put(cx, cy + 1, c, self);
        put(cx, cy, bright, self);
        // Facet: upper-left neighbor gets a mid tone.
        let mid = [
            ((c[0] as u16 + bright[0] as u16) / 2) as u8,
            ((c[1] as u16 + bright[1] as u16) / 2) as u8,
            ((c[2] as u16 + bright[2] as u16) / 2) as u8,
        ];
        let _ = mid;
        put(cx - 1, cy - 1, bright, self);
    }

    fn data(&self) -> &[[u8; 4]] {
        &self.px
    }
}

// ---------------------------------------------------------------------------
// Classic voxel palettes.
// ---------------------------------------------------------------------------

const DIRT_SHADES: [[u8; 3]; 4] =
    [[121, 85, 58], [134, 96, 67], [144, 105, 75], [155, 116, 84]];
const STONE_SHADES: [[u8; 3]; 4] = [
    [110, 110, 110],
    [122, 122, 122],
    [130, 130, 130],
    [141, 141, 141],
];
const SAND_SHADES: [[u8; 3]; 3] = [[210, 197, 152], [219, 207, 163], [228, 217, 175]];
const GRASS_GREENS: [[u8; 3]; 4] =
    [[88, 148, 54], [98, 160, 60], [106, 170, 66], [114, 180, 72]];
const PLANK_SHADES: [[u8; 3]; 3] = [[148, 116, 69], [160, 127, 77], [170, 136, 84]];

fn grass_top(c: &mut Canvas) {
    c.fill_shades(&GRASS_GREENS, &[0.2, 0.35, 0.3, 0.15], 3.2);
    // A few bright blade tips.
    c.highlights(10, 14);
    c.speckles(8, 16);
}

fn grass_side(c: &mut Canvas) {
    // Dirt base with clustered shading.
    c.fill_shades(&DIRT_SHADES, &[0.25, 0.35, 0.25, 0.15], 2.6);
    c.speckles(14, 18);
    c.highlights(6, 10);
    // Green fringe: 2-4 rows with a jagged edge, like a grass block side.
    for x in 0..16 {
        let depth = 2 + c.rng.range(3) as i32;
        for y in 0..depth {
            let shade = GRASS_GREENS[(y + (c.rng.range(2) as i32)).clamp(0, 3) as usize];
            c.put(x, y, [shade[0], shade[1], shade[2], 255]);
        }
        // A slightly darker green where the fringe hangs lowest.
        if depth > 3 {
            let [r, g, b, _] = c.get(x, depth - 1);
            c.put(
                x,
                depth - 1,
                [
                    r.saturating_sub(24),
                    g.saturating_sub(24),
                    b.saturating_sub(16),
                    255,
                ],
            );
        }
    }
}

fn dirt(c: &mut Canvas) {
    c.fill_shades(&DIRT_SHADES, &[0.22, 0.34, 0.28, 0.16], 2.6);
    c.speckles(16, 20);
    c.highlights(6, 10);
    // A couple of small buried pebbles.
    for _ in 0..2 {
        let x = 2 + c.rng.range(12) as i32;
        let y = 2 + c.rng.range(12) as i32;
        let [r, g, b, _] = c.get(x, y);
        c.put(
            x,
            y,
            [
                r.saturating_add(34),
                g.saturating_add(30),
                b.saturating_add(26),
                255,
            ],
        );
        c.shade_px(x + 1, y, -16);
    }
}

fn stone_base(c: &mut Canvas) {
    c.fill_shades(&STONE_SHADES, &[0.3, 0.32, 0.22, 0.16], 3.8);
    // The characteristic darker blotches.
    c.speckles(20, 22);
    c.highlights(8, 12);
    // Short diagonal cracks.
    for _ in 0..3 {
        let x = c.rng.range(13) as i32;
        let y = c.rng.range(13) as i32;
        let len = 2 + c.rng.range(3) as i32;
        for i in 0..len {
            c.shade_px(x + i, y + i, -26);
        }
    }
}

fn cobblestone(c: &mut Canvas) {
    // Dark mortar base.
    for y in 0..16 {
        for x in 0..16 {
            c.put(x, y, [72, 72, 72, 255]);
        }
    }
    // Rounded stones in two sizes, shaded light-top / dark-bottom.
    let stones = [
        (3, 3, 3),
        (11, 2, 3),
        (2, 10, 2),
        (8, 8, 3),
        (13, 11, 2),
        (7, 14, 2),
        (14, 6, 2),
    ];
    for &(x, y, r) in &stones {
        for dy in -3..=3 {
            for dx in -3..=3 {
                let dist = ((dx * dx + dy * dy) as f32).sqrt();
                if dist <= r as f32 + 0.4 {
                    let tone = 118 + c.rng.range(26) as u8;
                    let top = dy < -1 && dist < r as f32 - 0.6;
                    let bottom = dy > 0 && dist > r as f32 - 1.4;
                    let v = if top {
                        tone.saturating_add(18)
                    } else if bottom {
                        tone.saturating_sub(26)
                    } else {
                        tone
                    };
                    c.put(x + dx, y + dy, [v, v, v, 255]);
                }
            }
        }
    }
    c.speckles(8, 16);
}

fn sand(c: &mut Canvas) {
    c.fill_shades(&SAND_SHADES, &[0.3, 0.42, 0.28], 3.4);
    // Subtle wind ripples.
    for y in [4, 9, 13] {
        for x in 0..16 {
            if (x + y) % 3 == 0 {
                c.shade_px(x, y + ((x / 5) % 2), -12);
            }
        }
    }
    c.speckles(8, 12);
    c.highlights(6, 8);
}

fn bedrock(c: &mut Canvas) {
    let shades = [[36, 36, 36], [62, 62, 62], [88, 88, 88], [110, 110, 110]];
    c.fill_shades(&shades, &[0.3, 0.3, 0.25, 0.15], 5.0);
    c.speckles(18, 26);
    c.highlights(10, 18);
}

fn oak_log_side(c: &mut Canvas) {
    // Bark: vertical ridges of two tones, clustered.
    let bark_dark: [u8; 3] = [76, 58, 35];
    let bark_mid: [u8; 3] = [92, 70, 42];
    let bark_light: [u8; 3] = [106, 82, 50];
    for x in 0..16 {
        let ridge = c.rng.f32();
        let base = if ridge < 0.35 {
            bark_dark
        } else if ridge < 0.75 {
            bark_mid
        } else {
            bark_light
        };
        for y in 0..16 {
            let d = c.rng.range(14) as i32 - 7;
            let cl = |v: i32| v.clamp(0, 255) as u8;
            c.put(
                x,
                y,
                [
                    cl(base[0] as i32 + d),
                    cl(base[1] as i32 + d),
                    cl(base[2] as i32 + d),
                    255,
                ],
            );
        }
    }
    // Deep ridge seams and a knot.
    for x in [2, 7, 12] {
        c.vline(x, 0, 15, 30);
    }
    c.blob(5, 9, 1.4, [58, 42, 26, 255], 6);
}

fn log_top(c: &mut Canvas) {
    let wood: [u8; 3] = [151, 120, 73];
    for y in 0..16 {
        for x in 0..16 {
            let d = c.rng.range(12) as i32 - 6;
            let cl = |v: i32| v.clamp(0, 255) as u8;
            c.put(
                x,
                y,
                [
                    cl(wood[0] as i32 + d),
                    cl(wood[1] as i32 + d),
                    cl(wood[2] as i32 + d),
                    255,
                ],
            );
        }
    }
    // Bark border, then concentric rings.
    for i in 0..16 {
        for j in 0..16 {
            let on_edge = i == 0 || i == 15 || j == 0 || j == 15;
            if on_edge {
                let d = c.rng.range(14) as i32 - 7;
                let cl = |v: i32| v.clamp(0, 255) as u8;
                c.put(i, j, [cl(96 + d), cl(74 + d), cl(45 + d), 255]);
            }
        }
    }
    for r in [5, 3, 1] {
        for a in 0..64 {
            let t = a as f32 / 64.0 * std::f32::consts::TAU;
            let x = 7.5 + r as f32 * t.cos();
            let y = 7.5 + r as f32 * t.sin();
            c.put(x as i32, y as i32, [112, 86, 52, 255]);
        }
    }
    c.blob(8, 8, 1.4, [92, 68, 40, 255], 8);
}

fn leaves(c: &mut Canvas) {
    let leaf_darks: [[u8; 3]; 2] = [[38, 96, 28], [48, 118, 34]];
    let leaf_mids: [[u8; 3]; 2] = [[60, 138, 40], [70, 150, 46]];
    let all = [leaf_darks[0], leaf_darks[1], leaf_mids[0], leaf_mids[1]];
    c.fill_shades(&all, &[0.24, 0.28, 0.28, 0.2], 2.2);
    // Holes: carve transparency in clumps so light passes believably.
    let noise = ValueNoise::new(&mut c.rng, 3.0);
    for y in 0..16 {
        for x in 0..16 {
            let n = noise.at(x as f32, y as f32 + 0.5) * 0.7 + c.rng.f32() * 0.3;
            if n < 0.16 {
                c.put(x, y, [0, 0, 0, 0]);
            }
        }
    }
    // Bright leaf highlights, only where solid.
    for _ in 0..12 {
        let x = c.rng.range(16) as i32;
        let y = c.rng.range(16) as i32;
        if c.get(x, y)[3] > 0 {
            c.put(x, y, [88, 168, 56, 255]);
        }
    }
}

fn planks(c: &mut Canvas, base_shift: i32) {
    let shades: Vec<[u8; 3]> = PLANK_SHADES
        .iter()
        .map(|s| {
            [
                (s[0] as i32 + base_shift).clamp(0, 255) as u8,
                (s[1] as i32 + base_shift).clamp(0, 255) as u8,
                (s[2] as i32 + base_shift).clamp(0, 255) as u8,
            ]
        })
        .collect();
    c.fill_shades(&shades, &[0.3, 0.42, 0.28], 4.0);
    // Board seams every 4 rows.
    for y in [3, 7, 11, 15] {
        c.hline(y, 0, 15, 42);
        c.hline(y - 1, 0, 15, 14);
    }
    // Staggered vertical joints.
    for (i, y) in [0, 4, 8, 12].iter().enumerate() {
        let x = 3 + (i as i32 * 5 + 2) % 10;
        c.vline(x, *y, y + 3, 34);
    }
    // Long grain streaks.
    for _ in 0..6 {
        let y = c.rng.range(16) as i32;
        let x0 = c.rng.range(10) as i32;
        let len = 3 + c.rng.range(5) as i32;
        for i in 0..len {
            c.shade_px(x0 + i, y, -10);
        }
    }
}

fn water(c: &mut Canvas) {
    // Shader-pack teal, not cobalt: the fresnel sky reflection and sun
    // glitter in water.wgsl ride on top of this base.
    let shades = [[22, 82, 128], [28, 94, 140], [34, 106, 152]];
    c.fill_shades(&shades, &[0.35, 0.42, 0.23], 4.5);
    // Soft horizontal wave lines.
    for y in [2, 7, 12] {
        for x in 0..16 {
            if c.rng.f32() < 0.6 {
                c.put(x, y, [72, 140, 176, 255]);
            }
        }
        if c.rng.f32() < 0.5 {
            c.hline((y + 1).min(15), 0, 15, 12);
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
            for dy in 0..4 {
                for dx in 0..3 {
                    c.put(10 + dx, 2 + dy, head);
                }
            }
            c.put(9, 3, head);
        }
        's' => {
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
    for y in stem_top..15 {
        c.put(7, y, [62, 118, 44, 255]);
    }
    c.put(8, stem_top + 2, [80, 140, 56, 255]);
    let bloom = if tall { 4 } else { 6 };
    c.blob(7, bloom, 2.2, petal, 14);
    c.put(7, bloom, center);
    c.put(8, bloom, center);
}

fn tall_grass(c: &mut Canvas) {
    // A dense tuft: blades of varying height and lean, two green tones.
    for _ in 0..9 {
        let x = 1 + c.rng.range(14) as i32;
        let height = 5 + c.rng.range(9) as i32;
        let lean = c.rng.range(3) as i32 - 1;
        let bright = c.rng.f32() < 0.4;
        let (r, g, b) = if bright { (78, 150, 50) } else { (56, 122, 38) };
        for i in 0..height {
            c.put(x + (i / 4) * lean, 15 - i, [r, g, b, 255]);
        }
        // A bright tip now and then.
        if bright && height > 7 {
            c.put(
                x + ((height - 1) / 4) * lean,
                15 - height + 1,
                [104, 176, 66, 255],
            );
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
            let thick = i > 1 && i < height - 2;
            c.put(x, 15 - i, [44, green, 34, 255]);
            if thick {
                c.put(x + 1, 15 - i, [38, green.saturating_sub(12), 28, 255]);
                c.put(x - 1, 15 - i, [50, green.saturating_add(6), 40, 255]);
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
    // Coal tip with a hot core.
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
        Tile::Dirt => dirt(&mut c),
        Tile::Stone => stone_base(&mut c),
        Tile::Cobblestone => cobblestone(&mut c),
        Tile::Sand => sand(&mut c),
        Tile::Bedrock => bedrock(&mut c),
        Tile::OakLogSide => oak_log_side(&mut c),
        Tile::OakLogTop => log_top(&mut c),
        Tile::OakLeaves => leaves(&mut c),
        Tile::OakPlanks => planks(&mut c, 0),
        Tile::CraftingTableTop => {
            planks(&mut c, 6);
            // Tool-grid border and cross.
            c.hline(0, 0, 15, 60);
            c.hline(15, 0, 15, 60);
            c.vline(0, 0, 15, 60);
            c.vline(15, 0, 15, 60);
            c.hline(7, 3, 11, 50);
            c.vline(7, 3, 11, 50);
        }
        Tile::CraftingTableSide => {
            planks(&mut c, -8);
            // Saw + hammer marks.
            c.hline(3, 3, 7, 70);
            c.hline(4, 3, 7, 70);
            c.blob(11, 4, 1.8, [70, 70, 74, 255], 10);
            c.vline(11, 5, 9, 60);
        }
        Tile::CoalOre => {
            stone_base(&mut c);
            let spots = [(4, 5), (11, 9), (9, 3), (13, 13)];
            for &(x, y) in &spots {
                c.crystal(x, y, [32, 32, 36], [64, 64, 70]);
            }
        }
        Tile::IronOre => {
            stone_base(&mut c);
            let spots = [(4, 5), (11, 9), (9, 3), (13, 13)];
            for &(x, y) in &spots {
                c.crystal(x, y, [200, 154, 128], [232, 196, 168]);
            }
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
            c.crystal(7, 7, [30, 30, 34], [78, 78, 84]);
            c.crystal(10, 10, [30, 30, 34], [70, 70, 76]);
        }
        Tile::RawIronIcon => {
            c.blob(8, 8, 4.2, [216, 175, 147, 255], 16);
            c.crystal(7, 7, [200, 158, 132], [235, 205, 180]);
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
    fn grass_side_is_green_on_top_dirt_below() {
        let tiles = generate_all_tiles();
        let px = &tiles[Tile::GrassSide.layer() as usize];
        let green = |p: [u8; 4]| p[1] as i32 > p[0] as i32 + 12;
        // The fringe always covers the top two rows; row 3 is the jagged edge.
        let top_green = (0..2).all(|y| (0..16).all(|x| green(px[y * 16 + x])));
        let mid_transition = (3..6).any(|y| (0..16).any(|x| green(px[y * 16 + x])));
        let bottom_brown = (10..16).all(|y| (0..16).all(|x| !green(px[y * 16 + x])));
        assert!(top_green, "fringe must cover the top rows");
        assert!(mid_transition, "the jagged fringe edge must reach row 4-6");
        assert!(bottom_brown, "the lower half stays dirt");
    }

    #[test]
    fn ore_tiles_have_darker_crystals_than_stone() {
        let tiles = generate_all_tiles();
        let stone = &tiles[Tile::Stone.layer() as usize];
        let coal = &tiles[Tile::CoalOre.layer() as usize];
        let stone_min = stone.iter().map(|p| p[0]).min().unwrap();
        let coal_min = coal.iter().map(|p| p[0]).min().unwrap();
        assert!(
            coal_min < stone_min.saturating_sub(6),
            "coal crystals must be darker than any stone pixel ({coal_min} vs {stone_min})"
        );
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
