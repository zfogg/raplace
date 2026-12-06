use anyhow::{Context, Result, bail};
use std::{path::Path, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

// This public key material and context define the v1 file ordering.
static KEY: LazyLock<[u8; 32]> = LazyLock::new(|| {
    blake3::derive_key("zfogg/raplace deterministic file ordering v1", b"raplace")
});

type Key = ([u8; 32], String);

fn key(path: &Path) -> Result<Key> {
    let mut name = String::new();
    for component in path.components() {
        let part = component
            .as_os_str()
            .to_str()
            .with_context(|| format!("filename must be Unicode: {}", path.display()))?;
        if !name.is_empty() {
            name.push('/');
        }
        name.extend(part.nfc());
    }
    Ok((*blake3::keyed_hash(&KEY, name.as_bytes()).as_bytes(), name))
}

pub fn sorted<T>(items: Vec<T>, path: impl Fn(&T) -> &Path) -> Result<Vec<T>> {
    let mut keyed: Vec<_> = items
        .into_iter()
        .map(|item| Ok((key(path(&item))?, item)))
        .collect::<Result<_>>()?;
    keyed.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    for pair in keyed.windows(2) {
        if pair[0].0 == pair[1].0 {
            bail!(
                "duplicate filename after Unicode normalization: {}",
                pair[0].0.1
            );
        }
    }
    Ok(keyed.into_iter().map(|(_, item)| item).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn raplace_key_changes_the_unkeyed_hash() -> Result<()> {
        let path = Path::new("example.toml");
        let hash = key(path)?.0;
        assert_ne!(hash, *blake3::hash(b"example.toml").as_bytes());
        assert_eq!(
            hash,
            *blake3::keyed_hash(
                &blake3::derive_key("zfogg/raplace deterministic file ordering v1", b"raplace"),
                b"example.toml"
            )
            .as_bytes()
        );
        Ok(())
    }

    #[test]
    fn pinned_template_job_order_is_independent_of_input_order() -> Result<()> {
        let paths = ["z.j2", "x.j2", "a.j2", "nested/a.j2"];
        let expected = [
            "template/nested/a.j2",
            "template/a.j2",
            "template/z.j2",
            "template/x.j2",
        ];
        for names in [
            paths.into_iter().collect::<Vec<_>>(),
            paths.into_iter().rev().collect(),
        ] {
            let paths: Vec<_> = names
                .into_iter()
                .map(|name| Path::new("template").join(name))
                .collect();
            let ordered = sorted(paths, PathBuf::as_path)?;
            let names: Vec<_> = ordered.iter().map(|path| key(path).unwrap().1).collect();
            assert_eq!(names, expected);
        }
        Ok(())
    }

    #[test]
    fn normalizes_unicode_and_path_separators() -> Result<()> {
        let composed = PathBuf::from("template").join("café.j2");
        let decomposed = PathBuf::from("template").join("cafe\u{301}.j2");
        assert_eq!(key(&composed)?, key(&decomposed)?);
        assert_eq!(key(&composed)?.1, "template/café.j2");
        assert!(sorted(vec![composed, decomposed], PathBuf::as_path).is_err());
        Ok(())
    }
}
