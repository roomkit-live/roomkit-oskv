//! The size of the images that a model reads without shrinking them first.
type Size = (u32, u32);

/// The largest image that a Claude model reads as it is. See
/// <https://platform.claude.com/docs/en/build-with-claude/vision-coordinates>.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limits {
    edge: u32,
    tokens: u32,
}
const STANDARD: Limits = Limits {
    edge: 1568,
    tokens: 1568,
};
const HIGH: Limits = Limits {
    edge: 2576,
    tokens: 4784,
};
/// Claude reads squares of this side, and each one is a token.
const PATCH: u32 = 28;

impl Limits {
    // The limits of a model, whichever service serves it. A model without a
    // readable version gets the smaller ones, which every Claude model keeps.
    fn of(model: &str) -> Option<Self> {
        let model = model.to_ascii_lowercase();
        let (_, name) = model.split_once("claude")?;
        // A later number of one or two digits is the minor version. A longer
        // one is a date.
        let mut parts = name
            .split(['-', '.', ':', '@', '_', '/'])
            .skip_while(|part| part.parse::<u32>().is_err())
            .map(|part| part.parse::<u32>().ok().filter(|n| *n < 100));
        let major = parts.next().flatten().unwrap_or(0);
        let minor = parts.next().flatten().unwrap_or(0);
        Some(if (major, minor) >= (4, 7) {
            HIGH
        } else {
            STANDARD
        })
    }

    fn keeps(self, (width, height): Size) -> bool {
        let (across, down) = (width.div_ceil(PATCH), height.div_ceil(PATCH));
        across.max(down) * PATCH <= self.edge && across * down <= self.tokens
    }

    // The same steps and the same rounding as the reference in the page above.
    fn fit(self, (width, height): Size) -> Size {
        if self.keeps((width, height)) {
            return (width, height);
        }
        if height > width {
            let (height, width) = self.fit((height, width));
            return (width, height);
        }
        let ratio = f64::from(width) / f64::from(height);
        let short = |long: u32| ((f64::from(long) / ratio).round_ties_even() as u32).max(1);
        let (mut kept, mut over) = (1, width);
        while kept + 1 < over {
            let middle = kept.midpoint(over);
            if self.keeps((middle, short(middle))) {
                kept = middle;
            } else {
                over = middle;
            }
        }
        (kept, short(kept))
    }
}

/// The size at which to send an image to this model, so that the coordinates
/// in its answer belong to the image that was sent.
pub fn image_size(model: &str, image: Size) -> Size {
    // An empty image has nothing to fit.
    let limits = Limits::of(model).filter(|_| image.0 > 0 && image.1 > 0);
    limits.map_or(image, |limits| limits.fit(image))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARGE: Size = (3840, 2160);

    // The sizes that the reference implementation of Anthropic gives.
    #[test]
    fn a_large_image_gets_the_size_that_claude_would_give_it() {
        for (image, standard, high) in [
            ((1092, 1092), (1092, 1092), (1092, 1092)),
            ((1512, 982), (1372, 891), (1512, 982)),
            ((1920, 1080), (1456, 819), (1920, 1080)),
            ((2000, 1500), (1270, 952), (2000, 1500)),
            ((1075, 1520), (924, 1307), (1075, 1520)),
            ((3440, 1440), (1568, 656), (2576, 1078)),
            (LARGE, (1456, 819), (2576, 1449)),
        ] {
            assert_eq!(STANDARD.fit(image), standard, "{image:?}");
            assert_eq!(HIGH.fit(image), high, "{image:?}");
            // What was sent is never resized again.
            assert!(STANDARD.keeps(standard) && HIGH.keeps(high));
        }
    }

    #[test]
    fn the_limits_follow_the_version_of_a_claude_model() {
        for model in [
            "claude-opus-4-7",
            "claude-opus-5-6",
            "claude-sonnet-5",
            "claude-haiku-5-5",
            "claude-fable-5-2-20261101",
            "anthropic/claude-opus-4.8",
            "anthropic/claude-sonnet-5.6:beta",
            "us.anthropic.claude-opus-4-8-v1:0",
        ] {
            assert_eq!(Limits::of(model), Some(HIGH), "{model}");
        }
        for model in [
            "claude-haiku-4-5-20251001",
            "claude-opus-4-6",
            "claude-opus-4-20250514",
            "claude-3-5-sonnet-20241022",
            "anthropic/claude-3.7-sonnet",
            "claude-mythos-preview",
            "Claude",
        ] {
            assert_eq!(Limits::of(model), Some(STANDARD), "{model}");
        }
        for model in ["gpt-6.1-terra", "gemini-3-pro", "org/flash:online"] {
            assert_eq!(Limits::of(model), None, "{model}");
            assert_eq!(image_size(model, LARGE), LARGE);
        }
    }
}
