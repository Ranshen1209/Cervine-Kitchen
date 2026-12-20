//! Canonical half-open block intervals used by Android transfer lists.
use ck_common::{CkError, CkResult};
use serde::Serialize;
use std::{fmt::Write, iter::Copied, slice::Iter};

type Interval = (u64, u64);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct RangeSet(Vec<Interval>);

fn invalid() -> CkError {
    CkError::invalid_format(
        "RangeSet",
        "expected an even endpoint count and nonempty half-open intervals",
    )
}

impl RangeSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_ranges(ranges: impl IntoIterator<Item = Interval>) -> CkResult<Self> {
        let mut ranges: Vec<_> = ranges.into_iter().collect();
        ranges.sort_unstable();
        let mut out = Self::new();
        for (a, b) in ranges {
            if a >= b {
                return Err(invalid());
            }
            out.append(a, b);
        }
        Ok(out)
    }

    // Callers produce nonempty ranges in ascending start order.
    pub(crate) fn append(&mut self, a: u64, b: u64) {
        if let Some(last) = self.0.last_mut() {
            if a <= last.1 {
                last.1 = last.1.max(b);
                return;
            }
        }
        self.0.push((a, b));
    }

    pub fn from_str_spec(spec: &str) -> CkResult<Self> {
        Self::parse(spec, false)
    }

    // Reordering blocks in a transfer command would change the data stream.
    pub(crate) fn parse(spec: &str, ordered: bool) -> CkResult<Self> {
        let mut numbers = spec
            .split(',')
            .map(|s| s.trim().parse::<u64>().map_err(|_| invalid()));
        let count = numbers.next().ok_or_else(invalid)??;
        if count % 2 != 0 || count > spec.len() as u64 {
            return Err(invalid());
        }
        let mut ranges = Vec::new();
        let mut end = 0;
        for _ in 0..count / 2 {
            let a = numbers.next().ok_or_else(invalid)??;
            let b = numbers.next().ok_or_else(invalid)??;
            if ordered && a < end {
                return Err(invalid());
            }
            ranges.push((a, b));
            end = b;
        }
        if numbers.next().is_some() {
            return Err(invalid());
        }
        Self::from_ranges(ranges)
    }

    pub fn to_str_spec(&self) -> String {
        let mut spec = (self.0.len() * 2).to_string();
        for (a, b) in self {
            let _ = write!(spec, ",{a},{b}");
        }
        spec
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> Copied<Iter<'_, Interval>> {
        self.0.iter().copied()
    }

    /// Maximal contiguous runs, in increasing block order.
    pub fn monotonic_chunks(&self) -> impl Iterator<Item = Interval> + '_ {
        self.iter()
    }

    pub fn total_blocks(&self) -> u64 {
        // Disjoint intervals can cover at most u64::MAX blocks.
        self.iter().map(|(a, b)| b - a).sum()
    }

    pub fn first(&self, mut n: u64) -> Self {
        let mut out = Self::new();
        for (a, b) in self {
            if n == 0 {
                break;
            }
            let take = n.min(b - a);
            out.append(a, a + take);
            n -= take;
        }
        out
    }

    fn intersections<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = Interval> + 'a {
        // Transfer lists can contain many small commands indexing one large map.
        let from = |set: &Self, rhs: &Self| {
            let first = rhs.0.first().map_or(0, |r| r.0);
            set.0.partition_point(|&(_, end)| end <= first)
        };
        let mut left = self.0[from(self, other)..].iter().copied().peekable();
        let mut right = other.0[from(other, self)..].iter().copied().peekable();
        std::iter::from_fn(move || loop {
            let &(a, b) = left.peek()?;
            let &(c, d) = right.peek()?;
            if b <= d {
                left.next();
            }
            if d <= b {
                right.next();
            }
            if a < d && c < b {
                return Some((a.max(c), b.min(d)));
            }
        })
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.intersections(other).next().is_some()
    }

    pub fn intersect(&self, other: &Self) -> Self {
        Self(self.intersections(other).collect())
    }

    pub fn union(&self, other: &Self) -> Self {
        let mut out = Self::new();
        let mut right = other.iter().peekable();
        for (a, b) in self {
            while let Some((c, d)) = right.next_if(|&(c, _)| c < a) {
                out.append(c, d);
            }
            out.append(a, b);
        }
        for (c, d) in right {
            out.append(c, d);
        }
        out
    }

    pub fn subtract(&self, other: &Self) -> Self {
        let mut out = Self::new();
        let mut right = other.iter().peekable();
        for (mut a, b) in self {
            while let Some(&(c, d)) = right.peek() {
                if c >= b {
                    break;
                }
                if c > a {
                    out.append(a, c);
                }
                a = a.max(d);
                if d >= b {
                    break;
                }
                right.next();
            }
            if a < b {
                out.append(a, b);
            }
        }
        out
    }
}

impl<'a> IntoIterator for &'a RangeSet {
    type Item = Interval;
    type IntoIter = Copied<Iter<'a, Interval>>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl IntoIterator for RangeSet {
    type Item = Interval;
    type IntoIter = std::vec::IntoIter<Interval>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_specs() -> CkResult<()> {
        let set = RangeSet::from_str_spec("8,20,30,0,5,3,9,9,10")?;
        assert_eq!(set.to_str_spec(), "4,0,10,20,30");
        assert_eq!(set.total_blocks(), 20);
        assert_eq!(set.first(13).to_str_spec(), "4,0,10,20,23");
        assert_eq!(set.first(0).to_str_spec(), "0");
        assert_eq!(set.first(u64::MAX), set);
        assert_eq!(
            set.monotonic_chunks().collect::<Vec<_>>(),
            [(0, 10), (20, 30)]
        );
        for bad in [
            "",
            "1,2",
            "2,1,1",
            "2,4,3",
            "2,-1,2",
            "4,0,1",
            "0,1",
            "2,0,18446744073709551616",
        ] {
            assert!(RangeSet::from_str_spec(bad).is_err(), "{bad}");
        }
        let all = RangeSet::from_ranges([(0, u64::MAX)])?;
        assert_eq!(all.subtract(&set).total_blocks(), u64::MAX - 20);
        assert!(!set.overlaps(&RangeSet::from_ranges([(10, 20)])?));
        Ok(())
    }

    #[test]
    fn exhaustive_six_block_algebra() -> CkResult<()> {
        let sets = (0..64)
            .map(|mask| {
                RangeSet::from_ranges((0..6).filter(|i| mask & (1 << i) != 0).map(|i| (i, i + 1)))
            })
            .collect::<CkResult<Vec<_>>>()?;
        for (i, a) in sets.iter().enumerate() {
            assert_eq!(&RangeSet::from_str_spec(&a.to_str_spec())?, a);
            for (j, b) in sets.iter().enumerate() {
                assert_eq!(a.intersect(b), sets[i & j]);
                assert_eq!(a.subtract(b), sets[i & !j]);
                assert_eq!(a.union(b), sets[i | j]);
                assert_eq!(a.overlaps(b), i & j != 0);
            }
        }
        Ok(())
    }
}
