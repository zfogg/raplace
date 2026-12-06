use minijinja::{Environment, Error, ErrorKind, value::ViaDeserialize};
use std::{collections::BTreeMap, sync::Arc};

type Map = ViaDeserialize<BTreeMap<String, String>>;

fn convert(text: &str, rules: Map, reverse: bool) -> Result<String, Error> {
    let mut replacements = BTreeMap::new();
    for (key, value) in rules.0 {
        let (from, to) = if reverse { (value, key) } else { (key, value) };
        if from.is_empty() || replacements.insert(from, to).is_some() {
            return Err(Error::new(
                ErrorKind::InvalidOperation,
                "replacement rules must have nonempty, unique inputs",
            ));
        }
    }
    let mut ordered: Vec<_> = replacements.into_iter().collect();
    ordered.sort_unstable_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    let mut rest = text;
    let mut output = String::with_capacity(text.len());
    while !rest.is_empty() {
        if let Some((from, to)) = ordered.iter().find(|(from, _)| rest.starts_with(from)) {
            output.push_str(to);
            rest = &rest[from.len()..];
        } else {
            let character = rest.chars().next().unwrap();
            output.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    Ok(output)
}

pub fn register(engine: &mut Environment<'_>) {
    let escape = |text: Arc<str>, map| convert(&text, map, false);
    let unescape = |text: Arc<str>, map| convert(&text, map, true);
    engine.add_function("escape", escape);
    engine.add_function("unescape", unescape);
    engine.add_filter("escape", escape);
    engine.add_filter("unescape", unescape);
}

#[cfg(test)]
mod test;
