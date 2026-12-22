//! How the phone is held, from the shape of its camera picture. The picture
//! itself is never decoded.

/// What the last complete picture said. The next ones do not repeat it.
#[derive(Default)]
pub(super) struct Camera {
    wide: Option<bool>,
}

impl Camera {
    /// Whether the phone is held sideways. `turns` is the rotation of this
    /// picture in quarter turns.
    pub(super) fn sideways(&mut self, picture: &[u8], turns: u8) -> Option<bool> {
        if let Some((width, height)) = size(picture) {
            self.wide = Some(width > height);
        }
        self.wide.map(|wide| wide != (turns % 2 == 1))
    }
}

/// Macroblocks across and down, from the parameters that come first.
fn size(picture: &[u8]) -> Option<(u32, u32)> {
    const PARAMETERS: u8 = 7;
    let start = |at: &usize| picture[*at..].starts_with(&[0, 0, 1]);
    let units = (0..picture.len())
        .filter(start)
        .map(|at| &picture[at + 3..]);
    for unit in units {
        match unit.first()? & 31 {
            PARAMETERS => return Bits::new(&unit[1..]).size(),
            // The picture has begun.
            1..=5 => return None,
            _ => {}
        }
    }
    None
}

/// The start of an H.264 sequence parameter set, section 7.3.2.1.1.
struct Bits {
    data: Vec<u8>,
    at: usize,
}

impl Bits {
    fn new(unit: &[u8]) -> Self {
        // Two zeros are followed by a 3 that is not part of the values.
        let mut data = Vec::new();
        for &byte in unit.iter().take(64) {
            if !(byte == 3 && data.ends_with(&[0, 0])) {
                data.push(byte);
            }
        }
        Self { data, at: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit.into())
    }

    /// Exp-Golomb. The signed form has the same length.
    fn number(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
        }
        if zeros > 16 {
            return None;
        }
        let mut value = 1;
        for _ in 0..zeros {
            value = value << 1 | self.bit()?;
        }
        Some(value - 1)
    }

    fn size(mut self) -> Option<(u32, u32)> {
        let profile = *self.data.first()?;
        self.at = 24;
        self.number()?;
        if matches!(profile, 44 | 83 | 86 | 100 | 110 | 118 | 122 | 128 | 244) {
            if self.number()? == 3 {
                self.bit()?;
            }
            self.number()?;
            self.number()?;
            self.bit()?;
            // Phones send no scaling matrix.
            if self.bit()? == 1 {
                return None;
            }
        }
        self.number()?;
        match self.number()? {
            0 => {
                self.number()?;
            }
            1 => {
                self.bit()?;
                self.number()?;
                self.number()?;
                for _ in 0..self.number()? {
                    self.number()?;
                }
            }
            _ => {}
        }
        self.number()?;
        self.bit()?;
        let (width, height) = (self.number()? + 1, self.number()? + 1);
        // Interlaced pictures count their rows in pairs.
        Some((width, height * (2 - self.bit()?)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::picture::Encoder;
    use super::*;
    use image::RgbImage;

    #[test]
    fn the_phone_is_sideways_when_its_upright_picture_is_wide() {
        for (width, height) in [(640, 480), (480, 640), (1280, 720), (368, 640)] {
            let mut encoder = Encoder::new().unwrap();
            let picture = RgbImage::new(width, height);
            let first = encoder.encode(&picture).unwrap();
            assert_eq!(size(&first), Some((width / 16, height / 16)));
            let next = encoder.encode(&picture).unwrap();
            assert_eq!(size(&next), None);
            let mut camera = Camera::default();
            assert_eq!(camera.sideways(&next, 0), None);
            assert_eq!(camera.sideways(&first, 0), Some(width > height));
            // Phones can also turn the picture without encoding it again.
            assert_eq!(camera.sideways(&next, 1), Some(width < height));
            assert_eq!(camera.sideways(&next, 2), Some(width > height));
            assert_eq!(camera.sideways(&next, 3), Some(width < height));
        }
    }

    #[test]
    fn a_high_profile_is_read_and_damaged_data_is_ignored() {
        // 1280 × 720, High profile, level 3.1.
        let high = [
            0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x50, 0x05, 0xbb, 0x01, 0x10,
        ];
        assert_eq!(size(&high), Some((80, 45)));
        for end in 0..12 {
            assert_eq!(size(&high[..end]), None, "{end}");
        }
        assert_eq!(size(&[0, 0, 1, 0x67, 66, 0, 31, 0, 0, 0, 0, 0, 0]), None);
    }
}
