//! The mark of the landing page: the brand's picture, drawn with braille dots.
//!
//! Taken from the owner's Go terminal (`ui/model/landing_mark.go`): the same image, the same twelve rows of 2x4 dots, the
//! same threshold on the alpha, and each cell coloured by the average of its dots — which keeps the thin blades of the
//! flame that half blocks lose.

use std::sync::OnceLock;

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// The mark, cropped to its bounds on a transparent background (`apps/seshat-tui/assets`).
const PNG: &[u8] = include_bytes!("../../assets/landing_mark.png");
/// The height of the mark, in rows; each row holds four dots, so it is 48 dots tall.
const ROWS: u32 = 12;
/// The alpha from which a dot is drawn.
const OPAQUE: u8 = 90;
/// The eight dots of a braille cell, in the order the image is walked.
const DOTS: [u32; 8] = [0x01, 0x02, 0x04, 0x40, 0x08, 0x10, 0x20, 0x80];

static LINES: OnceLock<Vec<Line<'static>>> = OnceLock::new();

/// The mark, as lines to draw centred: empty when the asset cannot be read.
pub(crate) fn lines() -> Vec<Line<'static>> {
    LINES.get_or_init(draw).clone()
}

fn draw() -> Vec<Line<'static>> {
    let Ok(image) = image::load_from_memory_with_format(PNG, image::ImageFormat::Png) else {
        return Vec::new();
    };
    let image = image.to_rgba8();
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Vec::new();
    }
    // A braille cell is 2 dots wide and 4 tall, and a cell of a terminal is about twice as tall as it is wide, so the
    // mark keeps its aspect ratio when it is `ROWS * 4` dots tall.
    let columns = (width * ROWS * 2 + height / 2) / height;
    let scaled = image::imageops::resize(&image, columns * 2, ROWS * 4, image::imageops::FilterType::CatmullRom);
    let mut lines = Vec::with_capacity(usize::try_from(ROWS).unwrap_or(0));
    for row in 0..ROWS {
        let mut spans = Vec::with_capacity(usize::try_from(columns).unwrap_or(0));
        for column in 0..columns {
            let mut bits = 0u32;
            let mut dots = 0u32;
            let (mut red, mut green, mut blue) = (0u32, 0u32, 0u32);
            for x in 0..2u32 {
                for y in 0..4u32 {
                    let pixel = scaled.get_pixel(column * 2 + x, row * 4 + y);
                    if pixel[3] < OPAQUE {
                        continue;
                    }
                    bits |= DOTS[usize::try_from(x * 4 + y).unwrap_or(0)];
                    red += u32::from(pixel[0]);
                    green += u32::from(pixel[1]);
                    blue += u32::from(pixel[2]);
                    dots += 1;
                }
            }
            if dots == 0 {
                spans.push(Span::raw(" "));
                continue;
            }
            let colour = Color::Rgb(
                u8::try_from(red / dots).unwrap_or(u8::MAX),
                u8::try_from(green / dots).unwrap_or(u8::MAX),
                u8::try_from(blue / dots).unwrap_or(u8::MAX),
            );
            let dot = char::from_u32(0x2800 + bits).unwrap_or(' ');
            spans.push(Span::styled(dot.to_string(), Style::default().fg(colour)));
        }
        lines.push(Line::from(spans));
    }
    lines
}
