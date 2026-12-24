//! Which bytes of a file are needed, for formats that say where things are by their place in it: nothing may move,
//! so what goes is overwritten.

use std::ops::Range;

/// The most things that are kept in mind of one file: pages, strips, images. A real one has far fewer, and one
/// made to have more would take much more memory than its size.
pub const MANY: usize = 200_000;

/// Places in a file. They may touch, overlap and repeat, as whoever wrote the file wished.
#[derive(Default)]
pub struct Ranges(Vec<Range<usize>>);

/// The same, in order, none empty and none touching another.
pub struct Merged(Vec<Range<usize>>);

impl Ranges {
    pub fn add(&mut self, range: Range<usize>) -> Option<()> {
        if !range.is_empty() {
            (self.0.len() < MANY).then(|| self.0.push(range))?;
        }
        Some(())
    }

    pub fn iter(&self) -> impl Iterator<Item = &Range<usize>> {
        self.0.iter()
    }

    pub fn merged(mut self) -> Merged {
        self.0.sort_unstable_by_key(|range| range.start);
        let mut merged: Vec<Range<usize>> = Vec::new();
        for range in self.0 {
            match merged.last_mut() {
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ => merged.push(range),
            }
        }
        Merged(merged)
    }
}

impl Merged {
    pub fn iter(&self) -> impl Iterator<Item = &Range<usize>> {
        self.0.iter()
    }

    pub fn overlaps(&self, range: &Range<usize>) -> bool {
        let next = self.0.partition_point(|kept| kept.end <= range.start);
        !range.is_empty() && self.0.get(next).is_some_and(|kept| kept.start < range.end)
    }

    /// Whether all of it is in one of these.
    pub fn cover(&self, range: &Range<usize>) -> bool {
        let next = self.0.partition_point(|kept| kept.end < range.end);
        let holds = |kept: &Range<usize>| kept.start <= range.start;
        range.is_empty() || self.0.get(next).is_some_and(holds)
    }

    /// Overwrites what is in `within` and in none of these.
    pub fn blank_others(&self, bytes: &mut [u8], within: Range<usize>) {
        let mut at = within.start;
        let first = self.0.partition_point(|kept| kept.end <= within.start);
        for kept in &self.0[first..] {
            if kept.start >= within.end {
                break;
            }
            if kept.start > at {
                bytes[at..kept.start].fill(0);
            }
            at = kept.end;
        }
        if at < within.end {
            bytes[at..within.end].fill(0);
        }
    }
}

/// Takes the metadata out of whole JPEGs that are inside of another file, each in its place. What it leaves free
/// comes after the end of the image, where nobody reads.
pub fn clean_jpegs(bytes: &mut [u8], mut images: Vec<Range<usize>>) -> Option<()> {
    images.sort_unstable_by_key(|range| (range.start, range.end));
    images.dedup();
    // Those of a real file do not share their bytes, and those of a made one could keep us busy.
    let all: usize = images.iter().map(Range::len).sum();
    if all > bytes.len() {
        return None;
    }
    for place in images {
        let image = bytes.get_mut(place)?;
        let clean = super::jpeg(image)?;
        let (start, rest) = image.split_at_mut_checked(clean.len())?;
        start.copy_from_slice(&clean);
        rest.fill(0);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_needed_is_overwritten() {
        let mut ranges = Ranges::default();
        for range in [6..8, 2..4, 3..5, 9..9, 2..3] {
            ranges.add(range).unwrap();
        }
        let merged = ranges.merged();
        assert_eq!(merged.0, [2..5, 6..8]);
        for (range, overlaps, covered) in [
            (0..2, false, false),
            (0..3, true, false),
            (2..5, true, true),
            (3..4, true, true),
            (4..7, true, false),
            (5..6, false, false),
            (8..9, false, false),
            (7..7, false, true),
        ] {
            assert_eq!(merged.overlaps(&range), overlaps, "{range:?}");
            assert_eq!(merged.cover(&range), covered, "{range:?}");
        }
        let mut bytes = [1; 10];
        merged.blank_others(&mut bytes, 1..10);
        assert_eq!(bytes, [1, 0, 1, 1, 1, 0, 1, 1, 0, 0]);
        let mut bytes = [1; 10];
        merged.blank_others(&mut bytes, 3..7);
        assert_eq!(bytes, [1, 1, 1, 1, 1, 0, 1, 1, 1, 1]);
    }
}
