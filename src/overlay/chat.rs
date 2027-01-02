//! Her chat box: what the user asked, her answer, and the line being typed.

use super::*;
use crate::talk::{Ear, LEVELS, Turn};
use crate::text::Page;

const WIDTH: f64 = 320.0;
const PAD: f64 = 14.0;
const HEAD: f64 = 20.0;
const QUESTION_LINES: usize = 2;
const ANSWER_LINES: usize = 12;
const DRAFT_LINES: usize = 5;
/// Around the text in the field, and between the parts of the box.
const FIELD_X: f64 = 10.0;
const FIELD_Y: f64 = 6.0;
const SPACE: f64 = 7.0;
/// Room for the dots before an answer comes.
const DOTS: f64 = 20.0;
const DOTS_PER_SECOND: f64 = 3.0;

/// The microphone's button, and its picture.
const EAR: f64 = 26.0;
const EAR_SIZE: f64 = 14.0;
/// The bars that show how loud it is.
const BAR: f64 = 3.0;
const BAR_STEP: f64 = 6.0;

/// What can be clicked in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Anywhere else: that takes the keyboard.
    Body,
    New,
    Close,
    Microphone,
}

impl Spot {
    pub fn name(self) -> &'static str {
        match self {
            Spot::Body => "body",
            Spot::New => "new",
            Spot::Close => "close",
            Spot::Microphone => "microphone",
        }
    }
}

/// How long the dots stay as they are.
pub fn dots_rest(time: f64) -> f64 {
    ((time * DOTS_PER_SECOND + 1e-6).floor() + 1.0) / DOTS_PER_SECOND - time
}

/// All that can change the picture, other than the texts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    shape: Shape,
    turn: Turn,
    hover: Option<Spot>,
    focused: bool,
    first: usize,
    caret: usize,
    unfinished: (usize, usize),
    dots: i64,
    ear: Ear,
    missed: bool,
    speaking: bool,
    /// How high the bars of the last sounds are, in pixels.
    bars: [i32; LEVELS],
}

pub struct ChatBox {
    frame: Frame,
    /// Width of all text, and most lines of the answer that have room.
    width: i32,
    most: usize,
    title: Block,
    new: Block,
    hint: Block,
    question: (String, Option<Block>),
    answer: (String, Page),
    draft: (String, Page),
    /// The first line of the answer that is seen. None: its end, also while it grows.
    first: Option<usize>,
    /// Lines seen of the answer and of the draft, and the first of the latter.
    seen: usize,
    typed: (usize, usize),
    has_new: bool,
    /// Room for the microphone at the end of the field. None if she can't listen.
    ear: i32,
    drawn: Option<(Shown, Part)>,
}

impl ChatBox {
    pub fn new(scene: &Scene, text: &mut Text) -> ChatBox {
        let px = |v: f64| (v * scene.scale).round() as i32;
        let width = px(WIDTH.min(scene.area.0 - 2.0 * (MARGIN + PAD)).max(60.0));
        let colors = scene.colors;
        let (title, new, hint) = Self::labels(scene.scale, width, colors, text);
        let empty = |text: &mut Text| {
            text.page("", look(scene.scale, TEXT_SIZE, TEXT_LINE, colors.ink), width)
        };
        // All but the answer, at its largest.
        let rest =
            HEAD + (QUESTION_LINES + DRAFT_LINES + 1) as f64 * TEXT_LINE + 2.0 * PAD + 3.0 * SPACE;
        let most = ((scene.area.1 - 2.0 * MARGIN - rest - 40.0) / TEXT_LINE).max(1.0) as usize;
        ChatBox {
            frame: Frame::new(width + 2 * px(PAD), px(100.0), scene),
            width,
            most: most.min(ANSWER_LINES),
            title,
            new,
            hint,
            question: (String::new(), None),
            answer: (String::new(), empty(text)),
            draft: (String::new(), empty(text)),
            first: None,
            seen: 0,
            typed: (0, 1),
            has_new: false,
            ear: if scene.talk.is_some_and(|(talk, _)| talk.voice) { px(EAR) } else { 0 },
            drawn: None,
        }
    }

    fn labels(scale: f64, width: i32, colors: &Palette, text: &mut Text) -> (Block, Block, Block) {
        let small = |color| look(scale, FROM_SIZE, HEAD, color);
        (
            text.draw("Sidekick", small(colors.rose), width, 1),
            text.draw("New chat", small(colors.grey), width, 1),
            text.draw(
                "Ask me, or: remind me in 20 min to…",
                look(scale, TEXT_SIZE, TEXT_LINE, colors.faint),
                width,
                1,
            ),
        )
    }

    pub fn fits(&self, scene: &Scene) -> bool {
        (self.frame.scale, self.frame.area) == (scene.scale, scene.area)
    }

    pub fn place(&self) -> Rect {
        self.frame.place.rect(self.frame.scale)
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<Spot> {
        let spot = self.spots().into_iter().find(|(_, place)| place.contains(x, y));
        spot.map(|(spot, _)| spot).or_else(|| self.frame.is_at(x, y).then_some(Spot::Body))
    }

    pub fn spots(&self) -> Vec<(Spot, Rect)> {
        let place = |spot| {
            let at = self.spot(spot).moved(self.frame.place.x, self.frame.place.y);
            (spot, at.rect(self.frame.scale))
        };
        let new = self.has_new.then(|| place(Spot::New));
        let ear = (self.ear > 0).then(|| place(Spot::Microphone));
        new.into_iter().chain([place(Spot::Close)]).chain(ear).collect()
    }

    /// The caret on the screen: left, top and height.
    pub fn caret(&self) -> Option<(f64, f64, f64)> {
        let (shown, _) = self.drawn.as_ref()?;
        let px = |v: f64| (v * self.frame.scale).round() as i32;
        let (from, count) = self.typed;
        let (at, across) = self.draft.1.place(shown.caret);
        let high = count as i32 * px(TEXT_LINE) + px(FIELD_Y);
        let below = px(PAD - 2.0) + px(PAD) - px(PAD - 4.0);
        let x = self.frame.place.x + px(PAD) + px(FIELD_X) + across;
        let y = self.frame.place.y + self.frame.place.h - below - high
            + at.saturating_sub(from) as i32 * px(TEXT_LINE);
        let logical = |v: i32| f64::from(v) / self.frame.scale;
        Some((logical(x), logical(y), logical(px(TEXT_LINE))))
    }

    /// Where a button is in the box.
    fn spot(&self, spot: Spot) -> Px {
        let px = |v: f64| (v * self.frame.scale).round() as i32;
        let side = px(HEAD + 4.0);
        let close = Px {
            x: self.frame.place.w - px(PAD) - side + px(6.0),
            y: px(PAD - 6.0),
            w: side,
            h: side,
        };
        match spot {
            Spot::New => {
                let w = self.new.width + 2 * px(8.0);
                Px { x: close.x - px(2.0) - w, w, ..close }
            }
            // At the end of the field's last line.
            Spot::Microphone => {
                let h = px(TEXT_LINE) + 2 * px(FIELD_Y);
                let below = px(PAD - 2.0) + px(PAD) - px(PAD - 4.0);
                let right = px(PAD) + self.width - px(3.0);
                Px { x: right - self.ear, y: self.frame.place.h - below - h, w: self.ear, h }
            }
            Spot::Close | Spot::Body => close,
        }
    }

    pub fn scroll(&mut self, lines: f64, pages: f64) {
        let last = self.answer.1.lines().saturating_sub(self.seen);
        let page = self.seen.saturating_sub(1).max(1) as f64;
        let to = self.first.unwrap_or(last) as f64 + lines + pages * page;
        let to = to.round().max(0.0) as usize;
        self.first = (to < last).then_some(to);
    }

    pub fn draw(
        &mut self,
        talk: &Talk,
        hover: Option<Spot>,
        scene: &Scene,
        text: &mut Text,
    ) -> Part {
        let scale = self.frame.scale;
        let px = |v: f64| (v * scale).round() as i32;
        let plain = |color| look(scale, TEXT_SIZE, TEXT_LINE, color);
        let colors = scene.colors;
        let recolor = self.frame.colors != colors;
        if recolor {
            self.frame.colors = colors;
            (self.title, self.new, self.hint) = Self::labels(scale, self.width, colors, text);
        }
        let mut fresh = false;
        let changed = self.question.0 != talk.question;
        if changed || recolor {
            let small = look(scale, FROM_SIZE + 0.5, FROM_LINE, colors.grey);
            let block = (!talk.question.is_empty())
                .then(|| text.draw(&talk.question, small, self.width, QUESTION_LINES));
            self.question = (talk.question.clone(), block);
            if changed {
                self.first = None;
            }
            fresh = true;
        }
        if self.answer.0 != talk.answer {
            // Room for the scroll bar is always kept, or all lines would break anew once it comes.
            let page = text.page(&talk.answer, plain(colors.ink), self.width - px(8.0));
            self.answer = (talk.answer.clone(), page);
            fresh = true;
        }
        let field = self.width - 2 * px(FIELD_X) - self.ear;
        let (typed, caret, unfinished) = talk.line();
        if self.draft.0 != typed {
            let page = text.page(&typed, plain(colors.ink), field);
            self.draft = (typed, page);
            fresh = true;
        }
        self.has_new = talk.turn != Turn::None;

        // What of it is seen, and how high that makes the box.
        let lines = if talk.answer.is_empty() { 0 } else { self.answer.1.lines() };
        self.seen = lines.min(self.most);
        let last = lines - self.seen;
        let first = self.first.map_or(last, |first| first.min(last));
        let (line, _) = self.draft.1.place(caret);
        let listens = talk.ear != Ear::Off;
        let count = if listens { 1 } else { self.draft.1.lines().min(DRAFT_LINES) };
        let from = self.typed.0.min(line).max((line + 1).saturating_sub(count));
        self.typed = (from.min(self.draft.1.lines() - count), count);
        let waits = talk.turn == Turn::Thinking;
        let mut h = px(PAD) + px(HEAD) + px(SPACE);
        h += self.question.1.as_ref().map_or(0, |question| question.height + px(SPACE));
        h += if waits { px(DOTS) + px(SPACE) } else { 0 };
        h += if self.seen > 0 { self.seen as i32 * px(TEXT_LINE) + px(SPACE) } else { 0 };
        h += count as i32 * px(TEXT_LINE) + 2 * px(FIELD_Y) + px(PAD - 2.0);
        if h != self.frame.place.h {
            self.frame.resize(self.frame.place.w, h);
        }
        self.frame.move_to(scene);

        let dots = if waits { (scene.now * DOTS_PER_SECOND + 1e-6) as i64 % 3 } else { 0 };
        let shape = self.frame.shape;
        let focused = talk.focused;
        let (ear, missed, speaking) = (talk.ear, talk.missed, talk.speaking);
        let high = f64::from(px(TEXT_LINE - 4.0));
        let bars = talk.levels.map(|level| (f64::from(level) * high).round() as i32);
        let shown = Shown {
            shape,
            turn: talk.turn,
            hover,
            focused,
            first,
            caret,
            unfinished,
            dots,
            ear,
            missed,
            speaking,
            bars,
        };
        if fresh || !matches!(&self.drawn, Some((last, _)) if *last == shown) {
            self.drawn = Some((shown, self.paint(&shown, text)));
        }
        let (_, part) = self.drawn.as_ref().expect("just drawn");
        let place = self.frame.place;
        Part { x: part.x + place.x, y: part.y + place.y, ..part.clone() }
    }

    fn paint(&self, shown: &Shown, text: &mut Text) -> Part {
        let scale = self.frame.scale;
        let px = |v: f64| (v * scale).round() as i32;
        let (left, line) = (px(PAD), px(TEXT_LINE));
        let mut canvas = Canvas::new(shown.shape.reach().grown(px(SHADOW + 2.0)));
        let colors = self.frame.colors;
        canvas.panel(&shown.shape, colors);
        let mut y = px(PAD - 4.0);
        if shown.speaking {
            let small = look(scale, FROM_SIZE, HEAD, colors.rose);
            let title = text.draw("Sidekick is speaking", small, self.width, 1);
            canvas.write(&title, left, y);
        } else {
            canvas.write(&self.title, left, y);
        }
        for spot in [Spot::New, Spot::Close] {
            if spot == Spot::New && !self.has_new {
                continue;
            }
            let place = self.spot(spot);
            if shown.hover == Some(spot) {
                canvas.pill(place, px(7.0), colors.blush);
            }
            if spot == Spot::New {
                canvas.write(&self.new, place.x + (place.w - self.new.width) / 2, y);
            } else {
                canvas.cross(place, px(8.0), scale as f32, colors.grey);
            }
        }
        y += px(HEAD) + px(SPACE);
        if let Some(question) = &self.question.1 {
            canvas.write(question, left, y);
            y += question.height + px(SPACE);
        }
        if shown.turn == Turn::Thinking {
            for dot in 0..3 {
                let size = px(6.0);
                let color = if i64::from(dot) == shown.dots { colors.rose } else { colors.faint };
                let place =
                    Px { x: left + dot * px(12.0), y: y + (px(DOTS) - size) / 2, w: size, h: size };
                canvas.pill(place, size, color);
            }
            y += px(DOTS) + px(SPACE);
        }
        if self.seen > 0 {
            let ink = if shown.turn == Turn::Failed { colors.rose } else { colors.ink };
            let look = look(scale, TEXT_SIZE, TEXT_LINE, ink);
            let answer = text.draw_page(&self.answer.1, look, shown.first, self.seen);
            canvas.write(&answer, left, y);
            let (all, high) = (self.answer.1.lines() as i32, self.seen as i32 * line);
            if all > self.seen as i32 {
                let bar = (high * self.seen as i32 / all).max(px(16.0));
                let free = all - self.seen as i32;
                let at = y + (high - bar) * shown.first as i32 / free;
                let place = Px { x: left + self.width - px(3.0), y: at, w: px(4.0), h: bar };
                canvas.pill(place, px(2.0), colors.outline);
            }
            y += high + px(SPACE);
        }
        let (from, count) = self.typed;
        let field = Px { x: left, y, w: self.width, h: count as i32 * line + 2 * px(FIELD_Y) };
        canvas.pill(field, px(9.0), if shown.focused { colors.rose } else { colors.outline });
        canvas.pill(field.grown(-px(1.0).max(1)), px(8.0), colors.field);
        let (x, y) = (field.x + px(FIELD_X), field.y + px(FIELD_Y));
        if self.ear > 0 {
            let place = self.spot(Spot::Microphone);
            // Filled for as long as it is open, so that nobody has to wonder.
            let color = if shown.ear == Ear::Open {
                let side = place.w - px(2.0);
                let (x, y) = (place.x + (place.w - side) / 2, place.y + (place.h - side) / 2);
                canvas.pill(Px { x, y, w: side, h: side }, side / 2, colors.rose);
                colors.field
            } else if shown.hover == Some(Spot::Microphone) {
                colors.rose
            } else {
                colors.grey
            };
            canvas.microphone(place, (EAR_SIZE * scale) as f32, color);
        }
        if shown.ear != Ear::Off {
            let words = if shown.ear == Ear::Open { "Listening…" } else { "One moment…" };
            let color = if shown.ear == Ear::Open { colors.rose } else { colors.faint };
            let plain = look(scale, TEXT_SIZE, TEXT_LINE, color);
            let words = text.draw(words, plain, self.width, 1);
            canvas.write(&words, x, y);
            if shown.ear == Ear::Open {
                let from = x + words.width + px(10.0);
                let to = field.right() - self.ear - px(4.0);
                let room = ((to - from) / px(BAR_STEP)).clamp(0, LEVELS as i32) as usize;
                for (at, high) in (0..).zip(&shown.bars[LEVELS - room..]) {
                    let h = (*high).max(px(BAR));
                    let x = from + at * px(BAR_STEP);
                    let bar = Px { x, y: y + (line - h) / 2, w: px(BAR), h };
                    canvas.pill(bar, px(BAR / 2.0), colors.rose);
                }
            }
            return canvas.part();
        }
        if self.draft.0.is_empty() && shown.missed {
            let plain = look(scale, TEXT_SIZE, TEXT_LINE, colors.faint);
            let words = text.draw("I didn't hear anything.", plain, self.width - self.ear, 1);
            canvas.write(&words, x + px(4.0), y);
        } else if self.draft.0.is_empty() {
            let caret = if shown.focused { px(4.0) } else { 0 };
            canvas.write(&self.hint, x + caret, y);
        } else {
            let look = look(scale, TEXT_SIZE, TEXT_LINE, colors.ink);
            canvas.write(&text.draw_page(&self.draft.1, look, from, count), x, y);
        }
        // As everywhere, a line below what isn't finished.
        let (start, end) = shown.unfinished;
        if start < end {
            let (first, left) = self.draft.1.place(start);
            let (last, right) = self.draft.1.place(end);
            for at in first.max(from)..=last.min(from + count - 1) {
                let left = if at == first { left } else { 0 };
                let right =
                    if at == last { right } else { self.width - 2 * px(FIELD_X) - self.ear };
                let (left, right) = (left.min(right), left.max(right));
                let (y, h) = (y + (at - from) as i32 * line + line - px(2.0), px(1.0).max(1));
                canvas.pill(Px { x: x + left, y, w: right - left, h }, 0, colors.rose);
            }
        }
        if shown.focused {
            let (at, across) = self.draft.1.place(shown.caret);
            let (at, thick) = (at.saturating_sub(from) as i32, px(1.5).max(1));
            // Spaces at the end of a line are not wrapped: the caret stays inside.
            let across = across.min(self.width - 2 * px(FIELD_X) - self.ear);
            canvas.pill(
                Px { x: x + across, y: y + at * line + px(2.0), w: thick, h: line - px(4.0) },
                0,
                colors.rose,
            );
        }
        canvas.part()
    }
}

fn look(scale: f64, size: f64, line: f64, color: Color) -> Look {
    Look { size: (size * scale) as f32, line: (line * scale).round() as i32, color }
}
