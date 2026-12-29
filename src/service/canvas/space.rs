//! Where a frame goes that nobody chose a place for: beside the others, over none of them.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// How far from the middle of the canvas a corner can be, in each direction.
pub const FARTHEST: i64 = 10_000_000;
pub const SMALLEST: i64 = 40;
pub const LARGEST: i64 = 10_000;
/// Between two frames.
const GAP: i64 = 80;
/// How wide the server lets the frames get before it begins another row: some four screens.
const ROW: i64 = 5 * 1280;

/// In the canvas's units, which are CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

impl Area {
    pub fn check(self) -> Result<Self> {
        for (field, at) in [("x", self.x), ("y", self.y)] {
            if !(-FARTHEST..=FARTHEST).contains(&at) {
                let message = format!("must be from -{FARTHEST} to {FARTHEST}");
                return Err(Error::invalid(field, message));
            }
        }
        check_size(self.width, self.height)?;
        Ok(self)
    }

    fn right(&self) -> i64 {
        self.x + self.width
    }

    fn bottom(&self) -> i64 {
        self.y + self.height
    }

    /// Whether the two are nearer than frames that the server puts side by side.
    fn crowds(&self, other: &Self) -> bool {
        self.x < other.right() + GAP
            && other.x < self.right() + GAP
            && self.y < other.bottom() + GAP
            && other.y < self.bottom() + GAP
    }
}

pub fn check_size(width: i64, height: i64) -> Result<()> {
    for (field, size) in [("width", width), ("height", height)] {
        if !(SMALLEST..=LARGEST).contains(&size) {
            let message = format!("must be from {SMALLEST} to {LARGEST}");
            return Err(Error::invalid(field, message));
        }
    }
    Ok(())
}

/// The place for a frame of this size: at the right of one that is there, in the order of reading, while the row is not
/// too long, or below all of them.
pub fn free(there: &[Area], width: i64, height: i64) -> Area {
    let at = |x, y| Area {
        x,
        y,
        width,
        height,
    };
    let Some(left) = there.iter().map(|area| area.x).min() else {
        return at(0, 0);
    };
    let top = there.iter().map(|area| area.y).min().unwrap_or(0);
    let bottom = there.iter().map(Area::bottom).max().unwrap_or(0);
    let mut beside: Vec<Area> = there
        .iter()
        .map(|area| at(area.right() + GAP, area.y))
        .filter(|area| area.right() <= left + ROW)
        .collect();
    beside.sort_by_key(|area| (area.y, area.x));
    // Above, if somebody put a frame at the very end.
    let rows = [at(left, bottom + GAP), at(left, top - GAP - height)];
    let mut all = beside.into_iter().chain(rows);
    let fits = |area: &Area| area.check().is_ok() && !there.iter().any(|other| area.crowds(other));
    all.find(fits).unwrap_or(at(0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: i64, y: i64, width: i64, height: i64) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_new_frame_goes_beside_the_others_and_over_none() {
        let mut there = Vec::new();
        for n in 0..200 {
            let (width, height) = (300 + n % 7 * 200, 200 + n % 5 * 300);
            let next = free(&there, width, height);
            assert!(!there.iter().any(|other| next.crowds(other)), "{next:?}");
            there.push(next);
        }
        assert_eq!((there[0].x, there[0].y), (0, 0));
        assert_eq!((there[1].x, there[1].y), (300 + GAP, 0));
        let right = there.iter().map(Area::right).max().unwrap();
        assert!(right <= ROW, "{right}");
    }

    #[test]
    fn the_place_that_one_left_is_taken_again() {
        let there = [area(0, 0, 1000, 500), area(2160, 0, 1000, 500)];
        assert_eq!(free(&there, 1000, 500), area(1080, 0, 1000, 500));
        // Too wide for it.
        assert_eq!(free(&there, 1200, 500), area(3240, 0, 1200, 500));
    }

    #[test]
    fn it_never_goes_past_the_end() {
        let end = area(-FARTHEST, FARTHEST, 100, 100);
        let wide = free(&[end], LARGEST, LARGEST);
        assert_eq!((wide.x, wide.y), (-FARTHEST, FARTHEST - GAP - LARGEST));
        let both = [end, area(-FARTHEST, -FARTHEST, 100, 100)];
        assert!(free(&both, LARGEST, LARGEST).check().is_ok());
    }
}
