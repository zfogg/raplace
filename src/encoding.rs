use anyhow::{Result, ensure};
use std::{borrow::Cow, fmt};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encoding {
    #[default]
    Utf8,
    Ascii,
    Binary,
}

// Keep ASCII syntax intact and represent each high byte with one Unicode scalar.
// Private-use characters are stable under case conversion and whitespace handling.
const BYTE_BASE: u32 = 0xE000;

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "utf8",
            Self::Ascii => "ascii",
            Self::Binary => "binary",
        }
    }

    pub fn source(self, bytes: &[u8]) -> Result<Cow<'_, str>> {
        if self == Self::Utf8 {
            return Ok(Cow::Borrowed(std::str::from_utf8(bytes)?));
        }
        if bytes.is_ascii() {
            // SAFETY: Every ASCII byte is a complete UTF-8 code point.
            return Ok(Cow::Borrowed(unsafe {
                std::str::from_utf8_unchecked(bytes)
            }));
        }
        ensure!(self == Self::Binary, "expected ASCII bytes");
        let mut lifted = String::with_capacity(bytes.len());
        lifted.extend(bytes.iter().map(|&byte| {
            if byte.is_ascii() {
                char::from(byte)
            } else {
                char::from_u32(BYTE_BASE + u32::from(byte)).unwrap()
            }
        }));
        Ok(Cow::Owned(lifted))
    }

    fn validate(self, bytes: &[u8]) -> Result<()> {
        ensure!(
            self != Self::Ascii || bytes.is_ascii(),
            "expected ASCII bytes"
        );
        Ok(())
    }

    pub fn output(self, text: String) -> Result<Vec<u8>> {
        self.validate(text.as_bytes())?;
        if self != Self::Binary || text.is_ascii() {
            return Ok(text.into_bytes());
        }
        let mut bytes = text.into_bytes();
        let mut input = 0;
        let mut output = 0;
        while input < bytes.len() {
            // U+E080 through U+E0FF encode as EE 82/83 80..BF in UTF-8.
            if let Some([0xee, high @ (0x82 | 0x83), low, ..]) = bytes.get(input..) {
                bytes[output] = ((high & 3) << 6) | (low & 63);
                input += 3;
            } else {
                bytes[output] = bytes[input];
                input += 1;
            }
            output += 1;
        }
        bytes.truncate(output);
        Ok(bytes)
    }
}

impl fmt::Display for Encoding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_round_trips_all_bytes() -> Result<()> {
        let bytes = (0..=255).collect::<Vec<_>>();
        assert_eq!(
            Encoding::Binary.output(Encoding::Binary.source(&bytes)?.into_owned())?,
            bytes
        );
        Ok(())
    }

    #[test]
    fn text_encodings_validate_sources_and_outputs() -> Result<()> {
        assert_eq!(Encoding::Utf8.source("café".as_bytes())?, "café");
        assert!(Encoding::Utf8.source(&[0xff]).is_err());
        assert!(Encoding::Ascii.source("café".as_bytes()).is_err());
        assert!(Encoding::Ascii.output("café".into()).is_err());
        assert_eq!(Encoding::Ascii.output("xyz\0".into())?, b"xyz\0");
        Ok(())
    }
}
