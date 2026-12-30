//! Character folders: reading, checking, and scaling to display size.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail, ensure};
use image::codecs::png::PngDecoder;
use image::{ExtendedColorType, ImageDecoder, RgbaImage};
use serde::Deserialize;

use crate::desktop::Sprite;

const MAX_MANIFEST_BYTES: u64 = 1 << 20;
const MAX_CELL: u32 = 2048;
const MAX_SHEET: u32 = 16384;
const MAX_SHEET_PIXELS: u64 = 64 << 20;
const MAX_FRAMES: u32 = 512;
/// Alpha from which a pixel counts as visible.
const VISIBLE: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clip {
    Idle,
    Walk,
    Sit,
    Sleep,
    Happy,
    Held,
    Fall,
    Land,
    Blink,
    Look,
    Wake,
    Wave,
    Annoyed,
    Headphones,
    Listen,
    Dance,
    Sulk,
    Sitdown,
    Sitblink,
    Sitlook,
    Sitsway,
    Sitpat,
    Sitthink,
    Stretch,
    Yawn,
    Preen,
    Pat,
    Think,
    Dizzy,
    Turn,
    Rock,
    Sneeze,
    Trip,
    Cheer,
    Slump,
    Nightwave,
    Nod,
    Talk,
    Sittalk,
    Hark,
    Sithark,
    Sitread,
    Sittea,
    Sitlaptop,
}

impl Clip {
    pub const COUNT: usize = 44;
    pub const ALL: [Clip; Clip::COUNT] = [
        Clip::Idle,
        Clip::Walk,
        Clip::Sit,
        Clip::Sleep,
        Clip::Happy,
        Clip::Held,
        Clip::Fall,
        Clip::Land,
        Clip::Blink,
        Clip::Look,
        Clip::Wake,
        Clip::Wave,
        Clip::Annoyed,
        Clip::Headphones,
        Clip::Listen,
        Clip::Dance,
        Clip::Sulk,
        Clip::Sitdown,
        Clip::Sitblink,
        Clip::Sitlook,
        Clip::Sitsway,
        Clip::Sitpat,
        Clip::Sitthink,
        Clip::Stretch,
        Clip::Yawn,
        Clip::Preen,
        Clip::Pat,
        Clip::Think,
        Clip::Dizzy,
        Clip::Turn,
        Clip::Rock,
        Clip::Sneeze,
        Clip::Trip,
        Clip::Cheer,
        Clip::Slump,
        Clip::Nightwave,
        Clip::Nod,
        Clip::Talk,
        Clip::Sittalk,
        Clip::Hark,
        Clip::Sithark,
        Clip::Sitread,
        Clip::Sittea,
        Clip::Sitlaptop,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Clip::Idle => "idle",
            Clip::Walk => "walk",
            Clip::Sit => "sit",
            Clip::Sleep => "sleep",
            Clip::Happy => "happy",
            Clip::Held => "held",
            Clip::Fall => "fall",
            Clip::Land => "land",
            Clip::Blink => "blink",
            Clip::Look => "look",
            Clip::Wake => "wake",
            Clip::Wave => "wave",
            Clip::Annoyed => "annoyed",
            Clip::Headphones => "headphones",
            Clip::Listen => "listen",
            Clip::Dance => "dance",
            Clip::Sulk => "sulk",
            Clip::Sitdown => "sitdown",
            Clip::Sitblink => "sitblink",
            Clip::Sitlook => "sitlook",
            Clip::Sitsway => "sitsway",
            Clip::Sitpat => "sitpat",
            Clip::Sitthink => "sitthink",
            Clip::Stretch => "stretch",
            Clip::Yawn => "yawn",
            Clip::Preen => "preen",
            Clip::Pat => "pat",
            Clip::Think => "think",
            Clip::Dizzy => "dizzy",
            Clip::Turn => "turn",
            Clip::Rock => "rock",
            Clip::Sneeze => "sneeze",
            Clip::Trip => "trip",
            Clip::Cheer => "cheer",
            Clip::Slump => "slump",
            Clip::Nightwave => "nightwave",
            Clip::Nod => "nod",
            Clip::Talk => "talk",
            Clip::Sittalk => "sittalk",
            Clip::Hark => "hark",
            Clip::Sithark => "sithark",
            Clip::Sitread => "sitread",
            Clip::Sittea => "sittea",
            Clip::Sitlaptop => "sitlaptop",
        }
    }

    pub fn loops(self) -> bool {
        use Clip::*;
        matches!(self, Idle | Walk | Sit | Sleep | Held | Fall | Listen | Dance | Sulk)
    }

    /// Whether she sits in it, at least at one end.
    pub fn is_seated(self) -> bool {
        use Clip::*;
        matches!(self, Sit | Sitdown | Sitblink | Sitlook | Sitsway | Sitpat | Sitthink)
            || matches!(self, Sittalk | Sithark)
            || self.is_pastime()
    }

    /// Whether she sits with something in her hands.
    pub fn is_pastime(self) -> bool {
        matches!(self, Clip::Sitread | Clip::Sittea | Clip::Sitlaptop)
    }

    /// Whether some of its frames may repeat for as long as it lasts.
    pub fn holds(self) -> bool {
        use Clip::*;
        matches!(self, Pat | Sitpat | Think | Sitthink | Talk | Sittalk | Hark | Sithark)
            || self.is_pastime()
    }

    /// The clip shown when a folder lacks this one; `None` if every folder needs it.
    fn fallback(self) -> Option<Clip> {
        match self {
            Clip::Blink | Clip::Look | Clip::Wake | Clip::Annoyed => Some(Clip::Idle),
            Clip::Headphones | Clip::Listen => Some(Clip::Idle),
            Clip::Wave => Some(Clip::Happy),
            Clip::Dance => Some(Clip::Listen),
            Clip::Sulk => Some(Clip::Sit),
            // She only does these if she has her own pictures of it.
            Clip::Stretch | Clip::Yawn | Clip::Preen => Some(Clip::Idle),
            Clip::Pat | Clip::Think | Clip::Dizzy => Some(Clip::Idle),
            Clip::Turn | Clip::Rock | Clip::Sneeze | Clip::Trip => Some(Clip::Idle),
            Clip::Talk | Clip::Hark => Some(Clip::Idle),
            Clip::Cheer | Clip::Slump | Clip::Nightwave => Some(Clip::Wave),
            Clip::Nod => Some(Clip::Sleep),
            Clip::Sittalk | Clip::Sithark => Some(Clip::Sit),
            Clip::Sitread | Clip::Sittea | Clip::Sitlaptop => Some(Clip::Sit),
            Clip::Sitdown | Clip::Sitblink | Clip::Sitlook => Some(Clip::Sit),
            Clip::Sitsway | Clip::Sitpat | Clip::Sitthink => Some(Clip::Sit),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Facing {
    Left,
    Right,
}

impl Facing {
    pub fn name(self) -> &'static str {
        match self {
            Facing::Left => "left",
            Facing::Right => "right",
        }
    }
}

#[derive(Debug, Deserialize)]
struct Manifest {
    name: String,
    credit: String,
    license: String,
    height: f64,
    faces: Facing,
    clips: BTreeMap<String, ClipInfo>,
}

#[derive(Clone, Debug, Deserialize)]
struct ClipInfo {
    sheet: String,
    cell: [u32; 2],
    columns: u32,
    frames: u32,
    fps: f64,
    #[serde(rename = "loop")]
    loops: bool,
    anchor: [f64; 2],
    head: [f64; 4],
    stride: Option<f64>,
    hold: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    pub fn moved(self, dx: f64, dy: f64) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, ..self }
    }

    fn scaled(self, by: f64) -> Rect {
        Rect { x: self.x * by, y: self.y * by, w: self.w * by, h: self.h * by }
    }

    fn mirrored(self) -> Rect {
        Rect { x: -(self.x + self.w), ..self }
    }
}

/// How a clip runs: all the brain needs to know about it.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub frames: u32,
    pub fps: f64,
    pub loops: bool,
    /// The first of the frames that repeat for as long as it lasts, and the one after them.
    pub hold: Option<(u32, u32)>,
}

impl Timing {
    /// One pass through the clip, in seconds.
    pub fn length(&self) -> f64 {
        f64::from(self.frames) / self.fps
    }
}

/// Her measurements in logical pixels.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub timing: [Timing; Clip::COUNT],
    /// Widest reach to either side of the anchor.
    pub half_width: f64,
    /// Highest reach above the floor.
    pub height: f64,
    /// Reach above and below the pointer while held.
    pub held_up: f64,
    pub held_down: f64,
    /// Logical pixels a second at which her feet don't slide.
    pub walk_speed: f64,
    /// Of which clips she has pictures of her own. Without them she doesn't pretend to do it.
    pub own: [bool; Clip::COUNT],
}

/// A checked folder. Pixels are read by [`Pack::check`] and [`Pack::load`].
#[derive(Debug)]
pub struct Pack {
    dir: PathBuf,
    manifest: Manifest,
}

impl Pack {
    pub fn open(dir: &Path) -> Result<Pack> {
        Self::open_inner(dir).with_context(|| format!("character folder {}", dir.display()))
    }

    fn open_inner(dir: &Path) -> Result<Pack> {
        let dir = dir.canonicalize().context("cannot open it")?;
        let path = dir.join("pack.json");
        let size = path.metadata().context("cannot read pack.json")?.len();
        ensure!(size <= MAX_MANIFEST_BYTES, "pack.json is too large ({size} bytes)");
        let text = std::fs::read_to_string(&path).context("cannot read pack.json")?;
        let json: serde_json::Value =
            serde_json::from_str(&text).context("pack.json is not valid JSON")?;
        match json.get("format").and_then(serde_json::Value::as_u64) {
            Some(1) => {}
            Some(other) => bail!("format {other} is not supported, only format 1"),
            None => bail!("pack.json has no \"format\" number"),
        }
        let manifest: Manifest = serde_json::from_value(json).context("pack.json")?;
        ensure!(
            (16.0..=f64::from(MAX_CELL)).contains(&manifest.height),
            "height {} is outside 16 to {MAX_CELL}",
            manifest.height
        );
        for clip in Clip::ALL {
            match manifest.clips.get(clip.name()) {
                Some(info) => check_info(&dir, clip, info)
                    .with_context(|| format!("clip \"{}\"", clip.name()))?,
                None if clip.fallback().is_none() => {
                    bail!("the needed clip \"{}\" is missing", clip.name())
                }
                None => {}
            }
        }
        for name in manifest.clips.keys() {
            if !Clip::ALL.iter().any(|clip| clip.name() == name) {
                eprintln!("sidekick: ignoring unknown clip \"{name}\" in {}", path.display());
            }
        }
        Ok(Pack { dir, manifest })
    }

    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    pub fn credit(&self) -> &str {
        &self.manifest.credit
    }

    pub fn license(&self) -> &str {
        &self.manifest.license
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether music means anything to her.
    pub fn listens(&self) -> bool {
        self.has(Clip::Listen)
    }

    fn has(&self, clip: Clip) -> bool {
        self.manifest.clips.contains_key(clip.name())
    }

    /// Reads every sheet and checks every frame.
    pub fn check(&self) -> Result<usize> {
        let mut frames = 0;
        for clip in Clip::ALL {
            if let Some(info) = self.manifest.clips.get(clip.name()) {
                frames += self.sheet(clip, info)?.cells.len();
            }
        }
        Ok(frames)
    }

    /// Reads the pictures and scales them so that she stands `height` logical pixels tall on a
    /// screen with `scale` device pixels to a logical one.
    pub fn load(&self, height: f64, scale: f64) -> Result<Art> {
        let zoom = height * scale / self.manifest.height;
        // Decoding is most of the work. Two threads halve the wait; more would need too much
        // memory at once.
        let next = AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            while let Some(clip) = Clip::ALL.get(next.fetch_add(1, Ordering::Relaxed)) {
                if let Some(info) = self.manifest.clips.get(clip.name()) {
                    done.push((*clip, self.load_clip(*clip, info, zoom, scale)?));
                }
            }
            anyhow::Ok(done)
        };
        let (here, there) = std::thread::scope(|scope| {
            let helper = scope.spawn(work);
            (work(), helper.join().expect("loading panicked"))
        });
        let mut clips = [const { None }; Clip::COUNT];
        for (clip, art) in here?.into_iter().chain(there?) {
            clips[clip as usize] = Some(Rc::new(art));
        }
        let pick = |clip: Clip| {
            // A stand-in may be missing too.
            let mut picks = std::iter::successors(Some(clip), |clip| clip.fallback());
            let art = picks.find_map(|clip| clips[clip as usize].clone());
            art.expect("open() checked that needed clips exist")
        };
        let clips = Clip::ALL.map(pick);
        let logical = height / self.manifest.height;
        let walk = &self.manifest.clips["walk"];
        let stride = walk.stride.unwrap_or(self.manifest.height * 0.35) * logical;
        let body = Body { own: Clip::ALL.map(|clip| self.has(clip)), ..measure(&clips, stride) };
        Ok(Art { clips, faces: self.manifest.faces, scale, body, current: None })
    }

    fn load_clip(&self, clip: Clip, info: &ClipInfo, zoom: f64, scale: f64) -> Result<ClipArt> {
        let size = |cell: u32| ((f64::from(cell) * zoom).round() as u32).max(1);
        let (width, height) = (size(info.cell[0]), size(info.cell[1]));
        let across = Kernel::new(info.cell[0], width);
        let down = Kernel::new(info.cell[1], height);
        let sheet = self.sheet(clip, info)?;

        // One crop for the whole clip, so that its frames share a size and an offset.
        let filled = sheet.cells.iter().map(|cell| cell.filled).reduce(Bounds::union);
        let filled = filled.context("no frames")?;
        let (left, right) = across.reach(filled.left, filled.right);
        let (top, bottom) = down.reach(filled.top, filled.bottom);
        let crop = Bounds { left, top, right, bottom };
        let anchor = (
            info.anchor[0] * f64::from(width) / f64::from(info.cell[0]),
            info.anchor[1] * f64::from(height) / f64::from(info.cell[1]),
        );
        let place = |b: Bounds| Rect {
            x: f64::from(b.left) - anchor.0,
            y: f64::from(b.top) - anchor.1,
            w: f64::from(b.right - b.left),
            h: f64::from(b.bottom - b.top),
        };
        let mut frames: Vec<Frame> = Vec::with_capacity(sheet.cells.len());
        for cell in &sheet.cells {
            let sprite = resize(&sheet.image, cell, &across, &down, crop);
            let seen = visible(&sprite.pixels, sprite.width, VISIBLE).unwrap_or_default();
            let mut packed: Arc<[u8]> = lz4_flex::block::compress(&sprite.pixels).into();
            // Held poses repeat pictures: keep one copy.
            if let Some(same) = frames.iter().find(|frame| frame.packed == packed) {
                packed = same.packed.clone();
            }
            let seen = place(seen.moved(crop.left, crop.top));
            frames.push(Frame { packed, visible: seen.scaled(1.0 / scale) });
        }
        let [x, y, w, h] = info.head;
        let head = Rect { x: x - info.anchor[0], y: y - info.anchor[1], w, h };
        Ok(ClipArt {
            timing: Timing {
                frames: info.frames,
                fps: info.fps,
                loops: info.loops,
                hold: info.hold,
            },
            place: place(crop).scaled(1.0 / scale),
            head: head.scaled(zoom / scale),
            size: (crop.right - crop.left, crop.bottom - crop.top),
            frames,
        })
    }

    /// Decodes a clip's sheet and checks its frames.
    fn sheet(&self, clip: Clip, info: &ClipInfo) -> Result<Sheet> {
        let read = || -> Result<Sheet> {
            let image = read_sheet(&self.dir.join(&info.sheet), info)?;
            let [w, h] = info.cell;
            let mut cells = Vec::with_capacity(info.frames as usize);
            for index in 0..info.frames {
                let (x, y) = (index % info.columns * w, index / info.columns * h);
                let first = (y as usize * image.width() as usize + x as usize) * 4;
                let last = first + ((h - 1) as usize * image.width() as usize + w as usize) * 4;
                let pixels = &image.as_raw()[first..last];
                let look = |alpha| visible_in(pixels, image.width(), w, alpha);
                let seen = look(VISIBLE).with_context(|| format!("frame {index} is empty"))?;
                ensure!(
                    seen.left > 0 && seen.top > 0 && seen.right < w && seen.bottom < h,
                    "frame {index} touches the edge of its cell"
                );
                cells.push(Cell { x, y, filled: look(1).unwrap_or(seen) });
            }
            Ok(Sheet { image, cells })
        };
        read().with_context(|| format!("clip \"{}\" ({})", clip.name(), info.sheet))
    }
}

struct Sheet {
    image: RgbaImage,
    cells: Vec<Cell>,
}

/// Where a frame is in its sheet, and which part of its cell is not fully transparent.
struct Cell {
    x: u32,
    y: u32,
    filled: Bounds,
}

fn check_info(dir: &Path, clip: Clip, info: &ClipInfo) -> Result<()> {
    let mut parts = Path::new(&info.sheet).components();
    ensure!(
        matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None)),
        "sheet \"{}\" must be a plain file name",
        info.sheet
    );
    let sheet = dir
        .join(&info.sheet)
        .canonicalize()
        .with_context(|| format!("cannot open sheet \"{}\"", info.sheet))?;
    ensure!(sheet.starts_with(dir), "sheet \"{}\" leads out of the folder", info.sheet);
    ensure!(sheet.is_file(), "sheet \"{}\" is not a file", info.sheet);

    let [w, h] = info.cell;
    ensure!(
        (8..=MAX_CELL).contains(&w) && (8..=MAX_CELL).contains(&h),
        "cell {w}x{h} is outside 8 to {MAX_CELL}"
    );
    ensure!(
        (1..=MAX_FRAMES).contains(&info.frames),
        "{} frames is outside 1 to {MAX_FRAMES}",
        info.frames
    );
    ensure!(
        (1..=info.frames).contains(&info.columns),
        "{} columns for {} frames",
        info.columns,
        info.frames
    );
    ensure!((0.1..=60.0).contains(&info.fps), "fps {} is outside 0.1 to 60", info.fps);
    ensure!(info.loops == clip.loops(), "\"loop\" must be {}", clip.loops());

    if let Some((first, end)) = info.hold {
        ensure!(clip.holds(), "only a clip that can last has \"hold\"");
        ensure!(
            first < end && end < info.frames,
            "\"hold\" [{first}, {end}] doesn't fit {} frames",
            info.frames
        );
    }

    let (w, h) = (f64::from(w), f64::from(h));
    let [ax, ay] = info.anchor;
    ensure!((0.0..=w).contains(&ax) && (0.0..=h).contains(&ay), "the anchor is outside the cell");
    let [hx, hy, hw, hh] = info.head;
    ensure!(
        hx >= 0.0 && hy >= 0.0 && hw > 0.0 && hh > 0.0 && hx + hw <= w && hy + hh <= h,
        "the head is outside the cell"
    );
    if let Some(stride) = info.stride {
        ensure!(stride > 0.0 && stride <= 4.0 * w, "stride {stride} makes no sense");
    }
    Ok(())
}

fn read_sheet(path: &Path, info: &ClipInfo) -> Result<RgbaImage> {
    let decoder = PngDecoder::new(BufReader::new(File::open(path)?)).context("not a PNG file")?;
    let (width, height) = decoder.dimensions();
    ensure!(
        width <= MAX_SHEET
            && height <= MAX_SHEET
            && u64::from(width) * u64::from(height) <= MAX_SHEET_PIXELS,
        "a sheet of {width}x{height} is too large"
    );
    let want = (info.columns * info.cell[0], info.frames.div_ceil(info.columns) * info.cell[1]);
    ensure!(
        (width, height) == want,
        "the sheet is {width}x{height}, but its cells add up to {}x{}",
        want.0,
        want.1
    );
    ensure!(
        decoder.original_color_type() == ExtendedColorType::Rgba8,
        "the sheet must be 8-bit RGBA, not {:?}",
        decoder.original_color_type()
    );
    let mut pixels = vec![0; decoder.total_bytes() as usize];
    decoder.read_image(&mut pixels).context("cannot decode the sheet")?;
    RgbaImage::from_raw(width, height, pixels).context("cannot decode the sheet")
}

/// Which source pixels make up each target pixel along one axis, and how much of each: a
/// Catmull-Rom filter, widened when shrinking so that no source pixel is skipped.
struct Kernel {
    taps: Vec<(usize, Vec<f32>)>,
}

impl Kernel {
    fn new(from: u32, to: u32) -> Kernel {
        let ratio = f64::from(from) / f64::from(to);
        let wide = ratio.max(1.0);
        let weigh = |distance: f64| {
            let t = distance.abs() / wide;
            match t {
                t if t < 1.0 => (1.5 * t - 2.5) * t * t + 1.0,
                t if t < 2.0 => ((-0.5 * t + 2.5) * t - 4.0) * t + 2.0,
                _ => 0.0,
            }
        };
        let tap = |index: u32| {
            let centre = (f64::from(index) + 0.5) * ratio - 0.5;
            let first = (centre - 2.0 * wide).ceil().max(0.0);
            let last = (centre + 2.0 * wide).floor().min(f64::from(from) - 1.0);
            let weights: Vec<f64> =
                (first as u32..=last as u32).map(|at| weigh(f64::from(at) - centre)).collect();
            let sum: f64 = weights.iter().sum();
            (first as usize, weights.iter().map(|weight| (weight / sum) as f32).collect())
        };
        Kernel { taps: (0..to).map(tap).collect() }
    }

    /// The target pixels that something between these source pixels ends up in.
    fn reach(&self, from: u32, to: u32) -> (u32, u32) {
        let touches = |(first, weights): &(usize, Vec<f32>)| {
            *first < to as usize && first + weights.len() > from as usize
        };
        let start = self.taps.iter().position(touches).unwrap_or(0);
        let end = self.taps.iter().rposition(touches).map_or(start + 1, |last| last + 1);
        (start as u32, end as u32)
    }
}

/// Scales one cell of a sheet, with straight alpha, to a sprite, with premultiplied alpha: that
/// way the colour of transparent pixels cannot bleed into her edges. Only the part inside `crop`,
/// which is in target pixels, is made.
fn resize(sheet: &RgbaImage, cell: &Cell, across: &Kernel, down: &Kernel, crop: Bounds) -> Sprite {
    let (width, height) = (crop.right - crop.left, crop.bottom - crop.top);
    let across = &across.taps[crop.left as usize..crop.right as usize];
    let down = &down.taps[crop.top as usize..crop.bottom as usize];
    let filled = cell.filled;
    let (left, right) = (filled.left as usize, filled.right as usize);
    let (top, bottom) = (filled.top as usize, filled.bottom as usize);

    // First every row gets narrower, then the rows are added up. The empty border is skipped.
    let mut narrow = vec![[0f32; 4]; width as usize * (bottom - top)];
    let rows = sheet.as_raw().chunks_exact(sheet.width() as usize * 4);
    let rows = rows.skip(cell.y as usize + top);
    for (to, from) in narrow.chunks_exact_mut(width as usize).zip(rows) {
        let from = &from.as_chunks::<4>().0[cell.x as usize..][left..right];
        let premultiply = |&[r, g, b, a]: &[u8; 4]| {
            let alpha = f32::from(a) / 255.0;
            [f32::from(r) * alpha, f32::from(g) * alpha, f32::from(b) * alpha, f32::from(a)]
        };
        let from: Vec<[f32; 4]> = from.iter().map(premultiply).collect();
        for (to, (first, weights)) in to.iter_mut().zip(across) {
            for (source, weight) in (*first..).zip(weights) {
                if (left..right).contains(&source) {
                    add(to, &from[source - left], *weight);
                }
            }
        }
    }
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    let mut sums = vec![[0f32; 4]; width as usize];
    for (first, weights) in down {
        sums.fill([0.0; 4]);
        for (source, weight) in (*first..).zip(weights) {
            if (top..bottom).contains(&source) {
                for (to, from) in sums.iter_mut().zip(&narrow[(source - top) * width as usize..]) {
                    add(to, from, *weight);
                }
            }
        }
        for sum in &sums {
            // The filter overshoots at sharp edges. All channels are brought back together: cut
            // off one by one, the edges would change colour.
            let alpha = sum[3].max(0.0);
            let back = 255.0 / alpha.max(255.0);
            let [r, g, b, a] = sum.map(|channel| (channel.min(alpha).max(0.0) * back + 0.5) as u8);
            pixels.extend_from_slice(&[b, g, r, a]);
        }
    }
    Sprite { width, height, pixels }
}

#[inline]
fn add(to: &mut [f32; 4], from: &[f32; 4], weight: f32) {
    for (to, from) in to.iter_mut().zip(from) {
        *to += from * weight;
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Bounds {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl Bounds {
    fn moved(self, right: u32, down: u32) -> Bounds {
        Bounds {
            left: self.left + right,
            top: self.top + down,
            right: self.right + right,
            bottom: self.bottom + down,
        }
    }

    fn union(self, other: Bounds) -> Bounds {
        Bounds {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// The smallest box around all pixels with at least this alpha.
fn visible(pixels: &[u8], width: u32, alpha: u8) -> Option<Bounds> {
    visible_in(pixels, width, width, alpha)
}

/// The same for the first `width` pixels of rows that are `stride` pixels long.
fn visible_in(pixels: &[u8], stride: u32, width: u32, alpha: u8) -> Option<Bounds> {
    let mut found: Option<Bounds> = None;
    for (y, row) in (0u32..).zip(pixels.chunks(stride as usize * 4)) {
        let row = &row[..width as usize * 4];
        let mut seen = row.as_chunks::<4>().0.iter().map(|pixel| pixel[3] >= alpha);
        if let (Some(first), after) = (seen.position(|seen| seen), seen.rposition(|seen| seen)) {
            let last = after.map_or(first, |after| first + 1 + after);
            let here = Bounds { left: first as u32, top: y, right: last as u32 + 1, bottom: y + 1 };
            found = Some(found.map_or(here, |so_far| so_far.union(here)));
        }
    }
    found
}

fn mirror(sprite: &Sprite) -> Sprite {
    let mut pixels = Vec::with_capacity(sprite.pixels.len());
    for row in sprite.pixels.chunks_exact(sprite.width as usize * 4) {
        for pixel in row.rchunks_exact(4) {
            pixels.extend_from_slice(pixel);
        }
    }
    Sprite { pixels, ..*sprite }
}

fn measure(clips: &[Rc<ClipArt>; Clip::COUNT], stride: f64) -> Body {
    let held = clips[Clip::Held as usize].place;
    let reach = |clip: &Rc<ClipArt>| (-clip.place.x).max(clip.place.x + clip.place.w);
    let standing = Clip::ALL.iter().filter(|clip| **clip != Clip::Held);
    let timing = Clip::ALL.map(|clip| clips[clip as usize].timing);
    Body {
        timing,
        half_width: clips.iter().map(reach).fold(1.0, f64::max),
        height: standing.map(|clip| -clips[*clip as usize].place.y).fold(1.0, f64::max),
        held_up: (-held.y).max(0.0),
        held_down: (held.y + held.h).max(0.0),
        walk_speed: stride / timing[Clip::Walk as usize].length(),
        own: [false; Clip::COUNT],
    }
}

/// A picture, packed: only the one on the screen is needed as pixels.
struct Frame {
    packed: Arc<[u8]>,
    visible: Rect,
}

/// One clip at display size. Boxes are in logical pixels from the anchor, as in the sheet.
struct ClipArt {
    timing: Timing,
    place: Rect,
    head: Rect,
    size: (u32, u32),
    frames: Vec<Frame>,
}

/// The whole character at display size.
pub struct Art {
    clips: [Rc<ClipArt>; Clip::COUNT],
    faces: Facing,
    scale: f64,
    pub body: Body,
    /// The last picture handed out: its packed form, the way it faces, and its pixels.
    current: Option<(Arc<[u8]>, Facing, Rc<Sprite>)>,
}

/// One picture, ready to show. Boxes are in logical pixels from her position.
pub struct Shot {
    pub sprite: Rc<Sprite>,
    pub x: f64,
    pub y: f64,
    pub visible: Rect,
    pub head: Rect,
}

impl Art {
    pub fn shot(&mut self, clip: Clip, frame: u32, facing: Facing) -> Shot {
        let art = &self.clips[clip as usize];
        let frame = &art.frames[frame as usize % art.frames.len()];
        let sprite = match &self.current {
            // The very same sprite tells the backend that there is nothing to redraw.
            Some((packed, faced, sprite))
                if *faced == facing && Arc::ptr_eq(packed, &frame.packed) =>
            {
                sprite.clone()
            }
            _ => {
                let (width, height) = art.size;
                let bytes = width as usize * height as usize * 4;
                let pixels =
                    lz4_flex::block::decompress(&frame.packed, bytes).expect("packed by us");
                let sprite = Sprite { width, height, pixels };
                let sprite = if facing == self.faces { sprite } else { mirror(&sprite) };
                let sprite = Rc::new(sprite);
                self.current = Some((frame.packed.clone(), facing, sprite.clone()));
                sprite
            }
        };
        let turn = |rect: Rect| if facing == self.faces { rect } else { rect.mirrored() };
        let place = turn(art.place);
        Shot { sprite, x: place.x, y: place.y, visible: turn(frame.visible), head: turn(art.head) }
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ColorType, ImageEncoder, Rgba, codecs::png::PngEncoder};
    use serde_json::{Value, json};

    const PINK: Rgba<u8> = Rgba([250, 120, 180, 255]);

    /// A character folder that goes away with the test.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Two 64x64 cells: a block left of the anchor, 40 tall, standing on y = 60. Everything
    /// outside it is fully transparent but black, as many programs write it.
    fn drawing() -> RgbaImage {
        RgbaImage::from_fn(128, 64, |x, y| {
            let inside = (12..32).contains(&(x % 64)) && (20..60).contains(&y);
            if inside { PINK } else { Rgba([0, 0, 0, 0]) }
        })
    }

    fn manifest() -> Value {
        let mut clips = serde_json::Map::new();
        for clip in Clip::ALL.into_iter().filter(|clip| clip.fallback().is_none()) {
            let info = json!({"sheet": "sheet.png", "cell": [64, 64], "columns": 2, "frames": 2,
                "fps": 4, "loop": clip.loops(), "anchor": [32, 60], "head": [12, 20, 20, 16]});
            clips.insert(clip.name().into(), info);
        }
        json!({"format": 1, "name": "Test", "credit": "me", "license": "MIT", "height": 40,
            "faces": "right", "clips": clips})
    }

    fn save(path: &Path, image: &RgbaImage) {
        image.save(path).unwrap();
    }

    fn folder(name: &str, manifest: &Value, sheet: &RgbaImage) -> Folder {
        let dir = std::env::temp_dir().join(format!("sidekick-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pack.json"), manifest.to_string()).unwrap();
        save(&dir.join("sheet.png"), sheet);
        Folder(dir)
    }

    fn problem(dir: &Path) -> String {
        match Pack::open(dir).and_then(|pack| pack.check()) {
            Ok(_) => panic!("{} should be refused", dir.display()),
            Err(error) => format!("{error:#}"),
        }
    }

    #[test]
    fn the_placeholder_is_good() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/placeholder");
        let pack = Pack::open(&dir).unwrap();
        assert!(pack.check().unwrap() > 100);
        let body = pack.load(160.0, 1.0).unwrap().body;
        assert!((150.0..175.0).contains(&body.height), "{body:?}");
        assert!(
            (body.walk_speed - 78.0).abs() < 0.1 && body.own[Clip::Listen as usize],
            "{body:?}"
        );
    }

    #[test]
    fn cropping_loses_nothing() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/placeholder");
        for scale in [1.0, 1.25, 2.4] {
            let mut art = Pack::open(&dir).unwrap().load(160.0, scale).unwrap();
            for clip in Clip::ALL {
                let body = art.body;
                for frame in 0..body.timing[clip as usize].frames {
                    let Shot { sprite, visible, .. } = art.shot(clip, frame, Facing::Left);
                    assert_eq!(sprite.pixels.len() as u32, sprite.width * sprite.height * 4);
                    let border = |x: usize| {
                        let (w, h) = (sprite.width as usize, sprite.height as usize);
                        x.is_multiple_of(w) || x % w == w - 1 || x < w || x >= w * (h - 1)
                    };
                    // Nothing solid is cut off at the sides of the crop.
                    let pixels = sprite.pixels.as_chunks::<4>().0.iter().enumerate();
                    assert!(pixels.filter(|(x, _)| border(*x)).all(|(_, pixel)| pixel[3] < 64));
                    assert!(visible.x.abs() <= body.half_width + 0.01);
                }
            }
        }
    }

    /// Other folders may lack clips, and nobody would notice if ours lost one.
    #[test]
    fn unity_chan_has_every_clip() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/unity-chan");
        let pack = Pack::open(&dir).unwrap();
        let lost: Vec<_> =
            Clip::ALL.into_iter().filter(|clip| !pack.has(*clip)).map(Clip::name).collect();
        assert!(lost.is_empty(), "pack.json lacks {lost:?}");
        for clip in Clip::ALL {
            let sheet = dir.join(format!("{}.png", clip.name()));
            assert!(sheet.exists(), "{} is missing", sheet.display());
        }
    }

    #[test]
    fn missing_clips_fall_back() {
        let folder = folder("fallback", &manifest(), &drawing());
        let art = Pack::open(&folder.0).unwrap().load(40.0, 1.0).unwrap();
        let same = |a: Clip, b: Clip| Rc::ptr_eq(&art.clips[a as usize], &art.clips[b as usize]);
        assert!(same(Clip::Blink, Clip::Idle) && same(Clip::Wave, Clip::Happy));
        assert!(!same(Clip::Walk, Clip::Idle));
        assert!(same(Clip::Headphones, Clip::Idle) && same(Clip::Dance, Clip::Idle));
        assert!(!art.body.own[Clip::Listen as usize]);

        let mut manifest = manifest();
        manifest["clips"]["listen"] = manifest["clips"]["idle"].clone();
        let folder = self::folder("listen", &manifest, &drawing());
        let art = Pack::open(&folder.0).unwrap().load(40.0, 1.0).unwrap();
        let same = |a: Clip, b: Clip| Rc::ptr_eq(&art.clips[a as usize], &art.clips[b as usize]);
        assert!(same(Clip::Dance, Clip::Listen) && !same(Clip::Dance, Clip::Idle));
        assert!(same(Clip::Headphones, Clip::Idle) && art.body.own[Clip::Listen as usize]);
    }

    #[test]
    fn bad_manifests_are_refused() {
        let idle = "/clips/idle";
        let cases = [
            ("/format", json!(2), "format 2"),
            ("/height", json!(0), "height"),
            ("/faces", json!("up"), "up"),
            ("/clips/idle/sheet", json!("../sheet.png"), "plain file name"),
            ("/clips/idle/sheet", json!("/etc/passwd"), "plain file name"),
            ("/clips/idle/sheet", json!("gone.png"), "gone.png"),
            ("/clips/idle/sheet", json!("pack.json"), "PNG"),
            ("/clips/idle/cell", json!([100_000, 100_000]), "cell"),
            ("/clips/idle/cell", json!([32, 64]), "add up"),
            ("/clips/idle/frames", json!(1_000_000), "frames"),
            ("/clips/idle/frames", json!(0), "frames"),
            ("/clips/idle/columns", json!(0), "columns"),
            ("/clips/idle/fps", json!(0), "fps"),
            ("/clips/idle/loop", json!(false), "loop"),
            ("/clips/idle/anchor", json!([32, 65]), "anchor"),
            ("/clips/idle/head", json!([50, 20, 20, 16]), "head"),
            (idle, json!({"sheet": "sheet.png"}), "missing field"),
        ];
        for (index, (place, value, expected)) in cases.into_iter().enumerate() {
            let mut manifest = manifest();
            *manifest.pointer_mut(place).unwrap() = value;
            let folder = folder(&format!("bad-{index}"), &manifest, &drawing());
            let text = problem(&folder.0);
            assert!(text.contains(expected), "{place}: {text}");
        }

        for (index, (clip, hold)) in
            [("idle", [0, 1]), ("pat", [1, 1]), ("pat", [0, 9])].into_iter().enumerate()
        {
            let mut manifest = manifest();
            manifest["clips"]["pat"] = manifest["clips"]["happy"].clone();
            manifest["clips"][clip]["hold"] = json!(hold);
            let folder = folder(&format!("hold-{index}"), &manifest, &drawing());
            assert!(problem(&folder.0).contains("\"hold\""), "{clip} {hold:?}");
        }

        let mut manifest = manifest();
        manifest["clips"].as_object_mut().unwrap().remove("land");
        let folder = folder("no-land", &manifest, &drawing());
        assert!(problem(&folder.0).contains("\"land\" is missing"));
        assert!(problem(Path::new("/nonexistent")).contains("/nonexistent"));
    }

    #[test]
    fn links_out_of_the_folder_are_refused() {
        let folder = folder("link", &manifest(), &drawing());
        let outside = folder.0.with_extension("png");
        std::fs::rename(folder.0.join("sheet.png"), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, folder.0.join("sheet.png")).unwrap();
        let text = problem(&folder.0);
        std::fs::remove_file(outside).unwrap();
        assert!(text.contains("out of the folder"), "{text}");
    }

    #[test]
    fn bad_pictures_are_refused() {
        let mut edge = drawing();
        edge.put_pixel(63, 30, PINK);
        let folder_edge = folder("edge", &manifest(), &edge);
        assert!(problem(&folder_edge.0).contains("frame 0 touches the edge"));

        let empty = RgbaImage::from_fn(128, 64, |x, y| {
            if x < 64 { *drawing().get_pixel(x, y) } else { Rgba([0; 4]) }
        });
        let folder_empty = folder("empty", &manifest(), &empty);
        assert!(problem(&folder_empty.0).contains("frame 1 is empty"));

        let folder_rgb = folder("rgb", &manifest(), &drawing());
        let file = File::create(folder_rgb.0.join("sheet.png")).unwrap();
        let pixels = vec![200; 128 * 64 * 3];
        PngEncoder::new(file).write_image(&pixels, 128, 64, ColorType::Rgb8.into()).unwrap();
        assert!(problem(&folder_rgb.0).contains("8-bit RGBA"));

        let folder_cut = folder("cut", &manifest(), &drawing());
        let bytes = std::fs::read(folder_cut.0.join("sheet.png")).unwrap();
        std::fs::write(folder_cut.0.join("sheet.png"), &bytes[..bytes.len() / 2]).unwrap();
        assert!(problem(&folder_cut.0).contains("cannot decode"));
    }

    #[test]
    fn scaling_leaves_no_fringes() {
        let folder = folder("fringes", &manifest(), &drawing());
        let pack = Pack::open(&folder.0).unwrap();
        let mut soft = 0;
        for (height, scale) in [(25.0, 1.0), (17.0, 1.25), (40.0, 1.5), (40.0, 3.0)] {
            let mut art = pack.load(height, scale).unwrap();
            for pixel in art.shot(Clip::Idle, 0, Facing::Right).sprite.pixels.as_chunks::<4>().0 {
                let alpha = f64::from(pixel[3]);
                soft += usize::from(pixel[3] > 0 && pixel[3] < 255);
                // Premultiplied, so every colour is exactly the drawing's, dimmed by alpha.
                for (channel, full) in pixel.iter().zip([PINK[2], PINK[1], PINK[0]]) {
                    let want = f64::from(full) * alpha / 255.0;
                    assert!((f64::from(*channel) - want).abs() <= 1.5, "{pixel:?}");
                }
            }
        }
        assert!(soft > 0, "the test needs some half-transparent pixels");
    }

    #[test]
    fn scales_and_mirrors_boxes_with_the_picture() {
        let folder = folder("mirror", &manifest(), &drawing());
        let mut art = Pack::open(&folder.0).unwrap().load(80.0, 1.0).unwrap();
        let near = |a: Rect, b: [f64; 4]| {
            let close = |a: f64, b: f64| (a - b).abs() <= 2.0;
            let far = |a: Rect| (a.x + a.w, a.y + a.h);
            let b = Rect { x: b[0], y: b[1], w: b[2], h: b[3] };
            let (end, want) = (far(a), far(b));
            close(a.x, b.x) && close(a.y, b.y) && close(end.0, want.0) && close(end.1, want.1)
        };
        let right = art.shot(Clip::Idle, 0, Facing::Right);
        assert!(near(right.visible, [-40.0, -80.0, 40.0, 80.0]), "{:?}", right.visible);
        assert!(near(right.head, [-40.0, -80.0, 40.0, 32.0]), "{:?}", right.head);
        assert!((right.x - right.visible.x).abs() <= 2.0);
        let left = art.shot(Clip::Idle, 0, Facing::Left);
        assert!(near(left.visible, [0.0, -80.0, 40.0, 80.0]), "{:?}", left.visible);
        assert!(near(left.head, [0.0, -80.0, 40.0, 32.0]), "{:?}", left.head);
        assert_eq!((left.sprite.width, left.y), (right.sprite.width, right.y));
        // The same mirror image is handed out again, so nothing is redrawn.
        assert!(Rc::ptr_eq(&left.sprite, &art.shot(Clip::Idle, 0, Facing::Left).sprite));

        // On a dense screen the picture grows and the boxes stay.
        let mut dense = Pack::open(&folder.0).unwrap().load(80.0, 2.0).unwrap();
        let shot = dense.shot(Clip::Idle, 0, Facing::Right);
        assert!(shot.sprite.height > 150);
        assert!(near(shot.visible, [-40.0, -80.0, 40.0, 80.0]), "{:?}", shot.visible);
    }

    #[test]
    fn mirroring_turns_rows_around() {
        let pixels: Vec<u8> = (0..24).collect();
        let image = mirror(&Sprite { width: 3, height: 2, pixels });
        assert_eq!(image.pixels[..12], [8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3]);
        assert_eq!((image.width, image.height), (3, 2));
    }

    #[test]
    fn repeated_pictures_are_kept_once() {
        let folder = folder("repeat", &manifest(), &drawing());
        let mut art = Pack::open(&folder.0).unwrap().load(40.0, 1.0).unwrap();
        let first = art.shot(Clip::Idle, 0, Facing::Right).sprite;
        assert!(Rc::ptr_eq(&first, &art.shot(Clip::Idle, 1, Facing::Right).sprite));
    }
}
