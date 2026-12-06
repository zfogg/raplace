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
        if self == Self::Binary && !bytes.is_ascii() {
            return Ok(Cow::Owned(
                bytes
                    .iter()
                    .map(|&byte| {
                        if byte.is_ascii() {
                            char::from(byte)
                        } else {
                            char::from_u32(BYTE_BASE + u32::from(byte)).unwrap()
                        }
                    })
                    .collect(),
            ));
        }
        self.validate(bytes)?;
        Ok(Cow::Borrowed(std::str::from_utf8(bytes)?))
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
        let mut bytes = Vec::with_capacity(text.len());
        for ch in text.chars() {
            let scalar = u32::from(ch);
            if (BYTE_BASE + 0x80..=BYTE_BASE + 0xFF).contains(&scalar) {
                bytes.push((scalar - BYTE_BASE) as u8);
            } else {
                bytes.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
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
