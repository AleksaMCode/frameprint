//! Mapping frames to barcode stripes.
//!
//! Frames are decoded at a constant frame rate, so frame `i` shows time
//! `i / rate` and splitting by frame number is splitting by time. Stripe `c`
//! of `S` covers the frames `i` with `floor(i × S / N) = c`, where `N` is the
//! expected number of frames. Integer maths keeps the split exact and the
//! same on every machine.

use std::ops::Range;

use super::Error;

/// Which frames belong to which stripe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkPlan {
    stripes: u32,
    frames: u64,
}

impl ChunkPlan {
    /// Splits `frames` expected frames into `stripes` stripes.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidRequest`] if either is 0.
    pub fn new(stripes: u32, frames: u64) -> Result<Self, Error> {
        if stripes == 0 || frames == 0 {
            return Err(Error::InvalidRequest(format!(
                "need at least one stripe and one frame, got {stripes} stripes and {frames} frames"
            )));
        }
        Ok(Self { stripes, frames })
    }

    /// Number of stripes.
    pub const fn stripes(&self) -> u32 {
        self.stripes
    }

    /// Number of frames the plan was made for.
    pub const fn frames(&self) -> u64 {
        self.frames
    }

    /// The stripe that frame `index` belongs to. Frames past the expected
    /// count (decoders sometimes produce one or two extra) go to the last
    /// stripe.
    pub fn stripe_of(&self, index: u64) -> u32 {
        let stripe = u128::from(index) * u128::from(self.stripes) / u128::from(self.frames);
        u32::try_from(stripe)
            .unwrap_or(u32::MAX)
            .min(self.stripes - 1)
    }

    /// The frames of stripe `stripe`. Empty when there are fewer frames than
    /// stripes and this stripe gets none, or when `stripe` is out of range.
    pub fn frames_of(&self, stripe: u32) -> Range<u64> {
        if stripe >= self.stripes {
            return self.frames..self.frames;
        }
        self.first_frame(stripe)..self.first_frame(stripe + 1)
    }

    /// The first frame `i` with `i × S / N >= stripe`, i.e. `ceil(stripe × N / S)`.
    fn first_frame(&self, stripe: u32) -> u64 {
        let product = u128::from(stripe) * u128::from(self.frames);
        let stripes = u128::from(self.stripes);
        let first = product.div_ceil(stripes);
        u64::try_from(first).unwrap_or(u64::MAX)
    }
}

/// How far decoding has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Frames decoded so far.
    pub frames_done: u64,
    /// Frames expected in total.
    pub frames_expected: u64,
}

impl Progress {
    /// Fraction done, from 0.0 to 1.0. Never above 1.0, even when the decoder
    /// produces more frames than expected.
    pub fn fraction(&self) -> f64 {
        if self.frames_expected == 0 {
            return 1.0;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "frame counts are far below 2^53, where f64 is exact"
        )]
        let fraction = self.frames_done as f64 / self.frames_expected as f64;
        fraction.min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(stripes: u32, frames: u64) -> ChunkPlan {
        ChunkPlan::new(stripes, frames).unwrap()
    }

    #[test]
    fn zero_stripes_or_frames_is_invalid() {
        assert!(matches!(
            ChunkPlan::new(0, 10),
            Err(Error::InvalidRequest(_))
        ));
        assert!(matches!(
            ChunkPlan::new(10, 0),
            Err(Error::InvalidRequest(_))
        ));
        let p = plan(3, 7);
        assert_eq!((p.stripes(), p.frames()), (3, 7));
    }

    #[test]
    fn two_hour_film_at_hd_width() {
        // 2 h at 24 fps into 1920 stripes: exactly 90 frames each.
        let p = plan(1920, 172_800);
        assert_eq!(p.frames_of(0), 0..90);
        assert_eq!(p.frames_of(1), 90..180);
        assert_eq!(p.frames_of(1919), 172_710..172_800);
        assert_eq!(p.stripe_of(89), 0);
        assert_eq!(p.stripe_of(90), 1);
        assert_eq!(p.stripe_of(172_799), 1919);
    }

    #[test]
    fn uneven_split_spreads_the_remainder() {
        let p = plan(3, 10);
        let sizes: Vec<u64> = (0..3)
            .map(|s| p.frames_of(s).end - p.frames_of(s).start)
            .collect();
        assert_eq!(sizes, [4, 3, 3]);
    }

    #[test]
    fn extra_frames_go_to_the_last_stripe() {
        let p = plan(4, 8);
        assert_eq!(p.stripe_of(8), 3);
        assert_eq!(p.stripe_of(1_000), 3);
        assert_eq!(p.stripe_of(u64::MAX), 3);
    }

    #[test]
    fn fewer_frames_than_stripes_leaves_some_stripes_empty() {
        let p = plan(10, 3);
        let empty = (0..10).filter(|&s| p.frames_of(s).is_empty()).count();
        assert_eq!(empty, 7);
        assert_eq!(p.frames_of(10), 3..3);
    }

    #[test]
    fn stripe_of_and_frames_of_agree_and_cover_every_frame() {
        for stripes in 1..=40_u32 {
            for frames in 1..=120_u64 {
                let p = plan(stripes, frames);
                let mut next = 0;
                for stripe in 0..stripes {
                    let range = p.frames_of(stripe);
                    assert_eq!(range.start, next, "S={stripes} N={frames} stripe {stripe}");
                    for index in range.clone() {
                        assert_eq!(p.stripe_of(index), stripe, "S={stripes} N={frames}");
                    }
                    next = range.end;
                }
                assert_eq!(next, frames, "S={stripes} N={frames}");
            }
        }
    }

    #[test]
    fn huge_values_do_not_overflow() {
        let p = plan(u32::MAX, u64::MAX);
        assert_eq!(p.stripe_of(u64::MAX - 1), u32::MAX - 1);
        assert_eq!(p.frames_of(u32::MAX - 1).end, u64::MAX);
    }

    #[test]
    fn progress_fraction() {
        let progress = |done, expected| Progress {
            frames_done: done,
            frames_expected: expected,
        };
        assert!((progress(0, 48).fraction() - 0.0).abs() < f64::EPSILON);
        assert!((progress(12, 48).fraction() - 0.25).abs() < f64::EPSILON);
        assert!((progress(48, 48).fraction() - 1.0).abs() < f64::EPSILON);
        assert!((progress(50, 48).fraction() - 1.0).abs() < f64::EPSILON);
        assert!((progress(0, 0).fraction() - 1.0).abs() < f64::EPSILON);
    }
}
