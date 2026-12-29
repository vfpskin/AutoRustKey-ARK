//! Shared text layout for `Edit` / editable `ComboBox` controls.
//!
//! Before this module the painter measured the selection with
//! `measure_text(prefix) + measure_text(selected)`, the caret measured
//! `measure_text(prefix)` and the mouse hit-tester measured yet another set of
//! prefixes. Those three numbers disagree (kerning, GDI+ side bearings,
//! trailing spaces), so the caret appeared away from the insertion point and
//! dragging selected the wrong characters. There was also no horizontal
//! scroll, so long text pinned the caret to the right edge.
//!
//! Now painting, caret, selection and hit-testing all consume the **same**
//! [`EditLayout`]: a list of visual lines with the cumulative pixel advance of
//! every character boundary. The measurement callback is injected, which makes
//! the geometry unit-testable without a window or GDI+.

/// One visual line of an Edit's text.
#[derive(Debug, Clone, PartialEq)]
pub struct EditLine {
    /// Char index (into the whole text) where this line starts.
    pub start: usize,
    /// Char index (exclusive) where it ends. A `\n` between two lines is not
    /// part of either line.
    pub end: usize,
    /// Pixel advance of the first `i` chars of this line. Always
    /// `end - start + 1` entries, and `widths[0] == 0`.
    pub widths: Vec<f32>,
}

impl EditLine {
    pub fn width(&self) -> f32 {
        self.widths.last().copied().unwrap_or(0.0)
    }

    /// X offset (from the line origin) of a character index in the whole text.
    /// Out-of-range indices clamp to the closest boundary.
    pub fn x_at(&self, idx: usize) -> f32 {
        let i = idx.saturating_sub(self.start).min(self.widths.len() - 1);
        self.widths[i]
    }

    /// Character index whose boundary is closest to `local_x`.
    pub fn index_at(&self, local_x: f32) -> usize {
        let mut best = 0usize;
        let mut best_d = f32::MAX;
        for (i, w) in self.widths.iter().enumerate() {
            let d = (w - local_x).abs();
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        self.start + best
    }

    pub fn text<'a>(&self, chars: &'a [char]) -> String {
        chars[self.start..self.end].iter().collect()
    }
}

/// Visual line breakdown of an Edit's text.
#[derive(Debug, Clone)]
pub struct EditLayout {
    pub lines: Vec<EditLine>,
    pub line_h: f32,
}

impl EditLayout {
    /// Line that owns `caret`. At a newline boundary the caret belongs to the
    /// end of the previous line, which is what a text editor shows.
    pub fn line_for_caret(&self, caret: usize) -> usize {
        for (i, line) in self.lines.iter().enumerate() {
            if caret >= line.start && caret <= line.end {
                return i;
            }
        }
        self.lines.len().saturating_sub(1)
    }

    /// Line that **displays** the caret.
    ///
    /// `line_for_caret` deliberately assigns a caret on a boundary to the
    /// previous line (correct for an explicit `\n`). A *wrapped* boundary is
    /// different: visually the caret sits at the start of the continuation
    /// line, not dangling at the right edge of the previous one. Home/End,
    /// vertical navigation, auto-scroll and the caret painter need that
    /// distinction; the horizontal-scroll and hit-test paths keep the old
    /// rule so their round-trip guarantees stay intact.
    pub fn line_for_caret_visual(&self, caret: usize) -> usize {
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 && line.start == caret && self.lines[i - 1].end == line.start {
                return i;
            }
        }
        self.line_for_caret(caret)
    }

    pub fn line_for_y(&self, local_y: f32) -> usize {
        if self.line_h <= 0.0 || self.lines.len() <= 1 {
            return 0;
        }
        let i = (local_y / self.line_h).floor().max(0.0) as usize;
        i.min(self.lines.len() - 1)
    }

    /// Visual line under `local_y` when `vscroll` lines are hidden above.
    pub fn line_at_y(&self, local_y: f32, vscroll: usize) -> usize {
        (vscroll + self.line_for_y(local_y.max(0.0)))
            .min(self.lines.len().saturating_sub(1))
    }

    pub fn index_at(&self, line_idx: usize, local_x: f32) -> usize {
        let i = line_idx.min(self.lines.len() - 1);
        self.lines[i].index_at(local_x)
    }

    /// Horizontal scroll that keeps `caret_local_x` inside `[0, inner_w]`.
    /// Stateless on purpose: the painter and the hit-tester must derive the
    /// same offset from the same caret without sharing mutable state.
    pub fn scroll_for(caret_local_x: f32, inner_w: f32) -> f32 {
        (caret_local_x - inner_w.max(1.0)).max(0.0)
    }

    // -----------------------------------------------------------------------
    // Vertical scrolling. These are pure functions of the layout so the
    // painter, the wheel, the scrollbar drag and the keyboard all agree on
    // what "the first visible line" means. Before they existed each caller
    // counted `text.lines()` (logical lines) while the painter counted
    // `layout.lines` (visual lines) -> with `wrap: true` the bar appeared in
    // one place, the hit-test looked for it in another, and the caret walked
    // off the bottom of the control.
    // -----------------------------------------------------------------------

    /// How many visual lines fit in a viewport of `text_h` pixels.
    pub fn visible_lines(&self, text_h: f32) -> usize {
        if self.line_h <= 0.0 {
            return 1;
        }
        (text_h / self.line_h).floor().max(1.0) as usize
    }

    /// Highest valid "first visible line" offset.
    pub fn max_scroll(&self, visible: usize) -> usize {
        self.lines.len().saturating_sub(visible.max(1))
    }

    pub fn clamp_scroll(&self, vscroll: usize, visible: usize) -> usize {
        vscroll.min(self.max_scroll(visible))
    }

    /// Smallest scroll change that brings the caret's visual line into view.
    /// Used after every text/caret mutation, not just after key navigation.
    pub fn scroll_for_caret(&self, caret: usize, vscroll: usize, visible: usize) -> usize {
        let visible = visible.max(1);
        let ci = self.line_for_caret_visual(caret);
        let cur = self.clamp_scroll(vscroll, visible);
        if ci < cur {
            ci
        } else if ci >= cur + visible {
            ci + 1 - visible
        } else {
            cur
        }
    }

    /// Pixel column (relative to the line origin) where the caret is drawn.
    pub fn caret_x(&self, caret: usize) -> f32 {
        let ci = self.line_for_caret_visual(caret);
        self.lines[ci].x_at(caret)
    }

    /// Move the caret `delta` visual lines, keeping the pixel column.
    ///
    /// `goal` is the `(visual line, x)` remembered from the previous press;
    /// carrying the line explicitly avoids the ambiguity of a caret that
    /// lands exactly on a wrapped boundary (which would otherwise make the
    /// next press skip a line). Real editors do exactly this.
    pub fn move_vertical(
        &self,
        caret: usize,
        delta: isize,
        goal: Option<(usize, f32)>,
    ) -> (usize, Option<(usize, f32)>) {
        if self.lines.is_empty() || delta == 0 {
            return (caret, goal);
        }
        let last = self.lines.len() - 1;
        let (ci, x) = match goal {
            Some((line, gx)) if line <= last => (line, gx),
            _ => {
                let ci = self.line_for_caret_visual(caret);
                (ci, self.lines[ci].x_at(caret))
            }
        };
        let target = ((ci as isize) + delta).clamp(0, last as isize) as usize;
        let next = self.lines[target].index_at(x);
        (next, Some((target, x)))
    }

    /// `Home` / `End`. Without `ctrl` they target the visual line; with `ctrl`
    /// they target the whole document (standard editor behaviour).
    pub fn home_end(&self, caret: usize, home: bool, ctrl: bool, text_len: usize) -> usize {
        if ctrl {
            return if home { 0 } else { text_len };
        }
        let line = &self.lines[self.line_for_caret_visual(caret)];
        if home {
            line.start
        } else {
            line.end
        }
    }
}

/// Geometry of an Edit control, shared by painter and hit-tester.
#[derive(Debug, Clone, Copy)]
pub struct EditFrame {
    /// `x + padding`: left edge of the text viewport.
    pub base_x: f32,
    pub inner_w: f32,
    pub scroll: f32,
    pub right: bool,
    /// Center the text when it fits (global `text-align: center`).
    pub center: bool,
    /// Top of the first visual line.
    pub top_y: f32,
    /// Control height (for clipping).
    pub height: f32,
}

impl EditFrame {
    /// X coordinate where the given visual line starts.
    pub fn origin(&self, line: &EditLine) -> f32 {
        let w = line.width();
        if w <= self.inner_w && self.right {
            // Right-aligned text that fits: hug the right padding. The old
            // painter drew right-aligned but measured from the left, so the
            // caret and the selection were completely off.
            self.base_x + self.inner_w - w
        } else if w <= self.inner_w && self.center {
            self.base_x + (self.inner_w - w) * 0.5
        } else {
            self.base_x - self.scroll
        }
    }

    pub fn clip_x1(&self) -> f32 {
        self.base_x
    }

    pub fn clip_x2(&self) -> f32 {
        self.base_x + self.inner_w
    }
}

/// Build the visual layout of `text`.
///
/// `measure` must return the pixel advance of a string using the *same* font
/// and string format that will be used to draw (see
/// `Graphics::measure_text_exact`). Explicit `\n` always starts a new line;
/// `wrap` additionally breaks long lines at the last space that fits.
pub fn build_layout<F>(text: &str, inner_w: f32, wrap: bool, line_h: f32, measure: F) -> EditLayout
where
    F: Fn(&str) -> f32,
{
    let chars: Vec<char> = text.chars().collect();
    let mut lines = Vec::new();
    let mut start = 0usize;
    loop {
        let nl = chars[start..]
            .iter()
            .position(|c| *c == '\n')
            .map(|p| start + p);
        let end = nl.unwrap_or(chars.len());
        push_wrapped(&chars, start, end, inner_w, wrap, &measure, &mut lines);
        match nl {
            Some(p) => start = p + 1,
            None => break,
        }
    }
    if lines.is_empty() {
        lines.push(EditLine {
            start: 0,
            end: 0,
            widths: vec![0.0],
        });
    }
    EditLayout {
        lines,
        line_h: line_h.max(1.0),
    }
}

fn push_wrapped<F>(
    chars: &[char],
    start: usize,
    end: usize,
    inner_w: f32,
    wrap: bool,
    measure: &F,
    out: &mut Vec<EditLine>,
) where
    F: Fn(&str) -> f32,
{
    let mut s = start;
    loop {
        let mut prefix = String::new();
        let mut widths = vec![0.0f32];
        for &ch in &chars[s..end] {
            prefix.push(ch);
            widths.push(measure(&prefix));
        }
        let total = widths.last().copied().unwrap_or(0.0);
        let fits = !wrap || inner_w <= 1.0 || total <= inner_w || end - s <= 1;
        let take = if fits {
            end - s
        } else {
            let mut k = widths
                .iter()
                .rposition(|w| *w <= inner_w)
                .unwrap_or(1)
                .max(1);
            // Prefer a word boundary so wrapped lines don't cut mid-word.
            for j in (1..=k).rev() {
                if chars[s + j - 1] == ' ' {
                    k = j;
                    break;
                }
            }
            k
        };
        let e = s + take;
        out.push(EditLine {
            start: s,
            end: e,
            widths: widths[..=take].to_vec(),
        });
        if e >= end {
            break;
        }
        s = e;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fake monospace metric: 10 px per char, trailing spaces included.
    fn mono(s: &str) -> f32 {
        s.chars().count() as f32 * 10.0
    }

    #[test]
    fn layouts_single_line_and_maps_clicks_to_the_same_index_as_the_caret() {
        let l = build_layout("abcdef", 100.0, false, 16.0, mono);
        assert_eq!(l.lines.len(), 1);
        assert_eq!(
            l.lines[0].widths,
            vec![0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0]
        );
        // The caret at index 3 is exactly where a click at 30 px lands.
        assert_eq!(l.lines[0].x_at(3), 30.0);
        assert_eq!(l.index_at(0, 30.0), 3);
        assert_eq!(l.index_at(0, 34.0), 3);
        assert_eq!(l.index_at(0, 36.0), 4);
    }

    #[test]
    fn selection_uses_one_cumulative_metric_not_two_independent_measures() {
        // Old code: x2 = x1 + measure("cd"). With a non-additive metric that
        // is wrong; the new layout always uses the prefix boundary.
        let kern = |s: &str| -> f32 {
            // "abc" is narrower than "ab" + "c" (kerning).
            let base = s.chars().count() as f32 * 10.0;
            if s == "abc" {
                base - 3.0
            } else {
                base
            }
        };
        let l = build_layout("abcdef", 200.0, false, 16.0, kern);
        let x_start = l.lines[0].x_at(2);
        let x_end = l.lines[0].x_at(5);
        assert!(x_end > x_start);
        assert_eq!(x_end, 50.0);
        assert_eq!(x_start, 20.0);
    }

    #[test]
    fn explicit_newlines_are_separate_visual_lines() {
        let l = build_layout("ab\ncde", 100.0, false, 16.0, mono);
        assert_eq!(l.lines.len(), 2);
        assert_eq!((l.lines[0].start, l.lines[0].end), (0, 2));
        assert_eq!((l.lines[1].start, l.lines[1].end), (3, 6));
        assert_eq!(l.line_for_caret(2), 0);
        assert_eq!(l.line_for_caret(3), 1);
        assert_eq!(l.line_for_y(16.0), 1);
        assert_eq!(l.index_at(1, 20.0), 5);
    }

    #[test]
    fn wrapping_breaks_at_the_last_space_that_fits() {
        let l = build_layout("hola mundo cruel", 60.0, true, 16.0, mono);
        assert!(l.lines.len() >= 2);
        assert_eq!(
            l.lines[0].text(&"hola mundo cruel".chars().collect::<Vec<_>>()),
            "hola "
        );
        assert_eq!(l.lines[0].end, l.lines[1].start);
    }

    #[test]
    fn scroll_keeps_the_caret_visible_and_is_zero_for_short_text() {
        assert_eq!(EditLayout::scroll_for(30.0, 100.0), 0.0);
        assert_eq!(EditLayout::scroll_for(180.0, 100.0), 80.0);
    }

    #[test]
    fn right_aligned_frame_moves_the_origin_to_the_right_padding() {
        let l = build_layout("abc", 100.0, false, 16.0, mono);
        let f = EditFrame {
            base_x: 20.0,
            inner_w: 100.0,
            scroll: 0.0,
            right: true,
            center: false,
            top_y: 0.0,
            height: 30.0,
        };
        assert_eq!(f.origin(&l.lines[0]), 90.0);
        let left = EditFrame {
            right: false,
            center: false,
            ..f
        };
        assert_eq!(left.origin(&l.lines[0]), 20.0);
        let centered = EditFrame {
            right: false,
            center: true,
            ..f
        };
        assert_eq!(centered.origin(&l.lines[0]), 55.0);
    }

    #[test]
    fn trailing_spaces_have_width() {
        let l = build_layout("a  ", 100.0, false, 16.0, mono);
        assert_eq!(l.lines[0].x_at(3), 30.0);
        assert_eq!(l.index_at(0, 30.0), 3);
    }

    /// Regression: the painter and the mouse hit-tester must agree on where a
    /// character boundary lives, otherwise clicking at the caret drifted to a
    /// neighbouring character (the bug that motivated this module).
    #[test]
    fn click_at_caret_pixel_maps_back_to_caret_index() {
        let text = "HolaMundo"; // 9 chars, caret range 0..=9
        let l = build_layout(text, 200.0, false, 16.0, mono);
        let frame = EditFrame {
            base_x: 20.0,
            inner_w: 200.0,
            scroll: 0.0,
            right: false,
            center: false,
            top_y: 0.0,
            height: 30.0,
        };
        for caret in 0..=text.chars().count() {
            let ci = l.line_for_caret(caret);
            let caret_x = frame.origin(&l.lines[ci]) + l.lines[ci].x_at(caret);
            let local = caret_x - frame.origin(&l.lines[ci]);
            assert_eq!(l.index_at(ci, local), caret, "caret {caret} round-trip");
        }
    }

    /// Long text scrolls so the caret stays inside the viewport, and a click on
    /// the (scrolled) caret pixel still resolves to that index.
    #[test]
    fn scrolled_caret_stays_visible_and_clickable() {
        let text = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ";
        let l = build_layout(text, 100.0, false, 16.0, mono);
        let caret = 34; // far beyond the visible width
        let ci = l.line_for_caret(caret);
        let local_x = l.lines[ci].x_at(caret);
        let scroll = EditLayout::scroll_for(local_x, 100.0);
        let frame = EditFrame {
            base_x: 20.0,
            inner_w: 100.0,
            scroll,
            right: false,
            center: false,
            top_y: 0.0,
            height: 30.0,
        };
        let caret_screen = frame.origin(&l.lines[ci]) + local_x;
        assert!(
            caret_screen <= frame.base_x + frame.inner_w + 0.001,
            "caret must sit inside the viewport"
        );
        let back = l.index_at(ci, caret_screen - frame.origin(&l.lines[ci]));
        assert_eq!(back, caret);
    }

    #[test]
    fn right_aligned_caret_position_matches_origin() {
        let l = build_layout("abc", 100.0, false, 16.0, mono);
        let frame = EditFrame {
            base_x: 20.0,
            inner_w: 100.0,
            scroll: 0.0,
            right: true,
            center: false,
            top_y: 0.0,
            height: 30.0,
        };
        assert_eq!(frame.origin(&l.lines[0]), 20.0 + 100.0 - 30.0);
        let caret_x = frame.origin(&l.lines[0]) + l.lines[0].x_at(3);
        assert_eq!(l.index_at(0, caret_x - frame.origin(&l.lines[0])), 3);
    }

    // --- Vertical navigation / scrolling -----------------------------------

    /// 5 visual lines of 4 chars each; `mono()` = 10 px per char.
    fn five_lines() -> EditLayout {
        build_layout("aaaa\nbbbb\ncccc\ndddd\neeee", 100.0, false, 16.0, mono)
    }

    #[test]
    fn up_and_down_walk_visual_lines_keeping_the_pixel_column() {
        let l = five_lines();
        // caret 2 = line 0, x = 20 px.
        let (c1, g1) = l.move_vertical(2, 1, None);
        assert_eq!(c1, 7, "Down must land on line 1 at the same column");
        assert_eq!(g1, Some((1, 20.0)));

        // Feeding the goal back in keeps the column even when the caret
        // lands on a newline/wrap boundary.
        let (c2, g2) = l.move_vertical(c1, 1, g1);
        assert_eq!(c2, 12);
        let (c3, _) = l.move_vertical(c2, 1, g2);
        assert_eq!(c3, 17);

        let (back, _) = l.move_vertical(c3, -1, Some((3, 20.0)));
        assert_eq!(back, 12);
    }

    #[test]
    fn vertical_navigation_clamps_at_first_and_last_line() {
        let l = five_lines();
        assert_eq!(l.move_vertical(2, -1, None).0, 2);
        assert_eq!(l.move_vertical(22, 1, None).0, 22);
        assert_eq!(l.move_vertical(2, -99, None).0, 2);
        assert_eq!(l.move_vertical(2, 99, None).0, 22);
    }

    #[test]
    fn home_end_target_the_visual_line_and_ctrl_targets_the_document() {
        let l = five_lines();
        // caret 7 is in the middle of "bbbb" (line 1, range 5..9).
        assert_eq!(l.home_end(7, true, false, 24), 5);
        assert_eq!(l.home_end(7, false, false, 24), 9);
        assert_eq!(l.home_end(7, true, true, 24), 0);
        assert_eq!(l.home_end(7, false, true, 24), 24);
    }

    #[test]
    fn a_wrapped_boundary_belongs_to_the_continuation_for_display() {
        // "abcdefghij" wraps every 5 chars -> lines [0..5] and [5..10].
        let l = build_layout("abcdefghij", 50.0, true, 16.0, mono);
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.line_for_caret(5), 0, "historic rule unchanged");
        assert_eq!(
            l.line_for_caret_visual(5),
            1,
            "display rule prefers the continuation"
        );
        assert_eq!(l.home_end(5, true, false, 10), 5);
        assert_eq!(l.home_end(5, false, false, 10), 10);
    }

    #[test]
    fn scroll_for_caret_keeps_it_inside_a_three_line_viewport() {
        let l = five_lines();
        let visible = 3;
        assert_eq!(l.visible_lines(16.0 * 3.0), 3);
        assert_eq!(l.max_scroll(visible), 2);
        assert_eq!(l.scroll_for_caret(2, 0, visible), 0, "line 0 visible");
        assert_eq!(l.scroll_for_caret(12, 0, visible), 0, "line 2 visible");
        assert_eq!(l.scroll_for_caret(17, 0, visible), 1, "line 3 needs one");
        assert_eq!(l.scroll_for_caret(22, 0, visible), 2, "line 4 needs two");
        assert_eq!(l.scroll_for_caret(2, 2, visible), 0, "scroll back up");
        assert_eq!(l.clamp_scroll(99, visible), 2, "never past the end");
    }

    #[test]
    fn line_at_y_accounts_for_the_scroll_offset() {
        let l = five_lines();
        assert_eq!(l.line_at_y(0.0, 0), 0);
        assert_eq!(l.line_at_y(16.0, 0), 1);
        // With two lines hidden, the top of the viewport is visual line 2.
        assert_eq!(l.line_at_y(0.0, 2), 2);
        assert_eq!(l.line_at_y(32.0, 2), 4);
        assert_eq!(l.line_at_y(9999.0, 2), 4, "clamp below the last line");
    }

    #[test]
    fn wrapped_text_counts_visual_lines_not_logical_ones() {
        // One logical line, but 4 visual lines once wrapped. Counting
        // `text.lines()` (the old bug) reported "1 line, no scrollbar"
        // while the caret was already off the bottom of the control.
        let l = build_layout("aaaa bbbb cccc dddd", 50.0, true, 16.0, mono);
        assert_eq!(l.lines.len(), 4);
        assert_eq!(l.max_scroll(2), 2);
        assert_eq!(l.scroll_for_caret(l.lines[3].start, 0, 2), 2);
    }
}
