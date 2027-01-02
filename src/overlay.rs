//! What is drawn around her: the bubble, the menu, the hearts and the music.

mod chat;

use std::rc::Rc;

use crate::config::{Activity, Replies};
use crate::desktop::Sprite;
use crate::errands::FOCUS;
use crate::message::Note;
use crate::pack::Rect;
use crate::talk::Talk;
use crate::text::{Block, Color, Look, Text, over};

/// How long hearts float after petting her, in seconds.
pub const HEARTS: f64 = 1.6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Talk,
    TalkMode,
    Status,
    Remind,
    Focus,
    Hide,
    Quiet,
    Smaller,
    Larger,
    Settings,
    Quit,
    Activity,
    Music,
    Attention,
    Breaks,
    Aloud,
    Back,
}

impl Item {
    pub fn name(self) -> &'static str {
        match self {
            Item::Talk => "talk",
            Item::TalkMode => "talk_mode",
            Item::Status => "status",
            Item::Remind => "remind",
            Item::Focus => "focus",
            Item::Hide => "hide",
            Item::Quiet => "quiet",
            Item::Smaller => "smaller",
            Item::Larger => "larger",
            Item::Settings => "settings",
            Item::Quit => "quit",
            Item::Activity => "activity",
            Item::Music => "music",
            Item::Attention => "attention",
            Item::Breaks => "breaks",
            Item::Aloud => "aloud",
            Item::Back => "back",
        }
    }
}

/// How she is set, as far as the menu can change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuning {
    pub activity: Activity,
    /// Whether she listens to music. None: she can't.
    pub music: Option<bool>,
    pub attention: bool,
    /// Whether she suggests a break now and then.
    pub breaks: bool,
    /// Which answers she reads aloud. None: she has no voice.
    pub aloud: Option<Replies>,
}

use chat::ChatBox;
pub use chat::{Spot, dots_rest};

/// An open menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    /// Her visible box when it was opened. The menu stays there even if her size changes.
    pub beside: Rect,
    pub hover: Option<Item>,
    /// She can be talked to.
    pub talk: bool,
    /// Minutes left of a focus session: the item offers to end it.
    pub focus: Option<i64>,
    /// Notes are being held: the item offers to end that.
    pub quiet: bool,
    /// Minutes she hides for, for the text of the item.
    pub hide_minutes: f64,
    /// Her height now, and whether it can still shrink and grow.
    pub height: f64,
    pub can_shrink: bool,
    pub can_grow: bool,
    pub tuning: Tuning,
    /// Her settings are shown instead of the first page.
    pub settings: bool,
}

/// Everything there is to draw. Boxes and places are logical pixels in the area she may use.
pub struct Scene<'a> {
    pub colors: &'static Palette,
    pub area: (f64, f64),
    pub scale: f64,
    /// Her picture and its top left corner, already on whole device pixels.
    pub her: (&'a Rc<Sprite>, f64, f64),
    /// The box around the visible part of her, and her head.
    pub visible: Rect,
    pub head: Rect,
    pub bubble: Option<&'a Note>,
    /// How many notes wait behind the one shown.
    pub more: usize,
    pub menu: Option<&'a Menu>,
    /// Her chat box, if it is open, and what the pointer is on in it.
    pub talk: Option<(&'a Talk, Option<Spot>)>,
    /// The time, for what moves by itself.
    pub now: f64,
    /// Seconds since she was petted, while below `HEARTS`.
    pub hearts: Option<f64>,
    /// Seconds since she put her headphones on, while she listens to music.
    pub tune: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Bubble,
    /// On the menu, and on which item. None: between items, or on one that can't be used now.
    Menu(Option<Item>),
    Chat(Spot),
}

/// One picture of everything, and its top left corner in logical pixels.
#[derive(Clone, Debug)]
pub struct Picture {
    pub sprite: Rc<Sprite>,
    pub x: f64,
    pub y: f64,
}

/// Sizes are logical pixels.
const TEXT_SIZE: f64 = 14.0;
const TEXT_LINE: f64 = 20.0;
const TEXT_WIDTH: f64 = 260.0;
const TEXT_LINES: usize = 8;
const FROM_SIZE: f64 = 12.0;
const FROM_LINE: f64 = 17.0;
const PAD_X: f64 = 13.0;
const PAD_Y: f64 = 8.0;
const CORNER: f64 = 13.0;
/// Free space kept to the edge of the area.
const MARGIN: f64 = 8.0;
/// Between her outermost hair and the bubble.
const GAP: f64 = 3.0;
/// Between her head and the tip of the tail.
const TIP_GAP: f64 = 4.0;
const TAIL_WIDTH: f64 = 13.0;
/// How deep the tail is rooted in the bubble.
const TAIL_ROOT: f64 = 2.0;
const TAIL_LENGTH: (f64, f64) = (11.0, 16.0);
const SHADOW: f64 = 6.0;
const BADGE: f64 = 17.0;
const ROW: f64 = 30.0;
const MENU_PAD: f64 = 6.0;
const MENU_GAP: f64 = 8.0;

const WHITE: Color = [255, 255, 255];
const PINK: Color = [255, 105, 150];
const LILAC: Color = [138, 98, 230];

#[derive(PartialEq, Eq)]
pub struct Palette {
    panel: Color,
    ink: Color,
    grey: Color,
    faint: Color,
    outline: Color,
    shade: Color,
    rose: Color,
    blush: Color,
    button: Color,
    field: Color,
}

pub static LIGHT: Palette = Palette {
    panel: WHITE,
    ink: [48, 42, 54],
    grey: [122, 114, 130],
    faint: [190, 184, 196],
    outline: [205, 196, 208],
    shade: [60, 40, 70],
    rose: [190, 62, 104],
    blush: [253, 230, 238],
    button: [244, 241, 246],
    field: [250, 248, 251],
};

pub static DARK: Palette = Palette {
    panel: [41, 39, 46],
    ink: [246, 242, 249],
    grey: [204, 198, 213],
    faint: [167, 160, 177],
    outline: [96, 90, 105],
    shade: [0, 0, 0],
    rose: [255, 146, 184],
    blush: [85, 52, 69],
    button: [62, 58, 70],
    field: [30, 28, 35],
};

const HEARTS_PER_SECOND: f64 = 30.0;
/// Music goes on for hours, so its notes move in as few steps as her own pictures do.
const TUNE_PER_SECOND: f64 = 12.0;
/// The notes repeat after so many steps.
const TUNE_STEPS: i64 = 48;

/// A box in device pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Px {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Px {
    /// The device pixels nearest to a box in logical ones.
    fn of(rect: Rect, scale: f64) -> Px {
        let at = |v: f64| (v * scale).round() as i32;
        let (x, y) = (at(rect.x), at(rect.y));
        Px { x, y, w: at(rect.x + rect.w) - x, h: at(rect.y + rect.h) - y }
    }

    fn rect(self, scale: f64) -> Rect {
        let [x, y, w, h] = [self.x, self.y, self.w, self.h].map(|v| f64::from(v) / scale);
        Rect { x, y, w, h }
    }

    fn right(self) -> i32 {
        self.x + self.w
    }

    fn bottom(self) -> i32 {
        self.y + self.h
    }

    fn middle(self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    fn moved(self, x: i32, y: i32) -> Px {
        Px { x: self.x + x, y: self.y + y, ..self }
    }

    fn grown(self, by: i32) -> Px {
        Px { x: self.x - by, y: self.y - by, w: self.w + 2 * by, h: self.h + 2 * by }
    }

    fn union(self, other: Px) -> Px {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let (right, bottom) = (self.right().max(other.right()), self.bottom().max(other.bottom()));
        Px { x, y, w: right - x, h: bottom - y }
    }
}

/// A picture and where its top left corner goes, in device pixels.
#[derive(Clone)]
struct Part {
    sprite: Rc<Sprite>,
    x: i32,
    y: i32,
}

impl Part {
    fn place(&self) -> Px {
        Px { x: self.x, y: self.y, w: self.sprite.width as i32, h: self.sprite.height as i32 }
    }
}

/// Draws everything around her into one picture. Whatever is needed again is kept, but nothing
/// is kept once nothing is shown: fonts take megabytes.
#[derive(Default)]
pub struct Overlay {
    /// The font family for all text, if it is installed.
    font: String,
    text: Option<Text>,
    bubble: Option<Bubble>,
    menu: Option<OpenMenu>,
    chat: Option<ChatBox>,
    /// The hearts of the last time step, and where they are from the middle of her head's top.
    hearts: Option<(i32, i32, Option<Part>)>,
    /// The same for the notes.
    tune: Option<(i64, i32, Option<Part>)>,
    /// What the last picture was put together from, back to front.
    last: Option<(Vec<Part>, Rc<Sprite>)>,
    /// There is freed memory to give back to the system.
    untidy: bool,
}

impl Overlay {
    pub fn new(font: String) -> Overlay {
        Overlay { font, ..Overlay::default() }
    }

    /// Forgets all that was drawn.
    pub fn clear(&mut self) {
        *self = Overlay::new(std::mem::take(&mut self.font));
    }

    /// With nothing around her this is her own picture, not a copy. The same scene gives the same
    /// `Rc` again.
    pub fn draw(&mut self, scene: &Scene) -> Picture {
        let scale = scene.scale;
        let (sprite, x, y) = scene.her;
        let at = |v: f64| (v * scale).round() as i32;
        let her = Part { sprite: sprite.clone(), x: at(x), y: at(y) };

        // The notes come up from behind her: nothing may cover her face.
        let mut parts: Vec<Part> = self.draw_tune(scene).into_iter().collect();
        parts.push(her);
        parts.extend(self.draw_bubble(scene));
        parts.extend(self.draw_chat(scene));
        parts.extend(self.draw_hearts(scene));
        parts.extend(self.draw_menu(scene));
        if self.bubble.is_none() && self.menu.is_none() && self.chat.is_none() {
            self.text = None;
        }
        if parts.len() == 1 {
            // Not at once: the last big picture is still on the screen.
            if self.last.take().is_some() {
                self.untidy = true;
            } else if std::mem::take(&mut self.untidy) {
                give_back();
            }
            return Picture { sprite: sprite.clone(), x, y };
        }

        let whole = parts.iter().map(Part::place).reduce(Px::union).unwrap_or_default();
        for part in &mut parts {
            (part.x, part.y) = (part.x - whole.x, part.y - whole.y);
        }
        let same = |a: &Part, b: &Part| Rc::ptr_eq(&a.sprite, &b.sprite) && a.place() == b.place();
        let sprite = match &self.last {
            // When all of it moves together, only the place is new.
            Some((last, sprite))
                if last.len() == parts.len()
                    && last.iter().zip(&parts).all(|(a, b)| same(a, b)) =>
            {
                sprite.clone()
            }
            _ => {
                let mut canvas = Canvas::new(Px { x: 0, y: 0, ..whole });
                for part in &parts {
                    canvas.put(&part.sprite, part.x, part.y);
                }
                Rc::new(canvas.sprite)
            }
        };
        self.last = Some((parts, sprite.clone()));
        Picture { sprite, x: f64::from(whole.x) / scale, y: f64::from(whole.y) / scale }
    }

    /// What of the last drawn scene is at this place, other than her.
    pub fn hit(&self, x: f64, y: f64) -> Option<Hit> {
        if let Some(menu) = &self.menu
            && menu.place.rect(menu.scale).contains(x, y)
        {
            let item = menu.items().into_iter().find(|(_, place)| place.contains(x, y));
            let usable = item.map(|(item, _)| item).filter(|item| menu.usable(*item));
            return Some(Hit::Menu(usable));
        }
        if let Some(spot) = self.chat.as_ref().and_then(|chat| chat.hit(x, y)) {
            return Some(Hit::Chat(spot));
        }
        let bubble = self.bubble.as_ref()?;
        bubble.frame.is_at(x, y).then_some(Hit::Bubble)
    }

    /// Where the caret in her chat box was last drawn.
    pub fn caret(&self) -> Option<(f64, f64, f64)> {
        self.chat.as_ref()?.caret()
    }

    /// Where the bubble was last drawn, and the menu's items, for `--log`.
    pub fn bubble_box(&self) -> Option<Rect> {
        self.bubble.as_ref().map(|bubble| bubble.frame.place.rect(bubble.frame.scale))
    }

    pub fn chat_box(&self) -> Option<Rect> {
        self.chat.as_ref().map(ChatBox::place)
    }

    pub fn chat_spots(&self) -> Vec<(Spot, Rect)> {
        self.chat.as_ref().map(ChatBox::spots).unwrap_or_default()
    }

    /// Scrolls her answer by so many lines, up if negative. `pages`: by so many times what is seen.
    pub fn scroll(&mut self, lines: f64, pages: f64) {
        if let Some(chat) = &mut self.chat {
            chat.scroll(lines, pages);
        }
    }

    pub fn item_boxes(&self) -> Vec<(Item, Rect)> {
        self.menu.as_ref().map(OpenMenu::items).unwrap_or_default()
    }

    fn draw_bubble(&mut self, scene: &Scene) -> Option<Part> {
        let Some(note) = scene.bubble else {
            self.bubble = None;
            return None;
        };
        let known = self.bubble.take().filter(|bubble| bubble.shows(note, scene));
        let mut bubble = known.unwrap_or_else(|| {
            Bubble::new(note, scene, self.text.get_or_insert_with(|| Text::system(&self.font)))
        });
        bubble.frame.move_to(scene);
        let part = bubble.draw();
        self.bubble = Some(bubble);
        Some(part)
    }

    fn draw_chat(&mut self, scene: &Scene) -> Option<Part> {
        let Some((talk, hover)) = scene.talk else {
            self.chat = None;
            return None;
        };
        let text = self.text.get_or_insert_with(|| Text::system(&self.font));
        let known = self.chat.take().filter(|chat| chat.fits(scene));
        let mut chat = known.unwrap_or_else(|| ChatBox::new(scene, text));
        let part = chat.draw(talk, hover, scene, text);
        self.chat = Some(chat);
        Some(part)
    }

    fn draw_menu(&mut self, scene: &Scene) -> Option<Part> {
        let Some(menu) = scene.menu else {
            self.menu = None;
            return None;
        };
        let known = self.menu.take().filter(|open| open.shows(menu, scene));
        let mut open = known.unwrap_or_else(|| {
            OpenMenu::new(menu, scene, self.text.get_or_insert_with(|| Text::system(&self.font)))
        });
        let part = open.draw(menu.hover);
        self.menu = Some(open);
        Some(part)
    }

    fn draw_hearts(&mut self, scene: &Scene) -> Option<Part> {
        let Some(time) = scene.hearts.filter(|time| (0.0..HEARTS).contains(time)) else {
            self.hearts = None;
            return None;
        };
        let step = (time * HEARTS_PER_SECOND) as i32;
        let head = Px::of(scene.head, scene.scale);
        if !matches!(self.hearts, Some((s, width, _)) if (s, width) == (step, head.w)) {
            self.hearts = Some((step, head.w, hearts(step, head.w as f32)));
        }
        let (_, _, hearts) = self.hearts.as_ref()?;
        let hearts = hearts.clone()?;
        Some(Part { x: hearts.x + head.middle().0, y: hearts.y + head.y, ..hearts })
    }

    fn draw_tune(&mut self, scene: &Scene) -> Option<Part> {
        let Some(time) = scene.tune else {
            self.tune = None;
            return None;
        };
        let step = tune_step(time);
        // The first round starts with nothing in the air, all later ones are the same.
        let step = if step < TUNE_STEPS { step } else { TUNE_STEPS + step % TUNE_STEPS };
        let head = Px::of(scene.head, scene.scale);
        if !matches!(self.tune, Some((s, width, _)) if (s, width) == (step, head.w)) {
            self.tune = Some((step, head.w, tune(step, head.w as f32)));
        }
        let (_, _, tune) = self.tune.as_ref()?;
        let tune = tune.clone()?;
        Some(Part { x: tune.x + head.middle().0, y: tune.y + head.y, ..tune })
    }
}

fn tune_step(time: f64) -> i64 {
    (time * TUNE_PER_SECOND + 1e-6) as i64
}

/// How long the notes stay as they are, `time` seconds after she put her headphones on.
pub fn tune_rests(time: f64) -> f64 {
    (tune_step(time) + 1) as f64 / TUNE_PER_SECOND - time
}

/// Fonts and pictures leave megabytes behind, which glibc would keep for later.
fn give_back() {
    #[cfg(target_env = "gnu")]
    // SAFETY: only gives unused memory back to the system.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// On which side of her the bubble is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Above,
    Left,
    Right,
    Below,
}

/// A box with a tail that points at her.
struct Frame {
    colors: &'static Palette,
    scale: f64,
    area: (f64, f64),
    /// How far she reaches above, left and right of her head.
    reach: Option<[i32; 3]>,
    place: Px,
    shape: Shape,
}

impl Frame {
    fn new(w: i32, h: i32, scene: &Scene) -> Frame {
        let shape = Shape::new(w, h, scene.scale);
        let place = Px { x: 0, y: 0, w, h };
        Frame {
            colors: scene.colors,
            scale: scene.scale,
            area: scene.area,
            reach: None,
            place,
            shape,
        }
    }

    fn resize(&mut self, w: i32, h: i32) {
        (self.place.w, self.place.h) = (w, h);
        self.shape = Shape::new(w, h, self.scale);
    }

    fn move_to(&mut self, scene: &Scene) {
        let px = |v: f64| (v * self.scale).round() as i32;
        let (head, seen) = (Px::of(scene.head, self.scale), Px::of(scene.visible, self.scale));
        let new = [head.y - seen.y, head.x - seen.x, seen.right() - head.right()].map(|v| v.max(0));
        // Her hair moves all the time. The text above it must not.
        let slack = px(10.0);
        let old = self.reach.unwrap_or(new);
        let settle = |(old, new): (i32, i32)| {
            if (new..=new + slack).contains(&old) { old } else { new }
        };
        let reach = [0, 1, 2].map(|side| settle((old[side], new[side])));
        self.reach = Some(reach);
        let [up, left, right] = reach;

        let Px { w, h, .. } = self.place;
        let (width, height, margin) = (px(self.area.0), px(self.area.1), px(MARGIN));
        let into = |v: i32, size: i32, room: i32| v.min(room - margin - size).max(margin);
        let away = |reach: i32| (reach + px(GAP)).max(px(TIP_GAP + TAIL_LENGTH.0));
        let (mid_x, mid_y) = head.middle();
        let spot = |side| match side {
            Side::Above => (into(mid_x - w / 2, w, width), head.y - away(up) - h),
            Side::Below => (into(mid_x - w / 2, w, width), seen.bottom() + px(GAP)),
            Side::Left => (head.x - away(left) - w, into(mid_y - h / 2, h, height)),
            Side::Right => (head.right() + away(right), into(mid_y - h / 2, h, height)),
        };
        let fits = |&side: &Side| {
            let (x, y) = spot(side);
            x >= margin && y >= margin && x + w <= width - margin && y + h <= height - margin
        };
        let sides =
            if left < right { [Side::Left, Side::Right] } else { [Side::Right, Side::Left] };
        let sides = [Side::Above, sides[0], sides[1], Side::Below];
        let side = sides.into_iter().find(fits);
        let (x, y) = spot(side.unwrap_or(Side::Above));
        self.place = Px { x: into(x, w, width), y: into(y, h, height), w, h };

        let from = |v: i32, start: i32| (v - start) as f32;
        let (x, y) = (from(mid_x, self.place.x), from(mid_y, self.place.y));
        let longest = px(TAIL_LENGTH.1) as f32;
        self.shape.tail = match side {
            Some(Side::Above) => {
                let tip = from(head.y - px(TIP_GAP), self.place.y).min(h as f32 + longest);
                Some(self.shape.tail_down(x, tip))
            }
            Some(Side::Right) => {
                let tip = from(head.right() + px(TIP_GAP), self.place.x).max(-longest);
                Some(self.shape.tail_across(0.0, tip, y))
            }
            Some(Side::Left) => {
                let tip = from(head.x - px(TIP_GAP), self.place.x).min(w as f32 + longest);
                Some(self.shape.tail_across(w as f32, tip, y))
            }
            Some(Side::Below) | None => None,
        };
    }

    fn is_at(&self, x: f64, y: f64) -> bool {
        let from = |v: f64, start: i32| (v * self.scale) as f32 - start as f32;
        self.shape.distance(from(x, self.place.x), from(y, self.place.y)) < 0.0
    }
}

struct Bubble {
    text: String,
    from: Option<String>,
    more: usize,
    words: Block,
    heading: Option<Block>,
    badge: Option<Block>,
    frame: Frame,
    drawn: Option<(Shape, Part)>,
}

impl Bubble {
    fn new(note: &Note, scene: &Scene, text: &mut Text) -> Bubble {
        let colors = scene.colors;
        let scale = scene.scale;
        let px = |v: f64| (v * scale).round() as i32;
        let look = |size: f64, line: f64, color| Look {
            size: (size * scale) as f32,
            line: px(line),
            color,
        };
        let beside = 2.0 * (MARGIN + PAD_X);
        let width = px(TEXT_WIDTH.min(scene.area.0 - beside).max(TEXT_SIZE));
        let from = note.from.as_deref().map(str::trim).filter(|from| !from.is_empty());
        let heading =
            from.map(|from| text.draw(from, look(FROM_SIZE, FROM_LINE, colors.rose), width, 1));
        let above = 2.0 * (MARGIN + PAD_Y) + from.map_or(0.0, |_| FROM_LINE);
        let lines = ((scene.area.1 - above) / TEXT_LINE).max(1.0) as usize;
        let words = text.draw(
            &note.text,
            look(TEXT_SIZE, TEXT_LINE, colors.ink),
            width,
            lines.min(TEXT_LINES),
        );
        let badge = (scene.more > 0).then(|| {
            let count = format!("+{}", scene.more.min(99));
            text.draw(&count, look(11.0, BADGE, colors.panel), width, 1)
        });
        let inner = words.width.max(heading.as_ref().map_or(0, |heading| heading.width));
        let w = (inner + 2 * px(PAD_X)).max(px(2.0 * CORNER + TAIL_WIDTH + 4.0));
        let h = words.height + heading.as_ref().map_or(0, |heading| heading.height);
        let h = h.max(px(TEXT_LINE)) + 2 * px(PAD_Y);
        Bubble {
            text: note.text.clone(),
            from: note.from.clone(),
            more: scene.more,
            words,
            heading,
            badge,
            frame: Frame::new(w, h, scene),
            drawn: None,
        }
    }

    /// Whether this bubble is good for the scene, but for its place.
    fn shows(&self, note: &Note, scene: &Scene) -> bool {
        self.frame.colors == scene.colors
            && (&self.text, &self.from, self.more) == (&note.text, &note.from, scene.more)
            && (self.frame.scale, self.frame.area) == (scene.scale, scene.area)
    }

    fn draw(&mut self) -> Part {
        let shape = self.frame.shape;
        if !matches!(&self.drawn, Some((last, _)) if *last == shape) {
            self.drawn = Some((shape, self.paint()));
        }
        let (_, part) = self.drawn.as_ref().expect("just drawn");
        let place = self.frame.place;
        Part { x: part.x + place.x, y: part.y + place.y, ..part.clone() }
    }

    /// The picture, with (0, 0) at the corner of the bubble's body.
    fn paint(&self) -> Part {
        let px = |v: f64| (v * self.frame.scale).round() as i32;
        let w = self.frame.place.w;
        let mut canvas = Canvas::new(self.frame.shape.reach().grown(px(SHADOW + 2.0)));
        let colors = self.frame.colors;
        canvas.panel(&self.frame.shape, colors);
        let mut y = px(PAD_Y);
        if let Some(heading) = &self.heading {
            canvas.write(heading, px(PAD_X), y);
            y += heading.height;
        }
        // A word or two would look lost in the corner of the smallest bubble.
        let alone = self.heading.is_none();
        let x = if alone { (w - self.words.width) / 2 } else { px(PAD_X) };
        canvas.write(&self.words, x, y);
        if let Some(count) = &self.badge {
            let (high, wide) = (px(BADGE), (count.width + px(10.0)).max(px(BADGE)));
            let badge = Px { x: w - wide + px(4.0), y: -px(6.0), w: wide, h: high };
            canvas.pill(badge.grown(px(1.5)), high, colors.panel);
            canvas.pill(badge, high, colors.rose);
            canvas.write(count, badge.x + (wide - count.width) / 2, badge.y);
        }
        canvas.part()
    }
}

/// One line of the menu.
enum Line {
    /// An item, and how it is set.
    Choice(Item, Block, Option<Block>),
    /// Her size between two buttons.
    Size(Block, Block),
}

impl Line {
    fn width(&self, px: impl Fn(f64) -> i32) -> i32 {
        match self {
            Line::Choice(_, label, None) => label.width,
            Line::Choice(_, label, Some(value)) => label.width + px(24.0) + value.width,
            Line::Size(..) => 0,
        }
    }
}

struct OpenMenu {
    colors: &'static Palette,
    /// The menu as last drawn, without its hover.
    menu: Menu,
    scale: f64,
    area: (f64, f64),
    lines: Vec<Line>,
    place: Px,
    drawn: Option<(Option<Item>, Part)>,
}

impl OpenMenu {
    fn new(menu: &Menu, scene: &Scene, text: &mut Text) -> OpenMenu {
        let scale = scene.scale;
        let px = |v: f64| (v * scale).round() as i32;
        let colors = scene.colors;
        let (first, second) =
            (first_page(menu, scale, text, colors), second_page(menu, scale, text, colors));
        let height = |lines: &[Line]| lines.len() as i32 * px(ROW) + 2 * px(MENU_PAD);
        // Both pages are as wide as the wider one, and end at the same height: so the pointer stays
        // on the menu when they change places.
        // Changing Talk mode also changes the value on the settings page. Reserve the longest
        // label so the menu cannot jump to the other side of her when it changes.
        let mut w =
            first.iter().chain(&second).map(|line| line.width(px)).fold(px(180.0), i32::max);
        for row in &second {
            if let Line::Choice(Item::Aloud, label, _) = row {
                let widest = menu_label(SPOKEN_LABEL, colors.rose, scale, text);
                w = w.max(label.width + px(24.0) + widest.width);
            }
        }
        let (w, h) = (w + 2 * px(2.0 * MENU_PAD + 3.0), height(&first));

        let beside = Px::of(menu.beside, scale);
        let (width, room) = (px(scene.area.0), px(scene.area.1));
        let (gap, margin) = (px(MENU_GAP), px(MARGIN));
        let into = |v: i32, size: i32, room: i32| v.min(room - margin - size).max(margin);
        let (mid_x, mid_y) = beside.middle();
        let (right, left) = (beside.right() + gap, beside.x - gap - w);
        let (x, y) = if right + w + margin <= width {
            (right, mid_y - h / 2)
        } else if left >= margin {
            (left, mid_y - h / 2)
        } else {
            (mid_x - w / 2, beside.y - gap - h)
        };
        let mut place = Px { x: into(x, w, width), y: into(y, h, room), w, h };
        let lines = if menu.settings {
            place.h = height(&second);
            place.y += h - place.h;
            second
        } else {
            first
        };
        let menu = Menu { hover: None, ..menu.clone() };
        OpenMenu { menu, colors, scale, area: scene.area, lines, place, drawn: None }
    }

    fn shows(&self, menu: &Menu, scene: &Scene) -> bool {
        self.colors == scene.colors
            && (self.scale, self.area) == (scene.scale, scene.area)
            && self.menu == Menu { hover: None, ..menu.clone() }
    }

    fn usable(&self, item: Item) -> bool {
        match item {
            Item::Smaller => self.menu.can_shrink,
            Item::Larger => self.menu.can_grow,
            _ => true,
        }
    }

    /// Every line and where it is in the menu.
    fn rows(&self) -> impl Iterator<Item = (Px, &Line)> {
        let px = |v: f64| (v * self.scale).round() as i32;
        let (pad, row, w) = (px(MENU_PAD), px(ROW), self.place.w);
        let place = move |index| Px { x: pad, y: pad + index * row, w: w - 2 * pad, h: row };
        (0..).map(place).zip(&self.lines)
    }

    /// The buttons that make her smaller and larger, in their line.
    fn buttons(&self, line: Px) -> [(Item, Px); 2] {
        let px = |v: f64| (v * self.scale).round() as i32;
        let w = px(36.0);
        let more = Px { x: line.right() - w, w, ..line };
        [(Item::Smaller, Px { x: more.x - px(38.0) - w, ..more }), (Item::Larger, more)]
    }

    fn items(&self) -> Vec<(Item, Rect)> {
        let mut items = Vec::new();
        for (place, line) in self.rows() {
            match line {
                Line::Choice(item, ..) => items.push((*item, place)),
                Line::Size(..) => items.extend(self.buttons(place)),
            }
        }
        let place = |spot: Px| spot.moved(self.place.x, self.place.y).rect(self.scale);
        items.into_iter().map(|(item, spot)| (item, place(spot))).collect()
    }

    fn draw(&mut self, hover: Option<Item>) -> Part {
        let hover = hover.filter(|item| self.usable(*item));
        if !matches!(&self.drawn, Some((last, _)) if *last == hover) {
            self.drawn = Some((hover, self.paint(hover)));
        }
        let (_, part) = self.drawn.as_ref().expect("just drawn");
        Part { x: part.x + self.place.x, y: part.y + self.place.y, ..part.clone() }
    }

    fn paint(&self, hover: Option<Item>) -> Part {
        let px = |v: f64| (v * self.scale).round() as i32;
        let shape = Shape::new(self.place.w, self.place.h, self.scale);
        let mut canvas = Canvas::new(shape.reach().grown(px(SHADOW + 2.0)));
        let colors = self.colors;
        canvas.panel(&shape, colors);
        for (row, line) in self.rows() {
            match line {
                Line::Choice(item, label, value) => {
                    if hover == Some(*item) {
                        canvas.pill(row, px(8.0), colors.blush);
                    }
                    canvas.write(label, row.x + px(9.0), row.y);
                    if let Some(value) = value {
                        canvas.write(value, row.right() - px(9.0) - value.width, row.y);
                    }
                }
                Line::Size(label, height) => {
                    let buttons = self.buttons(row);
                    let [(_, less), (_, more)] = buttons;
                    canvas.write(label, row.x + px(9.0), row.y);
                    let room = more.x - less.right() - height.width;
                    canvas.write(height, less.right() + room / 2, row.y);
                    self.paint_buttons(&mut canvas, buttons, hover);
                }
            }
        }
        canvas.part()
    }

    fn paint_buttons(&self, canvas: &mut Canvas, buttons: [(Item, Px); 2], hover: Option<Item>) {
        let px = |v: f64| (v * self.scale).round() as i32;
        let colors = self.colors;
        let radius = px(8.0);
        for (item, row) in buttons {
            // The sign is drawn on whole pixels, which no font promises: for that, the middle of
            // everything has to be the same.
            let thick = px(1.5);
            let even = |v: f64| px(v) - (px(v) - thick) % 2;
            let (w, h, long) = (even(30.0), even(24.0), even(9.0));
            let button = Px { x: row.x + (row.w - w) / 2, y: row.y + (row.h - h) / 2, w, h };
            let usable = self.usable(item);
            let back = if hover == Some(item) { colors.blush } else { colors.button };
            if usable {
                canvas.pill(button, radius, back);
            }
            let ink = if usable { colors.ink } else { colors.faint };
            let (x, y) = (button.x + (w - long) / 2, button.y + (h - thick) / 2);
            canvas.pill(Px { x, y, w: long, h: thick }, 0, ink);
            if item == Item::Larger {
                let (x, y) = (x + (long - thick) / 2, y - (long - thick) / 2);
                canvas.pill(Px { x, y, w: thick, h: long }, 0, ink);
            }
        }
    }
}

fn first_page(menu: &Menu, scale: f64, text: &mut Text, colors: &Palette) -> Vec<Line> {
    let mode = menu.tuning.aloud.map(|replies| {
        let value = if replies == Replies::Always { "on" } else { "off" };
        menu_label(value, colors.rose, scale, text)
    });
    let mut label = |label: &str| menu_label(label, colors.ink, scale, text);
    let quiet = if menu.quiet { "End do not disturb" } else { "Do not disturb for 1 hour" };
    let mut lines = Vec::new();
    if menu.talk {
        lines.push(Line::Choice(Item::Talk, label("Talk to me"), None));
        if let Some(mode) = mode {
            lines.push(Line::Choice(Item::TalkMode, label("Talk mode"), Some(mode)));
        }
    }
    lines.push(Line::Choice(Item::Status, label("What's going on?"), None));
    if menu.talk {
        lines.push(Line::Choice(Item::Remind, label("Remind me…"), None));
    }
    let focus = match menu.focus {
        Some(left) => format!("End focus ({left} min left)"),
        None => format!("Focus for {FOCUS} minutes"),
    };
    lines.push(Line::Choice(Item::Focus, label(&focus), None));
    lines.push(Line::Choice(Item::Hide, label(&hide_label(menu.hide_minutes)), None));
    lines.push(Line::Choice(Item::Quiet, label(quiet), None));
    lines.push(Line::Size(label("Size"), label(&format!("{:.0}", menu.height))));
    lines.push(Line::Choice(Item::Settings, label("Settings"), None));
    lines.push(Line::Choice(Item::Quit, label("Quit"), None));
    lines
}

const SPOKEN_LABEL: &str = "if you spoke";

fn second_page(menu: &Menu, scale: f64, text: &mut Text, colors: &Palette) -> Vec<Line> {
    let tuning = menu.tuning;
    let on = |on: bool| if on { "on" } else { "off" };
    let activity = match tuning.activity {
        Activity::Calm => "calm",
        Activity::Normal => "normal",
        Activity::Lively => "lively",
    };
    let aloud = tuning.aloud.map(|replies| match replies {
        Replies::Spoken => SPOKEN_LABEL,
        Replies::Always => "always",
        Replies::Never => "never",
    });
    let rows = [
        (Item::Activity, "Activity", Some(activity)),
        (Item::Music, "Listen to music", tuning.music.map(on)),
        (Item::Breaks, "Suggest breaks", Some(on(tuning.breaks))),
        (Item::Attention, "Ask for attention", Some(on(tuning.attention))),
        (Item::Aloud, "Read answers aloud", aloud),
    ];
    let mut lines = Vec::new();
    for (item, label, value) in rows {
        if let Some(value) = value {
            let label = menu_label(label, colors.ink, scale, text);
            let value = menu_label(value, colors.rose, scale, text);
            lines.push(Line::Choice(item, label, Some(value)));
        }
    }
    lines.push(Line::Choice(Item::Back, menu_label("Back", colors.ink, scale, text), None));
    lines
}

fn menu_label(label: &str, color: Color, scale: f64, text: &mut Text) -> Block {
    let px = |v: f64| (v * scale).round() as i32;
    text.draw(label, Look { size: (TEXT_SIZE * scale) as f32, line: px(ROW), color }, px(400.0), 1)
}

fn hide_label(minutes: f64) -> String {
    let minutes = minutes.round() as i64;
    let (count, unit) =
        if minutes % 60 == 0 { (minutes / 60, "hour") } else { (minutes, "minute") };
    match count {
        0 => "Hide".into(),
        1 => format!("Hide for 1 {unit}"),
        _ => format!("Hide for {count} {unit}s"),
    }
}

/// A rounded box from (0, 0) to (w, h), perhaps with a tail.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    w: f32,
    h: f32,
    /// Device pixels to a logical one.
    unit: f32,
    tail: Option<[(f32, f32); 3]>,
}

impl Shape {
    fn new(w: i32, h: i32, scale: f64) -> Shape {
        Shape { w: w as f32, h: h as f32, unit: scale as f32, tail: None }
    }

    /// A tail from the bottom to height `tip`, as close to `x` as the corners allow.
    fn tail_down(&self, x: f32, tip: f32) -> [(f32, f32); 3] {
        let half = TAIL_WIDTH as f32 / 2.0 * self.unit;
        let corner = CORNER as f32 * self.unit;
        let root = x.clamp(corner + half, self.w - corner - half);
        let tip_x = x.clamp(root - half, root + half);
        let inside = self.h - TAIL_ROOT as f32 * self.unit;
        [(root - half, inside), (root + half, inside), (tip_x, tip)]
    }

    /// A tail from the side at `edge` to `tip`, as close to `y` as the corners allow.
    fn tail_across(&self, edge: f32, tip: f32, y: f32) -> [(f32, f32); 3] {
        let half = TAIL_WIDTH as f32 / 2.0 * self.unit;
        let corner = CORNER as f32 * self.unit;
        let root = y.max(corner + half).min((self.h - corner - half).max(self.h / 2.0));
        let tip_y = y.clamp(root - half, root + half);
        let inside = edge + (edge - tip).signum() * TAIL_ROOT as f32 * self.unit;
        [(inside, root - half), (inside, root + half), (tip, tip_y)]
    }

    /// How far a point is outside; less than 0 inside.
    fn distance(&self, x: f32, y: f32) -> f32 {
        let body = round_box(
            x - self.w / 2.0,
            y - self.h / 2.0,
            self.w,
            self.h,
            CORNER as f32 * self.unit,
        );
        // Joined with a soft curve instead of a sharp corner.
        let soft = 5.0 * self.unit;
        let Some(tail) = self.tail.filter(|_| body > -soft) else { return body };
        let round = 1.5 * self.unit;
        let tail = triangle(x, y, tail) - round;
        let near = (soft - (body - tail).abs()).max(0.0) / soft;
        body.min(tail) - near * near * soft / 4.0
    }

    /// Whether a point is so far inside that no edge can matter: true for most of them, and fast.
    fn is_core(&self, x: f32, y: f32) -> bool {
        let (edge, corner) = (3.0 * self.unit, CORNER as f32 * self.unit);
        let (x, y) = (x.min(self.w - x), y.min(self.h - y));
        x.min(y) > edge && x.max(y) > corner
    }

    /// The box around body and tail.
    fn reach(&self) -> Px {
        let body = Px { x: 0, y: 0, w: self.w as i32, h: self.h as i32 };
        let tail = self.tail.into_iter().flatten().map(|(x, y)| Px {
            x: x.floor() as i32,
            y: y.floor() as i32,
            w: 1,
            h: 1,
        });
        tail.fold(body, Px::union)
    }
}

/// `hypot` guards against numbers that don't occur here, and takes ten times as long.
fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// Distance to a box with round corners around (0, 0).
fn round_box(x: f32, y: f32, w: f32, h: f32, radius: f32) -> f32 {
    let radius = radius.min(w / 2.0).min(h / 2.0);
    let (x, y) = (x.abs() - w / 2.0 + radius, y.abs() - h / 2.0 + radius);
    length(x.max(0.0), y.max(0.0)) + x.max(y).min(0.0) - radius
}

fn triangle(x: f32, y: f32, corners: [(f32, f32); 3]) -> f32 {
    let (mut nearest, mut inside) = (f32::INFINITY, true);
    let [a, b, c] = corners;
    let turn = ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).signum();
    for (from, to) in [(a, b), (b, c), (c, a)] {
        let (along, off) = ((to.0 - from.0, to.1 - from.1), (x - from.0, y - from.1));
        let square = (along.0 * along.0 + along.1 * along.1).max(1e-6);
        let t = ((off.0 * along.0 + off.1 * along.1) / square).clamp(0.0, 1.0);
        nearest = nearest.min(length(off.0 - along.0 * t, off.1 - along.1 * t));
        inside &= (along.0 * off.1 - along.1 * off.0) * turn >= 0.0;
    }
    if inside { -nearest } else { nearest }
}

/// Distance to a heart one unit wide around (0, 0), after Inigo Quilez.
fn heart(x: f32, y: f32) -> f32 {
    let (x, y) = (x.abs(), 0.55 - y);
    if x + y > 1.0 {
        return length(x - 0.25, y - 0.75) - 0.125f32.sqrt();
    }
    let down = 0.5 * (x + y).max(0.0);
    length(x, y - 1.0).min(length(x - down, y - down)) * (x - y).signum()
}

fn segment(x: f32, y: f32, from: (f32, f32), to: (f32, f32)) -> f32 {
    let (along, off) = ((to.0 - from.0, to.1 - from.1), (x - from.0, y - from.1));
    let square = along.0 * along.0 + along.1 * along.1;
    let t = ((off.0 * along.0 + off.1 * along.1) / square).clamp(0.0, 1.0);
    length(off.0 - along.0 * t, off.1 - along.1 * t)
}

/// About the distance to the leaning oval at the foot of a note.
fn note_head(x: f32, y: f32) -> f32 {
    let (x, y) = (x * 0.92 - y * 0.39, x * 0.39 + y * 0.92);
    (length(x / 0.21, y / 0.155) - 1.0) * 0.155
}

/// Distance to an eighth note, one unit high around (0, 0).
fn quaver(x: f32, y: f32) -> f32 {
    let stem = segment(x, y, (0.05, 0.3), (0.05, -0.42)) - 0.05;
    let flag = segment(x, y, (0.05, -0.41), (0.27, -0.2)) - 0.07;
    let end = segment(x, y, (0.27, -0.2), (0.27, 0.0)) - 0.05;
    note_head(x + 0.11, y - 0.32).min(stem).min(flag).min(end)
}

/// Distance to two eighth notes under one beam.
fn quavers(x: f32, y: f32) -> f32 {
    let stem = |at: f32, up: f32| segment(x, y, (at, 0.3 - up), (at, -0.36 - up)) - 0.05;
    let beam = segment(x, y, (-0.17, -0.34), (0.39, -0.42)) - 0.085;
    let heads = note_head(x + 0.33, y - 0.34).min(note_head(x - 0.23, y - 0.26));
    heads.min(stem(-0.17, 0.0)).min(stem(0.39, 0.08)).min(beam)
}

/// Tells how far a point is from a form of size one around (0, 0).
type Form = fn(f32, f32) -> f32;

/// A little thing in the air. Places are device pixels.
struct Floating {
    x: f32,
    y: f32,
    size: f32,
    alpha: f32,
    lean: f32,
    form: Form,
}

impl Floating {
    fn place(&self) -> Px {
        let half = (self.size * 0.75).ceil() as i32 + 2;
        Px { x: self.x.round() as i32, y: self.y.round() as i32, w: 0, h: 0 }.grown(half)
    }
}

/// All of them in one picture, with a white edge that shows them on any background.
fn float(shown: &[Floating], color: Color) -> Option<Part> {
    let mut canvas = Canvas::new(shown.iter().map(Floating::place).reduce(Px::union)?);
    for thing in shown {
        let Floating { x, y, size, alpha, lean, form } = *thing;
        let edge = (size * 0.09).max(1.0);
        canvas.paint(thing.place(), |px, py| {
            let (dx, dy) = ((px - x) / size, (py - y) / size);
            let distance =
                form(dx * lean.cos() + dy * lean.sin(), dy * lean.cos() - dx * lean.sin());
            let distance = distance * size;
            (mix(WHITE, color, cover(distance)), cover(distance - edge) * alpha)
        });
    }
    Some(canvas.part())
}

/// The hearts at a time step, from the middle of the top of a head this wide.
fn hearts(step: i32, head: f32) -> Option<Part> {
    /// Start in seconds, place in head widths, size, way up, and sway.
    const EACH: [(f32, f32, f32, f32, f32); 5] = [
        (0.0, -0.2, 1.0, 1.0, 0.0),
        (0.1, 0.36, 0.8, 0.8, 2.0),
        (0.2, -0.62, 0.75, 0.7, 4.0),
        (0.32, 0.08, 1.15, 1.1, 1.0),
        (0.45, 0.68, 0.8, 0.95, 3.0),
    ];
    let time = step as f32 / HEARTS_PER_SECOND as f32;
    let life = HEARTS as f32 - 0.45;
    let mut shown = Vec::new();
    for (start, place, size, way, sway) in EACH {
        let age = (time - start) / life;
        if !(0.0..1.0).contains(&age) || age == 0.0 {
            continue;
        }
        let up = 1.0 - (1.0 - age).powf(1.7);
        let grown = (age / 0.18).min(1.0);
        shown.push(Floating {
            x: head * (place + 0.05 * (age * 6.0 + sway).sin()),
            y: head * (0.1 - 1.05 * way * up),
            size: head * 0.23 * size * (0.4 + 0.6 * grown),
            alpha: grown.min((1.0 - age) / 0.4).min(1.0),
            lean: 0.25 * (age * 5.0 + sway).cos(),
            form: heart,
        });
    }
    float(&shown, PINK)
}

/// The notes at a time step, from the middle of the top of a head this wide.
fn tune(step: i64, head: f32) -> Option<Part> {
    /// Start as a share of the round, place in head widths, size, sway, and form.
    const EACH: [(f32, f32, f32, f32, Form); 4] = [
        (0.0, 0.8, 1.0, 0.0, quaver),
        (0.25, -0.92, 1.05, 2.0, quavers),
        (0.5, 0.94, 1.05, 4.0, quavers),
        (0.75, -0.82, 0.95, 1.0, quaver),
    ];
    /// The part of the round that each is in the air.
    const LIFE: f32 = 0.7;
    let round = step as f32 / TUNE_STEPS as f32;
    let mut shown = Vec::new();
    for (start, place, size, sway, form) in EACH {
        let age = (round - start).fract() / LIFE;
        if age <= 0.0 || age >= 1.0 {
            continue;
        }
        let grown = (age / 0.2).min(1.0);
        shown.push(Floating {
            x: head * (place + place.signum() * 0.1 * age + 0.04 * (age * 7.0 + sway).sin()),
            y: head * (0.5 - 0.75 * age),
            size: head * 0.31 * size * (0.5 + 0.5 * grown),
            alpha: grown.min((1.0 - age) / 0.35).min(1.0),
            lean: 0.2 * (age * 6.0 + sway).cos(),
            form,
        });
    }
    float(&shown, LILAC)
}

/// How much of a pixel is inside, going by the distance of its middle to the edge.
fn cover(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

fn mix(from: Color, to: Color, share: f32) -> Color {
    let mix = |i: usize| f32::from(from[i]) * (1.0 - share) + f32::from(to[i]) * share;
    [0, 1, 2].map(|i| (mix(i) + 0.5) as u8)
}

/// A sprite being painted. Its top left pixel is at `x`, `y`.
struct Canvas {
    x: i32,
    y: i32,
    sprite: Sprite,
}

impl Canvas {
    fn new(place: Px) -> Canvas {
        let (width, height) = (place.w.max(0) as u32, place.h.max(0) as u32);
        let pixels = vec![0; width as usize * height as usize * 4];
        Canvas { x: place.x, y: place.y, sprite: Sprite { width, height, pixels } }
    }

    fn part(self) -> Part {
        Part { sprite: Rc::new(self.sprite), x: self.x, y: self.y }
    }

    /// The part of the row `y` from `x` on that is `width` wide, and how much of its start is
    /// outside.
    fn row(&mut self, x: i32, y: i32, width: i32) -> Option<(usize, &mut [u8])> {
        let (wide, high) = (self.sprite.width as i32, self.sprite.height as i32);
        let (x, y) = (x - self.x, y - self.y);
        let (from, to) = (x.max(0), (x + width).min(wide));
        if from >= to || !(0..high).contains(&y) {
            return None;
        }
        let start = (y * wide) as usize * 4;
        let range = start + from as usize * 4..start + to as usize * 4;
        Some(((from - x) as usize, &mut self.sprite.pixels[range]))
    }

    /// Paints what `shade` says for the middle of each pixel: a colour, and how much of it.
    fn paint(&mut self, place: Px, shade: impl Fn(f32, f32) -> (Color, f32)) {
        for y in place.y..place.bottom() {
            let Some((skipped, row)) = self.row(place.x, y, place.w) else { continue };
            for (x, pixel) in (place.x + skipped as i32..).zip(row.as_chunks_mut::<4>().0) {
                let (color, share) = shade(x as f32 + 0.5, y as f32 + 0.5);
                if share > 0.0 {
                    over(pixel, color, (share * 255.0 + 0.5) as u8);
                }
            }
        }
    }

    fn pill(&mut self, place: Px, radius: i32, color: Color) {
        let (w, h) = (place.w as f32, place.h as f32);
        let (x, y) = (place.x as f32 + w / 2.0, place.y as f32 + h / 2.0);
        self.paint(place, |px, py| (color, cover(round_box(px - x, py - y, w, h, radius as f32))));
    }

    /// Two crossed lines in the middle of a box, so wide.
    fn cross(&mut self, place: Px, wide: i32, thick: f32, color: Color) {
        let (x, y) = (place.x as f32 + place.w as f32 / 2.0, place.y as f32 + place.h as f32 / 2.0);
        let half = wide as f32 / 2.0;
        self.paint(place, |px, py| {
            let (px, py) = (px - x, py - y);
            let one = segment(px, py, (-half, -half), (half, half));
            let two = segment(px, py, (-half, half), (half, -half));
            (color, cover(one.min(two) - 0.75 * thick))
        });
    }

    /// A small microphone in the middle of a box, `size` high.
    fn microphone(&mut self, place: Px, size: f32, color: Color) {
        let (x, y) = (place.x as f32 + place.w as f32 / 2.0, place.y as f32 + place.h as f32 / 2.0);
        self.paint(place, |px, py| {
            let (px, py) = ((px - x) / size, (py - y) / size);
            let head = segment(px, py, (0.0, -0.32), (0.0, -0.04)) - 0.17;
            // The lower half of a ring around it, on a foot.
            let holder = if py > -0.04 {
                (length(px, py + 0.04) - 0.3).abs()
            } else {
                length(px.abs() - 0.3, py + 0.04)
            };
            let foot = segment(px, py, (0.0, 0.26), (0.0, 0.46));
            let base = segment(px, py, (-0.16, 0.46), (0.16, 0.46));
            (color, cover(head.min(holder.min(foot).min(base) - 0.045) * size))
        });
    }

    /// A panel with an outline and a hint of a shadow.
    fn panel(&mut self, shape: &Shape, colors: &Palette) {
        let line = shape.unit.round().max(1.0);
        let (deep, drop) = (SHADOW as f32 * shape.unit, 1.5 * shape.unit);
        let place = shape.reach().grown(deep as i32 + 2);
        // The core is done with the shadow and then left alone.
        self.paint(place, |x, y| {
            if shape.is_core(x, y) {
                return (colors.panel, 1.0);
            }
            let far = (shape.distance(x, y - drop) / deep).clamp(0.0, 1.0);
            (colors.shade, 0.1 * (1.0 - far) * (1.0 - far))
        });
        self.paint(place, |x, y| {
            if shape.is_core(x, y) {
                return (colors.panel, 0.0);
            }
            let distance = shape.distance(x, y);
            (mix(colors.outline, colors.panel, cover(distance + line)), cover(distance))
        });
    }

    /// Text with the corner of its first line at `x`, `y`.
    fn write(&mut self, block: &Block, x: i32, y: i32) {
        self.put(&block.sprite, x - block.pad, y - block.pad);
    }

    /// Another picture, over what is there.
    fn put(&mut self, sprite: &Sprite, x: i32, y: i32) {
        let bytes = sprite.width as usize * 4;
        for (y, from) in (y..).zip(sprite.pixels.chunks_exact(bytes.max(1))) {
            let Some((skipped, row)) = self.row(x, y, sprite.width as i32) else { continue };
            let from = &from.as_chunks::<4>().0[skipped..];
            for (to, from) in row.as_chunks_mut::<4>().0.iter_mut().zip(from) {
                match from[3] {
                    0 => {}
                    255 => *to = *from,
                    alpha => {
                        for (to, from) in to.iter_mut().zip(from) {
                            let under = u32::from(*to) * (255 - u32::from(alpha)) + 127;
                            *to = (u32::from(*from) + under / 255).min(255) as u8;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::message::{Heard, Words};
    use crate::pack::{Art, Clip, Facing, Pack};

    /// Saves pictures of real scenes to work/preview-out, to be looked at:
    /// `cargo test previews -- --ignored`.
    #[test]
    #[ignore = "writes pictures"]
    fn previews() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let out = root.join("work/preview-out");
        std::fs::create_dir_all(&out).unwrap();
        for scale in [1.0, 1.5] {
            let pack = Pack::open(&shown_pack()).unwrap();
            let mut stage =
                Stage { art: pack.load(160.0, scale).unwrap(), scale, out: out.clone() };
            stage.previews();
        }
    }

    /// The character to show: the folder in the variable `PACK`, or ours.
    fn shown_pack() -> PathBuf {
        let ours = || Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/unity-chan");
        std::env::var_os("PACK").map_or_else(ours, PathBuf::from)
    }

    /// The same for the music, to work/music-notes.
    #[test]
    #[ignore = "writes pictures"]
    fn music_previews() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let out = root.join("work/music-notes");
        std::fs::create_dir_all(&out).unwrap();
        for (name, scale) in [("unity-chan", 1.0), ("unity-chan", 1.5), ("placeholder", 1.0)] {
            let dir =
                if name == "unity-chan" { shown_pack() } else { root.join("assets").join(name) };
            let pack = Pack::open(&dir).unwrap();
            let mut stage =
                Stage { art: pack.load(160.0, scale).unwrap(), scale, out: out.clone() };
            let (area, low) = ((300.0, 300.0), (150.0, 290.0));
            for step in [6, 14, 22, 50, 56, 62, 68, 74, 80, 86, 92] {
                let clip = Some((Clip::Listen, step as u32 % 12));
                let tune = Some((f64::from(step) + 0.5) / TUNE_PER_SECOND);
                let show = Show { clip, tune, ..Show::default() };
                stage.save(&format!("{name}-{step:02}"), area, low, &show);
                if step == 68 {
                    let text = Some("The build finished after 12 minutes.");
                    let show = Show { text, hearts: Some(0.6), ..show };
                    stage.save(&format!("{name}-all"), area, low, &show);
                }
            }
        }
    }

    /// Her picture is a plain box here: 60 x 100, with a head of 40 x 40.
    fn sprite(scale: f64) -> Rc<Sprite> {
        let (width, height) = ((60.0 * scale) as u32, (100.0 * scale) as u32);
        Rc::new(Sprite { width, height, pixels: vec![255; (width * height * 4) as usize] })
    }

    fn scene(her: &Rc<Sprite>, x: f64, y: f64, scale: f64, area: (f64, f64)) -> Scene<'_> {
        let at = |v: f64| (v * scale).round() / scale;
        let (x, y) = (at(x), at(y));
        let visible = Rect { x, y, w: 60.0, h: 100.0 };
        let head = Rect { x: x + 10.0, y: y + 5.0, w: 40.0, h: 40.0 };
        let her = (her, x, y);
        Scene {
            colors: &LIGHT,
            area,
            scale,
            her,
            visible,
            head,
            bubble: None,
            more: 0,
            menu: None,
            talk: None,
            now: 0.0,
            hearts: None,
            tune: None,
        }
    }

    fn note(text: &str) -> Note {
        Note { text: text.into(), from: Some("make".into()), ..Note::default() }
    }

    fn menu(beside: Rect) -> Menu {
        let height = 160.0;
        let (can_shrink, can_grow) = (true, true);
        Menu {
            beside,
            hover: None,
            talk: true,
            focus: None,
            quiet: false,
            hide_minutes: 60.0,
            height,
            can_shrink,
            can_grow,
            tuning: TUNING,
            settings: false,
        }
    }

    const TUNING: Tuning = Tuning {
        activity: Activity::Normal,
        music: Some(true),
        attention: false,
        breaks: true,
        aloud: Some(Replies::Spoken),
    };

    fn blind() -> Overlay {
        Overlay { text: Some(Text::blind()), ..Overlay::default() }
    }

    fn overlap(a: Rect, b: Rect) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    fn within(inner: Rect, area: (f64, f64)) -> bool {
        inner.x >= 0.0
            && inner.y >= 0.0
            && inner.x + inner.w <= area.0
            && inner.y + inner.h <= area.1
    }

    fn middle(rect: Rect) -> (f64, f64) {
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    /// The alpha of a picture at a place in logical pixels.
    fn alpha(picture: &Picture, at: (f64, f64), scale: f64) -> u8 {
        pixel(picture, at, scale)[3]
    }

    fn pixel(picture: &Picture, (x, y): (f64, f64), scale: f64) -> [u8; 4] {
        let at = |v: f64, start: f64| ((v - start) * scale) as i64;
        let (x, y) = (at(x, picture.x), at(y, picture.y));
        let (w, h) = (i64::from(picture.sprite.width), i64::from(picture.sprite.height));
        if (0..w).contains(&x) && (0..h).contains(&y) {
            picture.sprite.pixels.as_chunks::<4>().0[(y * w + x) as usize]
        } else {
            [0; 4]
        }
    }

    const AREA: (f64, f64) = (1000.0, 700.0);
    const LONG: &str = "She has something to tell that takes a few lines to read, and then some. \
        Whatever it is, all of it has to be on the screen, and none of it on her face.";

    #[test]
    fn alone_she_is_not_copied() {
        let her = sprite(1.0);
        let picture = Overlay::default().draw(&scene(&her, 300.0, 600.0, 1.0, AREA));
        assert!(Rc::ptr_eq(&picture.sprite, &her));
        assert_eq!((picture.x, picture.y), (300.0, 600.0));
    }

    #[test]
    fn bubble_and_menu_stay_inside_the_area_and_off_her() {
        let mut overlay = Overlay::default();
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let her = sprite(scale);
            for (x, y) in [
                (0.0, 0.0),
                (470.0, 0.0),
                (940.0, 0.0),
                (0.0, 300.3),
                (940.0, 300.3),
                (0.0, 600.0),
                (-20.0, 600.0),
                (470.7, 600.0),
                (940.0, 600.0),
                (965.0, 600.0),
            ] {
                let case = format!("at {x}, {y}, scale {scale}");
                let mut scene = scene(&her, x, y, scale, AREA);
                let (seen, head) = (scene.visible, scene.head);
                let note = note(LONG);
                (scene.bubble, scene.more) = (Some(&note), 3);
                let picture = overlay.draw(&scene);
                let bubble = overlay.bubble_box().unwrap();
                assert!(within(bubble, AREA), "{case}: {bubble:?}");
                assert!(!overlap(bubble, seen), "{case}: {bubble:?} covers her");
                assert_eq!(alpha(&picture, middle(bubble), scale), 255, "{case}");
                assert_eq!(alpha(&picture, middle(head), scale), 255, "{case}");
                for v in [picture.x * scale, picture.y * scale] {
                    assert!((v - v.round()).abs() < 1e-6, "{case}: {v} is between pixels");
                }

                let first = menu(seen);
                let second = Menu { settings: true, ..first.clone() };
                for menu in [&first, &second] {
                    (scene.bubble, scene.menu) = (None, Some(menu));
                    overlay.draw(&scene);
                    for (item, place) in overlay.item_boxes() {
                        let case = format!("{} {case}: {place:?}", item.name());
                        assert!(within(place, AREA) && !overlap(place, seen), "{case}");
                        assert!(place.h >= 28.0 && place.w >= 28.0, "{case}");
                        let (x, y) = middle(place);
                        assert_eq!(overlay.hit(x, y), Some(Hit::Menu(Some(item))), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_tiny_area_is_no_reason_to_panic() {
        let her = sprite(1.0);
        let mut overlay = Overlay::default();
        for area in [(1.0, 1.0), (60.0, 100.0), (200.0, 150.0)] {
            let mut scene = scene(&her, 0.0, 0.0, 1.0, area);
            let (note, menu) = (note(LONG), menu(scene.visible));
            (scene.bubble, scene.menu) = (Some(&note), Some(&menu));
            overlay.draw(&scene);
        }
    }

    #[test]
    fn nothing_new_gives_the_same_picture() {
        let her = sprite(1.5);
        let mut overlay = blind();
        let (first, second) = (note("one"), note("two"));
        let mut scene = scene(&her, 400.0, 500.0, 1.5, AREA);
        let menu = menu(scene.visible);
        let hover = Menu { hover: Some(Item::Quit), ..menu.clone() };
        let mut last: Option<Picture> = None;
        type Change<'a> = Box<dyn Fn(&mut Scene<'a>) + 'a>;
        let changes: [Change; 9] = [
            Box::new(|scene| scene.bubble = Some(&first)),
            Box::new(|scene| scene.bubble = Some(&second)),
            Box::new(|scene| (scene.bubble, scene.hearts) = (None, Some(0.5))),
            Box::new(|scene| scene.hearts = Some(0.6)),
            Box::new(|scene| (scene.hearts, scene.menu) = (None, Some(&menu))),
            Box::new(|scene| scene.menu = Some(&hover)),
            Box::new(|scene| (scene.menu, scene.tune) = (None, Some(1.0))),
            Box::new(|scene| scene.tune = Some(1.1)),
            Box::new(|scene| (scene.hearts, scene.bubble) = (Some(0.5), Some(&first))),
        ];
        for change in changes {
            change(&mut scene);
            let new = overlay.draw(&scene);
            assert!(last.is_none_or(|last| !Rc::ptr_eq(&last.sprite, &new.sprite)));
            let again = overlay.draw(&scene);
            assert!(Rc::ptr_eq(&again.sprite, &new.sprite));
            assert_eq!((again.x, again.y), (new.x, new.y));
            last = Some(new);
        }
    }

    #[test]
    fn moving_together_changes_only_the_place() {
        let her = sprite(1.0);
        let mut overlay = blind();
        let note = note("hello");
        let mut before = scene(&her, 400.0, 500.0, 1.0, AREA);
        before.bubble = Some(&note);
        let mut after = scene(&her, 410.0, 500.0, 1.0, AREA);
        after.bubble = Some(&note);
        let (before, after) = (overlay.draw(&before), overlay.draw(&after));
        assert!(Rc::ptr_eq(&before.sprite, &after.sprite));
        assert_eq!((after.x, after.y), (before.x + 10.0, before.y));
    }

    #[test]
    fn swaying_hair_does_not_shake_the_text() {
        let her = sprite(1.0);
        let mut overlay = blind();
        let note = note("hello");
        let mut scene = scene(&her, 400.0, 500.0, 1.0, AREA);
        scene.bubble = Some(&note);
        let top = scene.visible.y;
        let mut places = Vec::new();
        for up in [8.0, 6.0, 7.0, 3.0, 8.0, 30.0, 8.0] {
            scene.visible = Rect { y: top - up, h: 100.0 + up, ..scene.visible };
            overlay.draw(&scene);
            places.push(overlay.bubble_box().unwrap());
            assert!(!overlap(places[places.len() - 1], scene.visible));
        }
        assert!(places[..5].iter().all(|place| *place == places[0]), "{places:?}");
        assert_eq!(places[6], places[0], "back down after she stretched");
    }

    #[test]
    fn clicks_find_what_they_are_on() {
        let her = sprite(1.25);
        let mut overlay = blind();
        let mut scene = scene(&her, 400.0, 500.0, 1.25, AREA);
        let note = note("hello");
        scene.bubble = Some(&note);
        overlay.draw(&scene);
        let (x, y) = middle(overlay.bubble_box().unwrap());
        assert_eq!(overlay.hit(x, y), Some(Hit::Bubble));
        let (x, y) = middle(scene.visible);
        assert_eq!(overlay.hit(x, y), None);

        let menu = Menu { can_shrink: false, ..menu(scene.visible) };
        (scene.bubble, scene.menu) = (None, Some(&menu));
        overlay.draw(&scene);
        assert_eq!(overlay.bubble_box(), None);
        for (item, place) in overlay.item_boxes() {
            let (x, y) = middle(place);
            let expected = (item != Item::Smaller).then_some(item);
            assert_eq!(overlay.hit(x, y), Some(Hit::Menu(expected)), "{}", item.name());
        }
        let (_, hide) = overlay.item_boxes()[0];
        assert_eq!(overlay.hit(hide.x + 1.0, hide.y - 2.0), Some(Hit::Menu(None)));
        assert_eq!(overlay.hit(hide.x + 1.0, hide.y - 20.0), None);
        scene.menu = None;
        overlay.draw(&scene);
        assert!(overlay.item_boxes().is_empty() && overlay.hit(hide.x, hide.y).is_none());
    }

    #[test]
    fn the_menu_stays_when_she_grows() {
        let her = sprite(1.0);
        let mut overlay = blind();
        let mut scene = scene(&her, 400.0, 500.0, 1.0, AREA);
        let before = menu(scene.visible);
        scene.menu = Some(&before);
        overlay.draw(&scene);
        let places = overlay.item_boxes();
        let after = Menu { height: 180.0, can_grow: false, ..before.clone() };
        scene.menu = Some(&after);
        (scene.visible, scene.head) = (scene.visible.moved(-9.0, -20.0), scene.head);
        overlay.draw(&scene);
        assert_eq!(overlay.item_boxes(), places);
    }

    #[test]
    fn the_pointer_stays_on_the_menu_when_the_page_changes() {
        let her = sprite(1.0);
        let mut overlay = Overlay::default();
        for (talk, music, aloud) in [(true, Some(true), Some(Replies::Never)), (false, None, None)]
        {
            for y in [0.0, 300.0, 600.0] {
                let mut scene = scene(&her, 400.0, y, 1.0, AREA);
                let tuning = Tuning { music, aloud, ..TUNING };
                let first = Menu { talk, tuning, ..menu(scene.visible) };
                let second = Menu { settings: true, ..first.clone() };
                for (from, to, item) in
                    [(&first, &second, Item::Settings), (&second, &first, Item::Back)]
                {
                    scene.menu = Some(from);
                    overlay.draw(&scene);
                    let boxes = overlay.item_boxes();
                    let (_, place) = boxes.into_iter().find(|(at, _)| *at == item).unwrap();
                    scene.menu = Some(to);
                    overlay.draw(&scene);
                    let (x, y) = middle(place);
                    assert!(matches!(overlay.hit(x, y), Some(Hit::Menu(Some(_)))), "{item:?}");
                }
            }
        }
    }

    #[test]
    fn talk_mode_is_available_only_with_voice_and_stays_under_the_pointer() {
        let her = sprite(1.0);
        let mut overlay = Overlay::default();
        let mut show = |aloud| {
            let mut scene = scene(&her, 400.0, 500.0, 1.0, AREA);
            let tuning = Tuning { aloud, ..TUNING };
            let menu = Menu { tuning, ..menu(scene.visible) };
            scene.menu = Some(&menu);
            overlay.draw(&scene);
            overlay.item_boxes().into_iter().find(|(item, _)| *item == Item::TalkMode)
        };
        assert!(show(None).is_none());
        let off = show(Some(Replies::Spoken));
        assert!(off.is_some());
        assert_eq!(show(Some(Replies::Always)), off);
        assert_eq!(show(Some(Replies::Never)), off);
    }

    #[test]
    fn only_what_she_can_do_can_be_set() {
        let her = sprite(1.0);
        let mut overlay = blind();
        let mut names = |music, aloud| {
            let mut scene = scene(&her, 400.0, 500.0, 1.0, AREA);
            let tuning = Tuning { music, aloud, ..TUNING };
            let menu = Menu { tuning, settings: true, ..menu(scene.visible) };
            scene.menu = Some(&menu);
            overlay.draw(&scene);
            overlay.item_boxes().into_iter().map(|(item, _)| item.name()).collect::<Vec<_>>()
        };
        let all = ["activity", "music", "breaks", "attention", "aloud", "back"];
        assert_eq!(names(Some(false), Some(Replies::Always)), all);
        assert_eq!(names(None, None), ["activity", "breaks", "attention", "back"]);
    }

    #[test]
    fn hearts_float_but_cannot_be_clicked() {
        let her = sprite(1.0);
        let mut scene = scene(&her, 400.0, 500.0, 1.0, AREA);
        scene.hearts = Some(0.7);
        let mut overlay = Overlay::default();
        let picture = overlay.draw(&scene);
        assert_eq!(*Overlay::default().draw(&scene).sprite, *picture.sprite);
        assert!(overlay.text.is_none(), "hearts need no fonts");
        let above = (scene.visible.y - picture.y) as usize * picture.sprite.width as usize;
        let hearts = picture.sprite.pixels.as_chunks::<4>().0[..above].iter();
        let mut solid = (0..).zip(hearts).filter(|(_, pixel)| pixel[3] > 200).peekable();
        assert!(solid.peek().is_some());
        for (at, _) in solid {
            let (x, y) = (at % picture.sprite.width, at / picture.sprite.width);
            assert_eq!(overlay.hit(picture.x + f64::from(x), picture.y + f64::from(y)), None);
        }
        scene.hearts = Some(HEARTS);
        assert!(Rc::ptr_eq(&overlay.draw(&scene).sprite, &her));
    }

    #[test]
    fn music_repeats_without_a_seam() {
        let head = 80.0;
        let picture = |step| tune(step, head).map(|part| (part.place(), part.sprite));
        assert!(picture(0).is_none(), "nothing pops up in the air");
        // How much of the notes is there, all in all.
        let weight = |step| {
            let sum = |part: &Part| {
                part.sprite.pixels.iter().skip(3).step_by(4).map(|a| f64::from(*a)).sum::<f64>()
            };
            tune(step, head).as_ref().map_or(0.0, sum) / 255.0
        };
        let round: Vec<f64> = (TUNE_STEPS..2 * TUNE_STEPS).map(weight).collect();
        let most = round.iter().copied().fold(0.0, f64::max);
        assert!(round.iter().all(|weight| *weight > 0.3 * most), "a gap: {round:?}");
        for step in 0..2 * TUNE_STEPS {
            let next = if step + 1 == 2 * TUNE_STEPS { TUNE_STEPS } else { step + 1 };
            let jump = (weight(next) - weight(step)).abs();
            assert!(jump < 0.3 * most, "{jump} of {most} after step {step}");
        }

        // The time is cut into steps, and the main loop is told how long each one lasts.
        let her = sprite(1.0);
        let mut overlay = Overlay::default();
        let mut scene = scene(&her, 400.0, 500.0, 1.0, AREA);
        let round = TUNE_STEPS as f64 / TUNE_PER_SECOND;
        let mut time = 5.0 * round;
        let mut last = None::<Rc<Sprite>>;
        for _ in 0..TUNE_STEPS {
            scene.tune = Some(time);
            let picture = overlay.draw(&scene).sprite;
            assert!(last.is_none_or(|last| !Rc::ptr_eq(&last, &picture)));
            let rest = tune_rests(time);
            assert!(rest > 0.05 && rest < 0.1, "{rest}");
            scene.tune = Some(time + rest - 0.001);
            assert!(Rc::ptr_eq(&overlay.draw(&scene).sprite, &picture));
            scene.tune = Some(time + 1000.0 * round);
            assert_eq!(*overlay.draw(&scene).sprite, *picture);
            time += rest;
            last = Some(picture);
        }
    }

    #[test]
    fn music_covers_neither_her_nor_the_bubble_and_cannot_be_clicked() {
        for scale in [1.0, 1.5] {
            let her = sprite(scale);
            let mut overlay = blind();
            let mut scene = scene(&her, 400.0, 500.0, scale, AREA);
            let note = note("hello");
            for step in (0..2 * TUNE_STEPS).step_by(3) {
                (scene.bubble, scene.tune) = (Some(&note), None);
                let without = overlay.draw(&scene);
                scene.tune = Some((step as f64 + 0.5) / TUNE_PER_SECOND);
                let with = overlay.draw(&scene);
                let bubble = overlay.bubble_box().unwrap();
                for place in [scene.visible, bubble] {
                    for i in 0..400 {
                        let (x, y) = (f64::from(i % 20) / 20.0, f64::from(i / 20) / 20.0);
                        let at = (place.x + (x + 0.02) * place.w, place.y + (y + 0.02) * place.h);
                        if alpha(&without, at, scale) == 255 {
                            assert_eq!(pixel(&with, at, scale), pixel(&without, at, scale));
                        }
                    }
                }
                // Alone, the notes are there, and a click on them hits nothing.
                scene.bubble = None;
                let picture = overlay.draw(&scene);
                assert!(overlay.text.is_none(), "drawn by hand, without fonts");
                let (w, h) = (picture.sprite.width, picture.sprite.height);
                for (x, y) in (0..h).step_by(3).flat_map(|y| (0..w).step_by(5).map(move |x| (x, y)))
                {
                    let at = |v: u32, start: f64| start + (f64::from(v) + 0.5) / scale;
                    assert_eq!(overlay.hit(at(x, picture.x), at(y, picture.y)), None);
                }
            }
        }
    }

    #[test]
    fn nothing_is_kept_when_nothing_is_shown() {
        let her = sprite(1.0);
        let mut overlay = Overlay::default();
        let mut scene = scene(&her, 400.0, 500.0, 1.0, AREA);
        let (note, menu) = (note("hello"), menu(scene.visible));
        (scene.bubble, scene.menu) = (Some(&note), Some(&menu));
        (scene.hearts, scene.tune) = (Some(0.5), Some(1.0));
        overlay.draw(&scene);
        assert!(overlay.text.is_some());
        (scene.bubble, scene.menu, scene.hearts, scene.tune) = (None, None, None, None);
        assert!(Rc::ptr_eq(&overlay.draw(&scene).sprite, &her));
        assert!(overlay.text.is_none() && overlay.bubble.is_none() && overlay.menu.is_none());
        assert!(
            overlay.tune.is_none()
                && overlay.hearts.is_none()
                && overlay.last.is_none()
                && overlay.untidy
        );
        overlay.draw(&scene);
        assert!(!overlay.untidy);
    }

    #[test]
    fn the_chat_box_stays_inside_the_area_and_off_her() {
        let mut talk = Talk::default();
        talk.ask("why?\nwhy?\nwhy?", 0.0);
        talk.hear(1, Words::Piece("line\n".repeat(40)));
        for _ in 0..9 {
            talk.key(crate::desktop::Key::NewLine, 0.0);
        }
        for (scale, area) in [(1.0, AREA), (1.5, (1280.0, 720.0)), (2.0, (800.0, 600.0))] {
            let her = sprite(scale);
            let mut overlay = blind();
            for x in [0.0, 0.3, 0.6, 1.0] {
                let (x, y) = (x * (area.0 - 60.0), area.1 - 100.0);
                let mut scene = scene(&her, x, y, scale, area);
                scene.talk = Some((&talk, None));
                let picture = overlay.draw(&scene);
                let place = overlay.chat_box().unwrap();
                assert!(within(place, area), "{place:?} in {area:?}");
                assert!(!overlap(place, scene.head));
                assert_eq!(
                    overlay.hit(place.x + 12.0, place.y + place.h / 2.0),
                    Some(Hit::Chat(Spot::Body))
                );
                let spots = overlay.chat_spots();
                assert_eq!(spots.len(), 2);
                for (spot, at) in spots {
                    assert!(at.x >= place.x && at.x + at.w <= place.x + place.w);
                    let (x, y) = middle(at);
                    assert_eq!(overlay.hit(x, y), Some(Hit::Chat(spot)));
                    assert_eq!(alpha(&picture, (x, y), scale), 255);
                }
            }
        }
    }

    #[test]
    fn an_open_microphone_can_always_be_seen() {
        for scale in [1.0, 1.5] {
            let her = sprite(scale);
            let mut overlay = blind();
            let mut talk = Talk::new(true);
            let mut draw = |talk: &Talk| {
                let mut scene = scene(&her, 400.0, 600.0, scale, AREA);
                scene.talk = Some((talk, None));
                let picture = overlay.draw(&scene);
                let mut spots = overlay.chat_spots().into_iter();
                let (_, place) = spots.find(|(spot, _)| *spot == Spot::Microphone).unwrap();
                assert!(within(place, AREA));
                let (x, y) = middle(place);
                assert_eq!(overlay.hit(x, y), Some(Hit::Chat(Spot::Microphone)));
                // Beside the picture of the microphone, inside its button.
                pixel(&picture, (x - 7.5, y + 1.0), scale)
            };
            let closed = draw(&talk);
            talk.microphone();
            assert_eq!(draw(&talk), closed);
            talk.listen(Heard::Listening, 0.0);
            assert_eq!(draw(&talk), [LIGHT.rose[2], LIGHT.rose[1], LIGHT.rose[0], 255]);
            for _ in 0..2 * crate::talk::LEVELS {
                talk.listen(Heard::Level(1.0), 0.0);
                draw(&talk);
            }
            talk.listen(Heard::Thinking, 0.0);
            assert_eq!(draw(&talk), closed);
        }
    }

    #[test]
    fn open_panels_follow_the_desktop_without_moving_or_losing_scroll() {
        let her = sprite(1.0);
        let mut overlay = blind();
        let mut scene = scene(&her, 400.0, 600.0, 1.0, AREA);
        let menu = menu(scene.visible);
        let settings = Menu { settings: true, ..menu.clone() };
        let note = note("Hello");
        let mut talk = Talk::default();
        talk.ask("why?", 0.0);
        talk.hear(1, Words::Piece("line\n".repeat(40)));
        for (page, bubble, chat) in [
            (Some(&menu), None, None),
            (Some(&settings), None, None),
            (None, Some(&note), None),
            (None, None, Some((&talk, None))),
        ] {
            (scene.menu, scene.bubble, scene.talk) = (page, bubble, chat);
            overlay.draw(&scene);
            if chat.is_some() {
                overlay.scroll(-5.0, 0.0);
            }
            let light = overlay.draw(&scene);
            let places = |o: &Overlay| (o.item_boxes(), o.bubble_box(), o.chat_box());
            let before = places(&overlay);
            scene.colors = &DARK;
            let dark = overlay.draw(&scene);
            assert_eq!(places(&overlay), before);
            let [r, g, b] = DARK.panel;
            assert!(dark.sprite.pixels.as_chunks::<4>().0.contains(&[b, g, r, 255]));
            assert!(Rc::ptr_eq(&overlay.draw(&scene).sprite, &dark.sprite));
            scene.colors = &LIGHT;
            assert!(overlay.draw(&scene).sprite == light.sprite);
        }
    }

    #[test]
    fn a_long_answer_scrolls_and_follows_its_end() {
        let her = sprite(1.0);
        let mut overlay = blind();
        let mut talk = Talk::default();
        talk.ask("why?", 0.0);
        talk.hear(1, Words::Piece("line\n".repeat(40)));
        let mut look = |talk: &Talk, lines: f64, pages: f64| {
            let mut scene = scene(&her, 400.0, 600.0, 1.0, AREA);
            scene.talk = Some((talk, None));
            overlay.draw(&scene);
            overlay.scroll(lines, pages);
            overlay.draw(&scene).sprite.pixels.clone()
        };
        let end = look(&talk, 0.0, 0.0);
        assert_eq!(look(&talk, 5.0, 3.0), end, "there is nothing below");
        let above = look(&talk, -1.0, 0.0);
        assert_ne!(above, end);
        // Reading further up is not disturbed by what comes.
        let top = look(&talk, 0.0, -99.0);
        assert_eq!(look(&talk, -1.0, 0.0), top);
        assert_eq!(look(&talk, 0.0, 99.0), end);
        // The end is followed again: one line more makes the bar smaller, not the place.
        talk.hear(1, Words::Piece("line\n".repeat(200)));
        let longer = look(&talk, 0.0, 0.0);
        assert_eq!(look(&talk, 1.0, 0.0), longer);
    }

    #[test]
    fn a_quiet_chat_box_is_not_drawn_again() {
        let her = sprite(1.0);
        let mut overlay = blind();
        let mut talk = Talk::default();
        talk.open = true;
        talk.ask("why?", 0.0);
        let mut scene = scene(&her, 400.0, 600.0, 1.0, AREA);
        scene.talk = Some((&talk, None));
        let first = overlay.draw(&scene).sprite;
        assert!(Rc::ptr_eq(&overlay.draw(&scene).sprite, &first));
        // While she thinks, only the dots move.
        let rest = dots_rest(0.0);
        scene.now = rest - 0.001;
        assert!(Rc::ptr_eq(&overlay.draw(&scene).sprite, &first));
        scene.now = rest;
        assert_ne!(overlay.draw(&scene).sprite.pixels, first.pixels);
        for time in [0.0, rest, 1e6 + 0.1, 1e6 + 1.0 / 3.0] {
            assert!((1e-7..=0.34).contains(&dots_rest(time)), "{time}");
        }
        scene.talk = None;
        assert!(Rc::ptr_eq(&overlay.draw(&scene).sprite, &her));
        assert!(overlay.chat_box().is_none() && overlay.chat_spots().is_empty());
    }

    #[test]
    fn hiding_is_told_in_words() {
        let told = [0.0, 1.0, 30.0, 60.0, 90.0, 120.0].map(hide_label);
        assert_eq!(
            told,
            [
                "Hide",
                "Hide for 1 minute",
                "Hide for 30 minutes",
                "Hide for 1 hour",
                "Hide for 90 minutes",
                "Hide for 2 hours"
            ]
        );
    }

    struct Stage {
        art: Art,
        scale: f64,
        out: PathBuf,
    }

    /// What a preview shows besides her.
    #[derive(Default)]
    struct Show<'a> {
        clip: Option<(Clip, u32)>,
        text: Option<&'a str>,
        from: Option<&'a str>,
        more: usize,
        menu: Option<(Option<Item>, bool)>,
        settings: bool,
        hearts: Option<f64>,
        tune: Option<f64>,
        talk: Option<(&'a Talk, Option<Spot>)>,
    }

    impl Stage {
        fn previews(&mut self) {
            let text = |text| Show { text: Some(text), ..Show::default() };
            let area = (420.0, 340.0);
            let low = (210.0, 330.0);
            let build = "The build finished after 12 minutes. All 184 tests passed.";
            self.save("short", area, low, &text("Hi!"));
            self.save("medium", area, low, &text(build));
            let from = Show { from: Some("make"), more: 2, ..text(build) };
            self.save("heading", area, low, &from);
            let long = "She has been told a great deal more than fits here. ".repeat(12);
            self.save("long", area, (210.0, 400.0), &text(&long));
            let lines = "First line\n\nThird line\n4\n5\n6\n7\n8\n9";
            self.save("lines", area, low, &Show { more: 12, ..text(lines) });
            let url =
                "See https://example.org/a/very/long/path/without/any/spaces/in/it/at/all.html";
            self.save("url", area, low, &text(url));
            let nepali = "नमस्ते! तपाईंको काम सकियो 🎉 श्रीमान् क्षेत्री, कृपया विद्यालयको कार्यक्रम हेर्नुहोस्।";
            self.save("nepali", area, low, &Show { from: Some("प्रज्ञा"), ..text(nepali) });
            let mixed = "😀 ❤️ 👩‍💻 🇳🇵 ✅ 1️⃣ done\n日本語です 한국어 中文\nمرحبا بالعالم 123\nΕλληνικά Кириллица ไทย";
            self.save("mixed", area, low, &text(mixed));
            self.save("left", area, (20.0, 330.0), &text(build));
            self.save("right", area, (400.0, 330.0), &text(build));
            self.save("top", (700.0, 340.0), (350.0, 170.0), &text(build));
            let held = Show { clip: Some((Clip::Held, 0)), ..text(build) };
            self.save("held", (700.0, 340.0), (60.0, 20.0), &held);
            let menu = |hover, sizes| Show { menu: Some((hover, sizes)), ..Show::default() };
            // With room for the menu beside her: these two are in the README.
            let wide = (440.0, 340.0);
            self.save("menu", wide, (96.0, 330.0), &menu(Some(Item::Focus), true));
            self.save("menu-left", area, (330.0, 330.0), &menu(Some(Item::Larger), true));
            self.save("menu-off", area, (120.0, 330.0), &menu(None, false));
            let settings = Show { settings: true, ..menu(Some(Item::Music), true) };
            self.save("menu-settings", wide, (96.0, 330.0), &settings);
            self.save("menu-above", (300.0, 340.0), (150.0, 330.0), &menu(None, true));
            self.chats();
            for step in [0.15, 0.4, 0.8, 1.2, 1.5] {
                let happy = Some((Clip::Happy, (step * 12.0) as u32));
                let show = Show { clip: happy, hearts: Some(step), ..Show::default() };
                self.save(&format!("hearts-{step}"), area, low, &show);
            }
        }

        fn chats(&mut self) {
            let area = (440.0, 560.0);
            let low = (220.0, 550.0);
            let mut talk = Talk::default();
            (talk.open, talk.focused) = (true, true);
            let mut show = |name: &str, talk: &Talk, hover| {
                let show = Show { talk: Some((talk, hover)), ..Show::default() };
                self.save(name, area, low, &show);
            };
            show("chat-empty", &talk, None);
            talk.draft.text = "How do I undo my last commit but keep the ch".into();
            talk.draft.caret = talk.draft.text.len();
            show("chat-typing", &talk, None);
            talk.ask("How do I undo my last commit but keep the changes?", 0.0);
            talk.draft = Default::default();
            show("chat-waiting", &talk, None);
            let answer = "Use this:\n\ngit reset --soft HEAD~1\n\nYour changes stay staged, so you can \
                fix them and commit again. If you already pushed it, better use git revert.";
            talk.hear(1, Words::Piece(answer.into()));
            talk.hear(1, Words::Done);
            show("chat-answer", &talk, Some(Spot::New));
            talk.focused = false;
            talk.ask("कस्तो छ?", 0.0);
            talk.hear(2, Words::Piece("म सन्चै छु! तिमीलाई कस्तो छ? 😊 ".repeat(30)));
            show("chat-long", &talk, Some(Spot::Close));
            talk.hear(2, Words::Done);
            talk.ask(
                "And now a very long question that will not fit into two lines. "
                    .repeat(4)
                    .as_str(),
                0.0,
            );
            let why = "The free model is used up for now. Try again later.";
            talk.hear(3, Words::Failed(why.into()));
            show("chat-failed", &talk, None);
            let mut talk = Talk::new(true);
            talk.focused = true;
            show("voice-off", &talk, Some(Spot::Microphone));
            talk.microphone();
            show("voice-opening", &talk, None);
            talk.listen(Heard::Listening, 0.0);
            for step in 0..24 {
                let step = f64::from(step);
                let level = (step * 0.9).sin().abs() * (step * 0.23).sin().abs();
                talk.listen(Heard::Level(level as f32), 0.0);
            }
            show("voice-listening", &talk, Some(Spot::Microphone));
            talk.listen(Heard::Text(String::new()), 0.0);
            show("voice-missed", &talk, None);
            talk.microphone();
            talk.listen(Heard::Text("What does a borrow checker do?".into()), 0.0);
            show("voice-asked", &talk, None);
            let answer = "It makes sure nobody uses your data after it's gone, or changes it while \
                someone else is reading. Strict, but it means well!";
            talk.hear(1, Words::Piece(answer.into()));
            talk.listen(Heard::Speaking(true), 0.0);
            show("voice-speaking", &talk, None);
        }

        /// Both backgrounds beside each other.
        fn save(&mut self, name: &str, area: (f64, f64), at: (f64, f64), show: &Show) {
            let scale = self.scale;
            let (clip, frame) = show.clip.unwrap_or((Clip::Wave, 9));
            let shot = self.art.shot(clip, frame, Facing::Right);
            let snap = |v: f64| (v * scale).round() / scale;
            let note = show.text.map(|text| Note {
                text: text.into(),
                from: show.from.map(str::to_owned),
                ..Note::default()
            });
            let menu = show.menu.map(|(hover, sizes)| Menu {
                beside: shot.visible.moved(at.0, at.1),
                hover,
                talk: true,
                focus: (!sizes).then_some(12),
                quiet: !sizes,
                hide_minutes: 60.0,
                height: 160.0,
                can_shrink: sizes,
                can_grow: true,
                tuning: TUNING,
                settings: show.settings,
            });
            let mut scene = Scene {
                colors: &LIGHT,
                area,
                scale,
                her: (&shot.sprite, snap(at.0 + shot.x), snap(at.1 + shot.y)),
                visible: shot.visible.moved(at.0, at.1),
                head: shot.head.moved(at.0, at.1),
                bubble: note.as_ref(),
                more: show.more,
                menu: menu.as_ref(),
                talk: show.talk,
                now: 0.4,
                hearts: show.hearts,
                tune: show.tune,
            };
            let mut overlay = Overlay::new("Google Sans".into());
            let px = |v: f64| (v * scale).round() as i32;
            let (w, h) = (px(area.0), px(area.1));
            let mut both = image::RgbImage::new(2 * w as u32, h as u32);
            for (side, back, colors) in [(0, [128, 128, 128], &LIGHT), (1, [30, 30, 36], &DARK)] {
                scene.colors = colors;
                let picture = overlay.draw(&scene);
                let mut canvas = Canvas::new(Px { x: 0, y: 0, w, h });
                canvas.paint(Px { x: 0, y: 0, w, h }, |_, _| (back, 1.0));
                canvas.put(&picture.sprite, px(picture.x), px(picture.y));
                for (at, pixel) in (0..).zip(canvas.sprite.pixels.as_chunks::<4>().0) {
                    let (x, y) = (at % w + side * w, at / w);
                    both.put_pixel(x as u32, y as u32, image::Rgb([pixel[2], pixel[1], pixel[0]]));
                }
            }
            both.save(self.out.join(format!("{name}@{scale}.png"))).unwrap();
        }
    }
}
