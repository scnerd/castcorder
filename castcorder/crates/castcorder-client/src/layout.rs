//! The call stage's layout: where the tiles go, worked out from the stage's
//! size and how many tiles there are, so three or more people fill the
//! space instead of stacking into a thin column (David, 2026-12-09).
//!
//! - [`grid`]: every tile the same size, the column count that makes them
//!   largest at 16:9.
//! - [`spotlight`]: one pinned tile as large as fits, the others in a strip
//!   beside it (right on a wide stage, below on a tall one).

/// Tiles keep this shape.
pub const ASPECT: f64 = 16.0 / 9.0;

/// Tiles no smaller than this wide (px), unless nothing else fits.
pub const MIN_TILE_W: f64 = 160.0;

/// How much larger the tiles must get to move them to another grid.
const WORTH_MOVING: f64 = 1.25;

/// A grid of equal tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// Columns.
    pub cols: u32,
    /// Tile width and height (px).
    pub w: f64,
    /// Tile height (px).
    pub h: f64,
}

/// The tile size of `n` tiles in `cols` columns on a `width` x `height`
/// stage with `gap` between tiles, keeping [`ASPECT`].
fn fit(n: u32, cols: u32, width: f64, height: f64, gap: f64) -> (f64, f64) {
    let rows = n.div_ceil(cols);
    let cell_w = (width - gap * f64::from(cols - 1)) / f64::from(cols);
    let cell_h = (height - gap * f64::from(rows - 1)) / f64::from(rows);
    let w = cell_w.min(cell_h * ASPECT).max(0.0);
    (w, w / ASPECT)
}

/// The grid that shows `n` tiles largest on a `width` x `height` stage.
/// When even the best is under [`MIN_TILE_W`], the stage scrolls: then the
/// layout with the fewest columns that keeps tiles that wide.
pub fn grid(n: u32, width: f64, height: f64, gap: f64) -> Grid {
    let n = n.max(1);
    let mut best = Grid {
        cols: 1,
        w: 0.0,
        h: 0.0,
    };
    for cols in 1..=n {
        let (w, h) = fit(n, cols, width, height, gap);
        if w > best.w + 0.5 {
            best = Grid { cols, w, h };
        }
    }
    if best.w >= MIN_TILE_W {
        return best;
    }
    // Too many for the height: as many columns of at least the minimum
    // width as the width takes, rows scrolling.
    let cols = (((width + gap) / (MIN_TILE_W + gap)).floor() as u32).clamp(1, n);
    let w = ((width - gap * f64::from(cols - 1)) / f64::from(cols)).max(0.0);
    Grid {
        cols,
        w,
        h: w / ASPECT,
    }
}

/// [`grid`], but a stage already in `cols` columns stays so while that shows
/// the tiles nearly as large: a banner coming or going changes the height a
/// little, and must not throw everyone's picture somewhere else.
pub fn steady(n: u32, cols: Option<u32>, width: f64, height: f64, gap: f64) -> Grid {
    let best = grid(n, width, height, gap);
    let Some(cols) = cols.filter(|c| (1..=n.max(1)).contains(c)) else {
        return best;
    };
    let (w, h) = fit(n.max(1), cols, width, height, gap);
    if w >= MIN_TILE_W && w * WORTH_MOVING > best.w {
        Grid { cols, w, h }
    } else {
        best
    }
}

/// The first of the half columns that tile `i` (from 0) of `n` starts at,
/// from 1: every tile is two half columns wide, so a last row that is not
/// full sits in the middle.
pub fn half_column(n: u32, cols: u32, i: u32) -> u32 {
    let cols = cols.max(1);
    let last = n % cols;
    let shift = if last > 0 && i >= n - last {
        cols - last
    } else {
        0
    };
    shift + 2 * (i % cols) + 1
}

/// Where a spotlight's strip goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strip {
    /// A column on the right.
    Right,
    /// A row below.
    Below,
}

/// One pinned tile large, the rest small in a strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spotlight {
    /// Where the strip is.
    pub strip: Strip,
    /// The strip's tile width and height (px).
    pub small_w: f64,
    /// The strip's tile height (px).
    pub small_h: f64,
}

/// The spotlight layout of one pinned tile and `others` on a `width` x
/// `height` stage: the strip on the side that leaves the pinned tile
/// larger, its tiles at most a quarter of the stage across.
pub fn spotlight(others: u32, width: f64, height: f64, gap: f64) -> Spotlight {
    let n = f64::from(others.max(1));
    // Strip on the right: tiles a quarter of the width, at most, and all
    // of them in the height.
    let right_w = (width / 4.0)
        .min((height - gap * (n - 1.0)) / n * ASPECT)
        .max(0.0);
    let right_main = (width - right_w - gap).min(height * ASPECT);
    // Strip below: tiles a quarter of the height, at most, all in the width.
    let below_h = (height / 4.0)
        .min((width - gap * (n - 1.0)) / n / ASPECT)
        .max(0.0);
    let below_main = width.min((height - below_h - gap) * ASPECT);
    if others == 0 || right_main >= below_main {
        Spotlight {
            strip: Strip::Right,
            small_w: right_w,
            small_h: right_w / ASPECT,
        }
    } else {
        Spotlight {
            strip: Strip::Below,
            small_w: below_h * ASPECT,
            small_h: below_h,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_banner_does_not_move_the_tiles_but_a_new_shape_does() {
        // 1280x720 with a panel open: two tiles, with and without a banner.
        let (tall, short) = ((888.0, 552.0), (888.0, 494.0));
        let first = grid(2, tall.0, tall.1, 12.0);
        let other = grid(2, short.0, short.1, 12.0);
        assert_ne!(first.cols, other.cols, "each alone would differ");
        let kept = steady(2, Some(first.cols), short.0, short.1, 12.0);
        assert_eq!(kept.cols, first.cols);
        assert!(kept.w < first.w && kept.w * 1.25 > other.w, "and fits");
        // A panel closed: much wider, so the tiles do move.
        assert_eq!(steady(2, Some(1), 1280.0, 494.0, 12.0).cols, 2);
        // More people than the kept grid is good for.
        assert_eq!(steady(9, Some(1), 1280.0, 700.0, 12.0).cols, 3);
        assert_eq!(steady(1, Some(2), 888.0, 552.0, 12.0).cols, 1);
    }

    #[test]
    fn a_last_row_that_is_not_full_is_centred() {
        let at = |n, cols| (0..n).map(|i| half_column(n, cols, i)).collect::<Vec<_>>();
        assert_eq!(at(4, 2), [1, 3, 1, 3]);
        assert_eq!(at(5, 2), [1, 3, 1, 3, 2]);
        assert_eq!(at(5, 3), [1, 3, 5, 2, 4]);
        assert_eq!(at(1, 1), [1]);
    }

    #[test]
    fn three_people_beside_two_panels_are_not_a_thin_column() {
        // 1280 px wide with two 360 px panels: a stage about 530 x 560.
        // The old CSS (auto-fit, 280 px minimum) made one column of three
        // tiles about 180 px tall, stretched to the width.
        let g = grid(3, 530.0, 560.0, 12.0);
        let (w, _) = fit(3, 1, 530.0, 560.0, 12.0);
        assert!(g.w >= w, "{g:?}");
        assert!((g.w / g.h - ASPECT).abs() < 1e-9);
        // A wide stage: three side by side.
        assert_eq!(grid(3, 1240.0, 400.0, 12.0).cols, 3);
        // Four on a wide stage: two by two beats four across.
        assert_eq!(grid(4, 1240.0, 700.0, 12.0).cols, 2);
        // One fills what it can.
        let one = grid(1, 800.0, 450.0, 12.0);
        assert_eq!((one.cols, one.w.round()), (1, 800.0));
    }

    #[test]
    fn many_tiles_on_a_small_stage_keep_a_usable_width_and_scroll() {
        let g = grid(12, 500.0, 300.0, 12.0);
        assert!(g.w >= MIN_TILE_W, "{g:?}");
        assert_eq!(g.cols, 2);
        assert_eq!(grid(0, 500.0, 300.0, 12.0).cols, 1);
    }

    #[test]
    fn the_strip_goes_where_it_leaves_the_pinned_tile_larger() {
        let wide = spotlight(2, 1200.0, 500.0, 12.0);
        assert_eq!(wide.strip, Strip::Right);
        assert!(wide.small_w <= 300.0 + 1e-9);
        let tall = spotlight(2, 600.0, 900.0, 12.0);
        assert_eq!(tall.strip, Strip::Below);
        assert!(tall.small_h <= 225.0 + 1e-9);
        // Many in the strip: each smaller so all fit.
        let many = spotlight(6, 1200.0, 500.0, 12.0);
        assert!(many.small_h * 6.0 + 12.0 * 5.0 <= 500.0 + 1e-6, "{many:?}");
    }
}
