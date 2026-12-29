//! `PixelSearch` and `ImageSearch` over pixels already read (`0xRRGGBB`).

/// Every channel within `variation`.
fn close(a: u32, b: u32, variation: i32) -> bool {
    [16, 8, 0].iter().all(|s| ((a >> s & 0xFF) as i32 - (b >> s & 0xFF) as i32).abs() <= variation)
}

/// First pixel of `color` row by row. `right_to_left` / `upwards`: from there.
pub fn find_pixel(px: &[u32], w: usize, color: u32, variation: i32, right_to_left: bool, upwards: bool) -> Option<(usize, usize)> {
    let h = px.len().checked_div(w)?;
    (0..h).find_map(|row| {
        let y = if upwards { h - 1 - row } else { row };
        let line = &px[y * w..(y + 1) * w];
        let hit = |c: &u32| close(*c, color, variation);
        let x = if right_to_left { line.iter().rposition(hit) } else { line.iter().position(hit) };
        x.map(|x| (x, y))
    })
}

/// First place where `image` (`None`: transparent) is in the screen.
pub fn find_image(px: &[u32], w: usize, image: &[Option<u32>], iw: usize, variation: i32) -> Option<(usize, usize)> {
    let (h, ih) = (px.len().checked_div(w)?, image.len().checked_div(iw)?);
    if iw > w || ih > h {
        return None;
    }
    let same = |x: usize, y: usize| {
        image.chunks(iw).enumerate().all(|(row, line)| {
            let at = (y + row) * w + x;
            line.iter().zip(&px[at..at + iw]).all(|(i, p)| i.is_none_or(|i| close(i, *p, variation)))
        })
    };
    (0..=h - ih).flat_map(|y| (0..=w - iw).map(move |x| (x, y))).find(|(x, y)| same(*x, *y))
}

/// The options in front of the file of `ImageSearch`: `*20 *TransWhite *w32 *h-1`.
#[derive(Default, Debug, PartialEq)]
pub struct ImageOptions {
    pub variation: i32,
    pub transparent: Option<u32>,
    pub w: i32,
    pub h: i32,
    pub icon: i32,
}

pub fn parse_image(text: &str, color: impl Fn(&str) -> Option<u32>) -> (ImageOptions, &str) {
    let mut o = ImageOptions::default();
    let mut rest = text.trim_start();
    while let Some(body) = rest.strip_prefix('*') {
        let (word, tail) = body.split_once([' ', '\t']).unwrap_or((body, ""));
        let lower = word.to_ascii_lowercase();
        let number = |t: &str| t.parse::<i32>().unwrap_or(0);
        if let Some(c) = lower.strip_prefix("trans") {
            o.transparent = color(c);
        } else if let Some(n) = lower.strip_prefix("icon") {
            o.icon = number(n);
        } else if let Some(n) = lower.strip_prefix('w') {
            o.w = number(n);
        } else if let Some(n) = lower.strip_prefix('h') {
            o.h = number(n);
        } else if let Ok(n) = lower.parse::<i32>() {
            o.variation = n.clamp(0, 255);
        }
        rest = tail.trim_start();
    }
    (o, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_are_found_from_the_corner_asked_for() {
        #[rustfmt::skip]
        let px = [
            0, 9, 0, 9,
            0, 0, 0x050505, 0,
        ];
        assert_eq!(find_pixel(&px, 4, 9, 0, false, false), Some((1, 0)));
        assert_eq!(find_pixel(&px, 4, 9, 0, true, false), Some((3, 0)));
        assert_eq!(find_pixel(&px, 4, 0x030303, 2, false, true), Some((2, 1)));
        assert_eq!(find_pixel(&px, 4, 0x030303, 1, false, true), None);
        assert_eq!(find_pixel(&[], 0, 9, 0, false, false), None);
    }

    #[test]
    fn an_image_is_found_with_transparent_pixels() {
        let px = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        assert_eq!(find_image(&px, 3, &[Some(5), Some(6), Some(8), Some(9)], 2, 0), Some((1, 1)));
        assert_eq!(find_image(&px, 3, &[Some(5), Some(6), Some(0), Some(9)], 2, 0), None);
        assert_eq!(find_image(&px, 3, &[Some(5), Some(6), None, Some(9)], 2, 0), Some((1, 1)));
        assert_eq!(find_image(&px, 3, &[None; 16], 4, 0), None);
    }

    #[test]
    fn image_options_come_before_the_file() {
        let (o, file) = parse_image("*20 *TransWhite *w32 *h-1 C:\\a b.png", |c| (c == "white").then_some(0xFFFFFF));
        assert_eq!(o, ImageOptions { variation: 20, transparent: Some(0xFFFFFF), w: 32, h: -1, icon: 0 });
        assert_eq!(file, "C:\\a b.png");
    }
}
