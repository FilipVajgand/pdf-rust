//! Pictures as plain pixels.

/// The pixels of a picture, row by row from the top, with a byte for each colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub data: Vec<u8>,
    pub width: usize,
    pub height: usize,
    /// How many colours each pixel has.
    pub channels: usize,
}

/// JPEG looks at squares of this size.
const SQUARE: usize = 16;

impl Pixels {
    /// The same picture with fewer pixels. Each one is the average of the area that it covers.
    pub fn scaled(self, width: usize, height: usize) -> Self {
        if (width, height) == (self.width, self.height) {
            return self;
        }
        let n = self.channels;
        let (columns, rows) = (shares(self.width, width), shares(self.height, height));
        let mut data = Vec::with_capacity(width * height * n);
        let mut sums = vec![0u32; self.width * n];
        for (first, shares) in &rows {
            sums.fill(0);
            for (row, share) in (*first..).zip(shares) {
                let row = &self.data[row * self.width * n..][..self.width * n];
                sums.iter_mut().zip(row).for_each(|(sum, value)| *sum += share * *value as u32);
            }
            for (first, shares) in &columns {
                for channel in 0..n {
                    let values = sums[first * n + channel..].iter().step_by(n);
                    let sum: u64 = values.zip(shares).map(|(sum, share)| *sum as u64 * *share as u64).sum();
                    data.push(((sum + (1 << 31)) >> 32) as u8);
                }
            }
        }
        Self { data, width, height, channels: n }
    }

    /// The same for a picture that's partly transparent. The colours of invisible pixels don't matter, so they
    /// mustn't show at the edges of what's visible.
    pub fn scaled_with(&self, opacity: &Self, width: usize, height: usize) -> Self {
        let n = self.channels;
        let scaled;
        let opacity = if (opacity.width, opacity.height) == (self.width, self.height) {
            &opacity.data
        } else {
            scaled = opacity.clone().scaled(self.width, self.height);
            &scaled.data
        };
        let mut both = Vec::with_capacity(opacity.len() * (n + 1));
        for (colors, a) in self.data.chunks_exact(n).zip(opacity) {
            both.extend(colors.iter().map(|c| ((*c as u32 * *a as u32 + 127) / 255) as u8));
            both.push(*a);
        }
        let both = Self { data: both, channels: n + 1, ..*self }.scaled(width, height);
        let (mut colors, mut opacity) = (Vec::with_capacity(width * height * n), Vec::with_capacity(width * height));
        for pixel in both.data.chunks_exact(n + 1) {
            let a = pixel[n] as u32;
            colors.extend(
                pixel[..n].iter().map(|c| (*c as u32 * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8),
            );
            opacity.push(pixel[n]);
        }
        let mut colors = Self { data: colors, width, height, channels: n };
        colors.fill_invisible(&opacity);
        colors
    }

    /// Gives invisible pixels the usual colour of the visible ones around them. A sharp edge between them would
    /// leave traces in a JPEG.
    fn fill_invisible(&mut self, opacity: &[u8]) {
        let (n, mut usual) = (self.channels, vec![255; self.channels]);
        for top in (0..self.height).step_by(SQUARE) {
            for left in (0..self.width).step_by(SQUARE) {
                let rows = top..(top + SQUARE).min(self.height);
                let right = (left + SQUARE).min(self.width);
                let square: Vec<usize> =
                    rows.flat_map(|y| (left..right).map(move |x| (y, x))).map(|(y, x)| y * self.width + x).collect();
                let (visible, invisible): (Vec<_>, Vec<_>) = square.into_iter().partition(|at| opacity[*at] > 0);
                for (channel, usual) in usual.iter_mut().enumerate() {
                    let sum: usize = visible.iter().map(|at| self.data[at * n + channel] as usize).sum();
                    // An empty square looks like the one before it.
                    *usual = sum.checked_div(visible.len()).map_or(*usual, |average| average as u8);
                }
                for at in invisible {
                    self.data[at * n..][..n].copy_from_slice(&usual);
                }
            }
        }
    }
}

/// For each new position along one side: the first old one that it covers, and how much each of them counts.
/// Together they're always 65,536.
fn shares(old: usize, new: usize) -> Vec<(usize, Vec<u32>)> {
    let edge = |i: usize| i as f64 * old as f64 / new as f64;
    let one = |i: usize| {
        let (from, to) = (edge(i), edge(i + 1));
        let (first, last) = (from.floor() as usize, (to.ceil() as usize).min(old));
        // Rounding what comes before each edge, instead of each share, leaves nothing over.
        let before = |at: usize| ((at as f64).clamp(from, to) - from) / (to - from) * 65_536.0;
        let share = |at: usize| (before(at + 1).round() - before(at).round()) as u32;
        (first, (first..last).map(share).collect())
    };
    (0..new).map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(width: usize, height: usize, data: Vec<u8>) -> Pixels {
        Pixels { data, width, height, channels: 1 }
    }

    #[test]
    fn shares_always_add_up() {
        for (old, new) in [(1, 1), (3, 2), (1000, 999), (3508, 1123), (20_000, 7), (65_535, 1)] {
            let all = shares(old, new);
            assert!(all.iter().all(|(_, shares)| shares.iter().sum::<u32>() == 65_536), "{old} to {new}");
            assert!(all.iter().all(|(first, shares)| first + shares.len() <= old));
        }
    }

    #[test]
    fn averages_are_exact() {
        assert_eq!(gray(4, 2, vec![0, 100, 7, 7, 100, 200, 7, 7]).scaled(2, 1), gray(2, 1, vec![100, 7]));
        assert_eq!(gray(3, 1, vec![0, 0, 2]).scaled(1, 1), gray(1, 1, vec![1]));
        // The one in the middle counts for both sides.
        assert_eq!(gray(3, 1, vec![0, 90, 240]).scaled(2, 1), gray(2, 1, vec![30, 190]));
        let white = gray(1000, 700, vec![255; 700_000]);
        assert_eq!(white.scaled(333, 77), gray(333, 77, vec![255; 333 * 77]));
    }

    #[test]
    fn invisible_colours_stay_invisible() {
        let colors = Pixels { data: vec![200, 100, 50, 0, 0, 0], width: 2, height: 1, channels: 3 };
        let colors = colors.scaled_with(&gray(2, 1, vec![255, 0]), 1, 1);
        assert!(colors.data.iter().zip([200, 100, 50]).all(|(a, b)| a.abs_diff(b) <= 1), "{:?}", colors.data);
    }
}
