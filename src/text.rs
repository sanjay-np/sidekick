//! Turns text into pixels with the system's fonts. Any language works as long as a font has it.

use std::collections::HashSet;
use std::process::{Command, Stdio};

use cosmic_text::fontdb::{Database, FaceInfo, ID, Language, Source, Stretch, Style, Weight};
use cosmic_text::{
    Attrs, Buffer, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, LayoutGlyph, Metrics,
    Shaping, SwashCache, SwashContent,
};

use crate::desktop::Sprite;

/// Fonts made for reading on a screen, for systems that can't tell what they prefer.
const USUAL: [&str; 11] = [
    "Noto Sans",
    "Adwaita Sans",
    "Inter",
    "Cantarell",
    "Ubuntu Sans",
    "Ubuntu",
    "Roboto",
    "Open Sans",
    "DejaVu Sans",
    "Liberation Sans",
    "FreeSans",
];

pub type Color = [u8; 3];

/// How a text looks, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub size: f32,
    pub line: i32,
    pub color: Color,
}

/// A drawn text. Glyphs may reach a little beyond their lines, so `sprite` has a border of `pad`
/// around the `width` x `height` that count.
pub struct Block {
    pub sprite: Sprite,
    pub pad: i32,
    pub width: i32,
    pub height: i32,
}

/// The fonts, and what has been read of them so far: megabytes, so keep it only while needed.
pub struct Text {
    fonts: FontSystem,
    glyphs: SwashCache,
    /// The fonts for colour emoji, best first, and whether the first is known to work.
    emoji: Vec<String>,
    tried_emoji: bool,
    /// No font can be used. Laying out text would panic.
    blind: bool,
}

impl Text {
    /// The system's fonts, with the family `font` first if there is one.
    pub fn system(font: &str) -> Text {
        let mut faces = ask_fontconfig(font);
        if faces.is_empty() {
            faces = search_folders(font);
        }
        Text::new(faces)
    }

    /// As on a system without any fonts.
    #[cfg(test)]
    pub fn blind() -> Text {
        Text::new(Vec::new())
    }

    /// `faces` in order of preference.
    fn new(mut faces: Vec<FaceInfo>) -> Text {
        // The best of each family is enough. With a thousand fonts, that makes searching them for
        // a character much faster.
        let mut seen = HashSet::new();
        faces.retain(|face| seen.insert(face.families[0].0.clone()));
        let families = faces.iter().map(|face| face.families[0].0.clone());
        let (mut emoji, plain): (Vec<String>, Vec<String>) =
            families.partition(|name| name.to_lowercase().contains("emoji"));
        emoji.sort_by_key(|name| !name.contains("Color"));
        let mut fonts = Database::new();
        if let Some(name) = plain.into_iter().next() {
            fonts.set_sans_serif_family(name);
        }
        let ids: Vec<ID> = faces.into_iter().map(|face| fonts.push_face_info(face)).collect();
        let mut fonts = FontSystem::new_with_locale_and_db(locale(), fonts);
        let blind = !ids.into_iter().any(|id| fonts.get_font(id, Weight::NORMAL).is_some());
        Text { fonts, glyphs: SwashCache::new(), emoji, tried_emoji: false, blind }
    }

    /// Drops emoji fonts that would only leave a gap: some are in a format that swash can't draw.
    fn try_emoji(&mut self) {
        self.tried_emoji = true;
        let look = Look { size: 16.0, line: 20, color: [0; 3] };
        while !self.emoji.is_empty() {
            let rows = self.paragraph("\u{1f600}", look, 100, 1);
            let mut glyphs = rows.iter().flat_map(|row| &row.glyphs);
            let good = glyphs.any(|glyph| {
                let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                let image = self.glyphs.get_image(&mut self.fonts, key).as_ref();
                image.is_some_and(|image| image.data.iter().any(|dot| *dot > 0))
            });
            if good {
                break;
            }
            self.emoji.remove(0);
        }
    }

    /// Draws `text`, wrapped at `width` device pixels, in at most `lines` lines.
    pub fn draw(&mut self, text: &str, look: Look, width: i32, lines: usize) -> Block {
        let rows = if self.blind { Vec::new() } else { self.lay_out(text, look, width, lines) };
        self.paint(&rows, look)
    }

    /// Lays out all of `text` as it is, spaces and empty lines included, to draw parts of it.
    pub fn page(&mut self, text: &str, look: Look, width: i32) -> Page {
        let mut page = Page { rows: Vec::new(), starts: Vec::new() };
        let mut start = 0;
        for paragraph in text.split('\n') {
            page.starts.push((page.rows.len(), start));
            let mut rows = if self.blind {
                Vec::new()
            } else {
                self.paragraph(paragraph, look, width, usize::MAX)
            };
            if rows.is_empty() {
                rows.push(Row { glyphs: Vec::new(), left: 0.0, right: 0.0, rtl: false });
            }
            page.rows.append(&mut rows);
            start += paragraph.len() + 1;
        }
        page
    }

    /// Draws `count` lines of a page from line `first` on.
    pub fn draw_page(&mut self, page: &Page, look: Look, first: usize, count: usize) -> Block {
        let end = (first + count).min(page.rows.len());
        self.paint(&page.rows[first.min(end)..end], look)
    }

    fn paint(&mut self, rows: &[Row], look: Look) -> Block {
        let pad = (look.size / 2.0).ceil() as i32;
        let width = rows.iter().map(|row| row.width()).fold(0.0, f32::max).ceil();
        let height = rows.len() as i32 * look.line;
        let (across, down) = (width as i32 + 2 * pad, height + 2 * pad);
        let pixels = vec![0; across as usize * down as usize * 4];
        let mut sprite = Sprite { width: across as u32, height: down as u32, pixels };
        // Capitals sit in the middle of their line, whatever fonts are in it.
        let base = (look.line as f32 / 2.0 + look.size * 0.357).round() as i32;
        for (index, row) in (0..).zip(rows) {
            let start = if row.rtl { width - row.right } else { -row.left };
            for glyph in &row.glyphs {
                let place = (pad as f32 + start, (pad + index * look.line + base) as f32);
                let glyph = glyph.physical(place, 1.0);
                let image = self.glyphs.get_image(&mut self.fonts, glyph.cache_key);
                if let Some(image) = image {
                    let (x, y) = (glyph.x + image.placement.left, glyph.y - image.placement.top);
                    let color = matches!(image.content, SwashContent::Color);
                    let size = (image.placement.width, image.placement.height);
                    stamp(&mut sprite, x, y, size, &image.data, (!color).then_some(look.color));
                }
            }
        }
        Block { sprite, pad, width: width as i32, height }
    }

    fn lay_out(&mut self, text: &str, look: Look, width: i32, lines: usize) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut paragraphs = text.trim().lines().peekable();
        while let Some(paragraph) = paragraphs.next() {
            let left = lines - rows.len();
            let mut new = self.paragraph(paragraph.trim_end(), look, width, left);
            let more = paragraphs.peek().is_some();
            if more && new.len() == left {
                // Whatever comes after this line is cut off: say so.
                new = self.paragraph(&format!("{} …", paragraph.trim_end()), look, width, left);
            }
            rows.append(&mut new);
            if rows.len() >= lines {
                break;
            }
        }
        rows
    }

    fn paragraph(&mut self, text: &str, look: Look, width: i32, lines: usize) -> Vec<Row> {
        let mut buffer = Buffer::new_empty(Metrics::new(look.size, look.line as f32));
        buffer.set_size(Some(width as f32), None);
        buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(lines)));
        let plain = Attrs::new();
        let parts = split_emoji(text);
        if !self.tried_emoji && parts.iter().any(|(_, is_emoji)| *is_emoji) {
            self.try_emoji();
        }
        let emoji = self.emoji.first().map(|name| plain.clone().family(Family::Name(name)));
        let parts = parts.into_iter().map(|(part, is_emoji)| match &emoji {
            Some(emoji) if is_emoji => (part, emoji.clone()),
            _ => (part, plain.clone()),
        });
        buffer.set_rich_text(parts, &plain, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.fonts, false);
        let rows = buffer.layout_runs().map(|run| {
            // Spaces at the end of a wrapped line take no room. The "…" stands for no text.
            let blank = |start: usize, end: usize| {
                start < end && run.text.get(start..end).is_some_and(|t| t.trim().is_empty())
            };
            let seen = run.glyphs.iter().filter(|glyph| !blank(glyph.start, glyph.end));
            let left = seen.clone().map(|glyph| glyph.x).reduce(f32::min).unwrap_or(0.0);
            let right = seen.map(|glyph| glyph.x + glyph.w).reduce(f32::max).unwrap_or(left);
            Row { glyphs: run.glyphs.to_vec(), left, right, rtl: run.rtl }
        });
        // Some rare characters break lines too.
        rows.take(lines).collect()
    }
}

/// A laid out text.
pub struct Page {
    rows: Vec<Row>,
    /// Where each paragraph begins: its first line, and its first byte in the text.
    starts: Vec<(usize, usize)>,
}

impl Page {
    pub fn lines(&self) -> usize {
        self.rows.len()
    }

    /// The line in which the character at byte `at` stands, and where it begins there.
    pub fn place(&self, at: usize) -> (usize, i32) {
        let index = self.starts.iter().rposition(|(_, byte)| *byte <= at).unwrap_or(0);
        let (first, byte) = self.starts[index];
        let last = self.starts.get(index + 1).map_or(self.rows.len(), |next| next.0);
        let at = at - byte;
        for line in first..last {
            let row = &self.rows[line];
            let start = if row.rtl { self.width() - row.right } else { -row.left };
            for glyph in &row.glyphs {
                if (glyph.start..glyph.end).contains(&at) {
                    // One glyph may stand for several characters.
                    let share = (at - glyph.start) as f32 / (glyph.end - glyph.start) as f32;
                    let share = if glyph.level.is_rtl() { 1.0 - share } else { share };
                    return (line, (start + glyph.x + glyph.w * share).round() as i32);
                }
            }
        }
        // After the last one.
        let line = last - 1;
        let row = &self.rows[line];
        let start = if row.rtl { self.width() - row.right } else { -row.left };
        let x = row.glyphs.iter().max_by_key(|glyph| glyph.end).map_or(0.0, |glyph| {
            start + if glyph.level.is_rtl() { glyph.x } else { glyph.x + glyph.w }
        });
        (line, x.round() as i32)
    }

    fn width(&self) -> f32 {
        self.rows.iter().map(Row::width).fold(0.0, f32::max).ceil()
    }
}

/// One line of laid out text, and what it covers from left to right.
struct Row {
    glyphs: Vec<LayoutGlyph>,
    left: f32,
    right: f32,
    rtl: bool,
}

impl Row {
    fn width(&self) -> f32 {
        self.right - self.left
    }
}

/// All fonts in the order in which the user prefers them for a text like ours. fontconfig keeps a
/// list, so that nobody has to open a thousand files, which can take more than a second.
fn ask_fontconfig(font: &str) -> Vec<FaceInfo> {
    let format = "%{file}\t%{index}\t%{family[0]}\n";
    let mut ask = Command::new("fc-match");
    ask.args(["--all", "--format", format, &pattern(font)]);
    let Ok(answer) = ask.stdin(Stdio::null()).stderr(Stdio::null()).output() else {
        return Vec::new();
    };
    let read = |line: &str| {
        let mut parts = line.split('\t');
        let (file, index, family) = (parts.next()?, parts.next()?, parts.next()?);
        let kind = file.rsplit('.').next()?.to_ascii_lowercase();
        if !matches!(kind.as_str(), "ttf" | "ttc" | "otf" | "otc") {
            return None;
        }
        // The upper half counts the instances of a variable font.
        let index = index.parse::<u32>().ok()? & 0xffff;
        Some(regular(Source::File(file.into()), index, family))
    };
    String::from_utf8_lossy(&answer.stdout).lines().filter_map(read).collect()
}

/// What to ask fontconfig for. It passes over a family that isn't installed.
fn pattern(font: &str) -> String {
    let mut pattern = String::new();
    for c in font.trim().chars().filter(|c| !c.is_control()) {
        // These would end the name.
        if matches!(c, '\\' | '-' | ':' | ',' | '=') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    if pattern.is_empty() { "sans-serif".into() } else { pattern + ",sans-serif" }
}

/// The same without fontconfig: reads every font there is.
fn search_folders(font: &str) -> Vec<FaceInfo> {
    let mut fonts = Database::new();
    fonts.load_system_fonts();
    let name = |face: &FaceInfo| face.families.first().map(|(name, _)| name.clone());
    let mut faces: Vec<_> = fonts.faces().filter(|face| name(face).is_some()).collect();
    faces.sort_by_cached_key(|face| {
        let name = name(face).unwrap_or_default();
        let wanted = name.eq_ignore_ascii_case(font.trim());
        let usual = USUAL.iter().position(|usual| *usual == name).unwrap_or(USUAL.len());
        let stretch = face.stretch.to_number().abs_diff(Stretch::Normal.to_number());
        let weight = face.weight.0.abs_diff(Weight::NORMAL.0);
        (!wanted, usual, !name.contains("Sans"), face.style != Style::Normal, stretch, weight)
    });
    let same = |face: &FaceInfo| Some(regular(face.source.clone(), face.index, &name(face)?));
    faces.into_iter().filter_map(same).collect()
}

/// A font that is offered as plain and upright, whatever it is, so that it can stand in for others.
fn regular(source: Source, index: u32, family: &str) -> FaceInfo {
    FaceInfo {
        id: ID::dummy(),
        source,
        index,
        families: vec![(family.to_owned(), Language::English_UnitedStates)],
        post_script_name: String::new(),
        style: Style::Normal,
        weight: Weight::NORMAL,
        stretch: Stretch::Normal,
        monospaced: false,
    }
}

/// The user's language as "ja" or "zh-TW": it decides how Chinese characters are drawn.
fn locale() -> String {
    let var = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
    let found = var("LC_ALL").or_else(|| var("LC_CTYPE")).or_else(|| var("LANG"));
    let found = found.unwrap_or_default();
    let name = found.split(['.', '@']).next().unwrap_or_default().replace('_', "-");
    match name.split('-').next().unwrap_or_default() {
        "" | "C" | "POSIX" => "en-US".into(),
        language @ ("ja" | "ko") => language.into(),
        _ => name,
    }
}

/// Cuts `text` into parts that are emoji and parts that are not. Many text fonts have a few emoji
/// too, in black and white, and would be asked first.
fn split_emoji(text: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    let (mut start, mut at) = (0, 0);
    while at < text.len() {
        let length = emoji(&text[at..]);
        if length > 0 {
            if start < at {
                parts.push((&text[start..at], false));
            }
            parts.push((&text[at..at + length], true));
            start = at + length;
            at = start;
        } else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if start < at {
        parts.push((&text[start..], false));
    }
    parts
}

/// Length of the emoji `text` starts with, with everything that belongs to it. 0 if it is none.
fn emoji(text: &str) -> usize {
    const TEXT_STYLE: char = '\u{fe0e}';
    const EMOJI_STYLE: char = '\u{fe0f}';
    const JOINER: char = '\u{200d}';
    let mut chars = text.char_indices().map(|(at, c)| (at + c.len_utf8(), c)).peekable();
    let Some((mut end, first)) = chars.next() else { return 0 };
    let styled = chars.peek().map(|&(_, c)| c);
    if styled == Some(TEXT_STYLE) || !(is_emoji(first) || styled == Some(EMOJI_STYLE)) {
        return 0;
    }
    let is_flag = |c| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c);
    let mut joined = false;
    if is_flag(first)
        && let Some((second, _)) = chars.next_if(|&(_, c)| is_flag(c))
    {
        end = second;
    }
    for (after, c) in chars {
        let belongs = joined
            || matches!(c, EMOJI_STYLE | JOINER | '\u{20e3}')
            || ('\u{1f3fb}'..='\u{1f3ff}').contains(&c)
            || ('\u{e0020}'..='\u{e007f}').contains(&c);
        if !belongs {
            break;
        }
        joined = c == JOINER;
        end = after;
    }
    end
}

/// Characters that are shown in colour unless asked otherwise.
fn is_emoji(c: char) -> bool {
    matches!(c,
        '\u{231a}'..='\u{231b}' | '\u{23e9}'..='\u{23ec}' | '\u{23f0}' | '\u{23f3}'
        | '\u{25fd}'..='\u{25fe}' | '\u{2614}'..='\u{2615}' | '\u{2648}'..='\u{2653}'
        | '\u{267f}' | '\u{2693}' | '\u{26a1}' | '\u{26aa}'..='\u{26ab}'
        | '\u{26bd}'..='\u{26be}' | '\u{26c4}'..='\u{26c5}' | '\u{26ce}' | '\u{26d4}'
        | '\u{26ea}' | '\u{26f2}'..='\u{26f3}' | '\u{26f5}' | '\u{26fa}' | '\u{26fd}'
        | '\u{2705}' | '\u{270a}'..='\u{270b}' | '\u{2728}' | '\u{274c}' | '\u{274e}'
        | '\u{2753}'..='\u{2755}' | '\u{2757}' | '\u{2795}'..='\u{2797}' | '\u{27b0}'
        | '\u{27bf}' | '\u{2b1b}'..='\u{2b1c}' | '\u{2b50}' | '\u{2b55}'
        | '\u{1f000}'..='\u{1faff}')
}

/// Puts a glyph into `sprite`: a mask in `ink`, or its own colours, which are not premultiplied.
fn stamp(sprite: &mut Sprite, x: i32, y: i32, size: (u32, u32), data: &[u8], ink: Option<Color>) {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let step = if ink.is_some() { 1 } else { 4 };
    for (row, line) in (y..).zip(data.chunks_exact((width * step).max(1)).take(height)) {
        for (column, dot) in (x..).zip(line.chunks_exact(step)) {
            let inside = (0..sprite.width as i32).contains(&column)
                && (0..sprite.height as i32).contains(&row);
            if !inside {
                continue;
            }
            let ([r, g, b], alpha) = match ink {
                Some(ink) => (ink, dot[0]),
                None => ([dot[0], dot[1], dot[2]], dot[3]),
            };
            let at = (row as usize * sprite.width as usize + column as usize) * 4;
            over(&mut sprite.pixels[at..at + 4], [r, g, b], alpha);
        }
    }
}

/// Paints a straight colour over a premultiplied pixel.
pub fn over(pixel: &mut [u8], [r, g, b]: Color, alpha: u8) {
    let alpha = u32::from(alpha);
    for (to, from) in pixel.iter_mut().zip([b, g, r, 255]) {
        *to = ((u32::from(from) * alpha + u32::from(*to) * (255 - alpha) + 127) / 255) as u8;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// Texts tried by `survives_any_text`.
    const ROUNDS: usize = 300;
    const LOOK: Look = Look { size: 14.0, line: 20, color: [0; 3] };

    /// The system's fonts, or none where there are none to test with.
    fn text() -> Option<Text> {
        let text = Text::system("");
        if text.blind {
            eprintln!("no fonts here: skipped");
        }
        (!text.blind).then_some(text)
    }

    #[test]
    fn wraps_words_and_breaks_long_ones() {
        let Some(mut text) = text() else { return };
        let short = text.draw("one", LOOK, 200, 8);
        assert_eq!(short.height, 20);
        assert!((10..60).contains(&short.width), "{}", short.width);
        for words in ["several words that need more than one line", &"x".repeat(100)] {
            let block = text.draw(words, LOOK, 100, 8);
            assert!(block.height > 20 && block.width <= 100, "{}", block.width);
        }
    }

    #[test]
    fn cuts_off_what_is_too_long() {
        let Some(mut text) = text() else { return };
        for words in ["many words ".repeat(99), "x".repeat(999), "a\n".repeat(99)] {
            let rows = text.lay_out(&words, LOOK, 100, 8);
            assert_eq!(rows.len(), 8);
            assert!(rows.iter().all(|row| row.width() <= 100.0));
            let mut end = |words: &str| {
                let row = text.lay_out(words, LOOK, 100, 1).pop().unwrap();
                row.glyphs.last().unwrap().glyph_id
            };
            let last = rows[7].glyphs.last().unwrap();
            assert_eq!(last.glyph_id, end("…"));
            assert!(rows[7].right >= last.x + last.w, "all of it is seen");
        }
        assert_eq!(text.lay_out("a\n\nb\n\n", LOOK, 100, 3).len(), 3);
        assert!(text.lay_out(" \n ", LOOK, 100, 3).is_empty());
    }

    #[test]
    fn other_directions_end_at_the_right() {
        let Some(mut text) = text() else { return };
        let rows = text.lay_out("a longer line of text\n\u{645}\u{631}", LOOK, 300, 2);
        assert!(!rows[0].rtl && rows[1].rtl);
        assert!(rows[0].width() > rows[1].width());
    }

    /// A panic in the layout would end the whole program.
    #[test]
    fn survives_any_text() {
        let Some(mut text) = text() else { return };
        let bits: Vec<&str> = "a|word|1|.|…|\t| |\n|\u{2028}|\u{2029}|\u{85}|\r|\u{ad}|\u{301}|\u{200b}|\u{200c}|\
            \u{200d}|\u{200e}|\u{200f}|\u{202a}|\u{202b}|\u{202c}|\u{202d}|\u{202e}|\u{2066}|\u{2067}|\u{2068}|\
            \u{2069}|\u{fe0e}|\u{fe0f}|\u{20e3}|\u{1f3fd}|😀|🇳|🇵|👩|❤|नमस्ते|क्|ि|مرحبا|ً|שלום|日本|한국|ไทย|\
            \u{f8ff}|\u{10ffff}|\u{feff}|\u{fffd}|\u{0}"
            .split('|')
            .collect();
        let mut seed = 1u64;
        let mut next = |below: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below
        };
        for _ in 0..ROUNDS {
            let words: String = (0..next(30)).map(|_| bits[next(bits.len())]).collect();
            let (width, lines) = (1 + next(200) as i32, 1 + next(8));
            let block = text.draw(&words, LOOK, width, lines);
            assert!(block.height <= 20 * lines as i32, "{words:?}");
        }
    }

    #[test]
    fn no_fonts_draw_nothing() {
        let block = Text::blind().draw("hello 😀", LOOK, 100, 8);
        assert_eq!((block.width, block.height), (0, 0));
        assert!(block.sprite.pixels.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn emoji_are_told_from_text() {
        let parts = |text| split_emoji(text);
        assert_eq!(parts("plain 1 © text"), [("plain 1 © text", false)]);
        assert_eq!(parts("a😀b"), [("a", false), ("😀", true), ("b", false)]);
        // Joined, with a skin tone, a flag, a key, and a heart that asks for colour.
        for whole in ["👩\u{200d}💻", "👍🏽", "🇳🇵", "1\u{fe0f}\u{20e3}", "\u{2764}\u{fe0f}"]
        {
            assert_eq!(parts(whole), [(whole, true)]);
        }
        assert_eq!(parts("🇳🇵🇯🇵"), [("🇳🇵", true), ("🇯🇵", true)]);
        assert_eq!(parts("\u{2764}\u{fe0e}"), [("\u{2764}\u{fe0e}", false)]);
        assert_eq!(parts(""), []);
    }

    #[test]
    fn the_best_face_of_each_family_is_kept() {
        let face = |family, index| regular(Source::Binary(Arc::new([])), index, family);
        let faces = ["Emoji One", "Color Emoji", "Some Sans", "Some Sans", "Other"];
        let faces = (0..).zip(faces).map(|(index, family)| face(family, index)).collect();
        let text = Text::new(faces);
        let fonts = text.fonts.db();
        assert_eq!(fonts.faces().map(|face| face.index).collect::<Vec<_>>(), [0, 1, 2, 4]);
        assert_eq!(fonts.family_name(&Family::SansSerif), "Some Sans");
        assert_eq!(text.emoji, ["Color Emoji", "Emoji One"]);
        assert!(text.blind, "none of them can be read");
    }

    #[test]
    fn a_font_name_is_only_a_name() {
        for (font, expected) in [
            ("Google Sans", "Google Sans,sans-serif"),
            ("", "sans-serif"),
            (" \n", "sans-serif"),
            ("a-b:bold,c=d\\\0", r"a\-b\:bold\,c\=d\\,sans-serif"),
            ("--help", r"\-\-help,sans-serif"),
        ] {
            assert_eq!(pattern(font), expected);
        }
    }

    #[test]
    fn the_font_asked_for_comes_first_if_it_is_there() {
        type Find = fn(&str) -> Vec<FaceInfo>;
        for find in [ask_fontconfig as Find, search_folders] {
            let name = |face: &FaceInfo| face.families[0].0.clone();
            let usual = find("");
            let Some(first) = usual.first().map(name) else { continue };
            for font in ["No Such Font", "no-such:font,=\\", "--version"] {
                assert_eq!(find(font).first().map(name).as_ref(), Some(&first), "{font}");
            }
            // Any other family will do for this. A fallback font may be known by several names.
            let Some(other) = usual
                .iter()
                .map(name)
                .find(|name| *name != first && name.contains("Sans") && name.is_ascii())
            else {
                continue;
            };
            assert_eq!(find(&other).first().map(name), Some(other));
        }
    }

    #[test]
    fn fonts_are_found_without_fontconfig() {
        let mut text = Text::new(search_folders(""));
        if text.blind {
            return;
        }
        let block = text.draw("hello", LOOK, 100, 1);
        assert!(block.width > 10 && block.sprite.pixels.iter().any(|byte| *byte > 0));
    }
}
