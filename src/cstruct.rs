use crate::encoding::Encoding;
use minijinja::{
    Environment, Error, ErrorKind, Value,
    value::{Kwargs, ValueKind, ViaDeserialize},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

#[derive(Default)]
struct Buffers {
    capacities: BTreeMap<String, usize>,
    nonstrings: BTreeSet<String>,
    guard_nonstring: bool,
}

impl Buffers {
    fn parse(value: &Value, args: Kwargs) -> Result<Self, Error> {
        let capacities: Option<ViaDeserialize<BTreeMap<String, usize>>> = args.get("buffers")?;
        let nonstrings: Option<ViaDeserialize<BTreeSet<String>>> = args.get("nonstring")?;
        let guard_nonstring: Option<bool> = args.get("guard_nonstring")?;
        args.assert_all_used()?;
        let capacities = capacities.map_or_else(BTreeMap::new, |value| value.0);
        let nonstrings = nonstrings.map_or_else(BTreeSet::new, |value| value.0);
        let guard_nonstring = guard_nonstring.unwrap_or(false);
        if guard_nonstring && nonstrings.is_empty() {
            return Err(invalid(
                "guard_nonstring requires at least one nonstring member",
            ));
        }
        for key in &nonstrings {
            if !capacities.contains_key(key) {
                return Err(invalid(format!(
                    "nonstring member {key:?} needs a capacity in buffers"
                )));
            }
        }
        for (key, capacity) in &capacities {
            if *capacity == 0 {
                return Err(invalid(format!(
                    "C buffer {key:?} needs a positive capacity"
                )));
            }
            if value.kind() != ValueKind::Map || value.get_attr(key)?.is_undefined() {
                return Err(invalid(format!(
                    "C buffer {key:?} is missing from the initializer"
                )));
            }
        }
        Ok(Self {
            capacities,
            nonstrings,
            guard_nonstring,
        })
    }

    fn write(
        &self,
        output: &mut String,
        key: &str,
        value: &Value,
        encoding: Encoding,
    ) -> Result<bool, Error> {
        let Some(&capacity) = self.capacities.get(key) else {
            return Ok(false);
        };
        let nonstring = self.nonstrings.contains(key);
        let kind = if nonstring {
            "nonstring buffer"
        } else {
            "C string buffer"
        };
        let bytes = string_bytes(value, encoding).map_err(|error| {
            invalid(format!(
                "{kind} {key:?}: {}",
                error.detail().unwrap_or("expected a string or bytes")
            ))
        })?;
        let required = bytes.len() + usize::from(!nonstring);
        if required > capacity {
            let nul = if nonstring {
                ""
            } else {
                " including the terminating NUL"
            };
            return Err(invalid(format!(
                "{kind} {key:?} needs {required} bytes{nul}, capacity is {capacity}"
            )));
        }
        if !nonstring {
            if bytes.contains(&0) {
                return Err(invalid(format!(
                    "C string buffer {key:?} contains an embedded NUL"
                )));
            }
            quoted(output, &bytes);
        } else if self.guard_nonstring {
            output.push_str("{ .bytes = { ");
            if bytes.is_empty() {
                output.push('0');
            }
            for (index, byte) in bytes.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                write!(output, "0x{byte:02X}").unwrap();
            }
            output.push_str(" } }");
        } else if bytes.is_empty() {
            output.push_str("{0}");
        } else {
            output.push_str("{ ");
            for (index, byte) in bytes.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                write!(output, "'\\{byte:03o}'").unwrap();
            }
            output.push_str(" }");
        }
        Ok(true)
    }
}

pub fn register(engine: &mut Environment<'_>, encoding: Encoding) {
    engine.add_filter("tocstruct", move |value: Value, args: Kwargs| {
        let buffers = Buffers::parse(&value, args)?;
        let mut output = String::new();
        initializer(&mut output, value, encoding, Some(&buffers))?;
        Ok::<_, Error>(output)
    });
}

fn invalid(message: impl Into<std::borrow::Cow<'static, str>>) -> Error {
    Error::new(ErrorKind::InvalidOperation, message)
}

fn initializer(
    output: &mut String,
    value: Value,
    encoding: Encoding,
    buffers: Option<&Buffers>,
) -> Result<(), Error> {
    match value.kind() {
        ValueKind::Map | ValueKind::Seq => {
            let map = value.kind() == ValueKind::Map;
            let mut items = value.try_iter()?.peekable();
            if items.peek().is_none() {
                output.push_str("{0}");
                return Ok(());
            }
            output.push_str("{ ");
            for (index, item) in items.enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                let field = if map {
                    let name = item
                        .as_str()
                        .ok_or_else(|| invalid("C struct member names must be strings"))?;
                    if !identifier(name) {
                        return Err(invalid(format!("invalid C struct member name {name:?}")));
                    }
                    write!(output, ".{name} = ").unwrap();
                    let member = value.get_item(&item)?;
                    if let Some(buffers) = buffers
                        && buffers.write(output, name, &member, encoding)?
                    {
                        continue;
                    }
                    member
                } else {
                    item
                };
                initializer(output, field, encoding, None)?;
            }
            output.push_str(" }");
        }
        ValueKind::String | ValueKind::Bytes => quoted(output, &string_bytes(&value, encoding)?),
        ValueKind::Bool => output.push(if value.is_true() { '1' } else { '0' }),
        ValueKind::None => output.push('0'),
        ValueKind::Number => number(output, value)?,
        kind => return Err(invalid(format!("cannot make a C initializer from {kind}"))),
    }
    Ok(())
}

fn string_bytes(value: &Value, encoding: Encoding) -> Result<Cow<'_, [u8]>, Error> {
    match value.kind() {
        ValueKind::String if encoding == Encoding::Binary => Ok(Cow::Owned(
            encoding
                .output(value.as_str().unwrap().to_owned())
                .map_err(|error| invalid(error.to_string()))?,
        )),
        ValueKind::String | ValueKind::Bytes => Ok(Cow::Borrowed(value.as_bytes().unwrap())),
        _ => Err(invalid("C character buffers require a string or bytes")),
    }
}

fn number(output: &mut String, value: Value) -> Result<(), Error> {
    if !value.is_integer() {
        let float = f64::try_from(value)?;
        if !float.is_finite() {
            return Err(invalid(
                "C initializers require finite floating-point values",
            ));
        }
        write!(output, "{float:e}").unwrap();
    } else if let Some(integer) = value.as_i64() {
        if integer == i64::MIN {
            output.push_str("(-9223372036854775807LL - 1LL)");
        } else {
            write!(output, "{integer}").unwrap();
        }
    } else if let Ok(integer) = u64::try_from(value) {
        write!(output, "{integer}ULL").unwrap();
    } else {
        return Err(invalid(
            "C initializer integer is outside the signed and unsigned 64-bit ranges",
        ));
    }
    Ok(())
}

fn quoted(output: &mut String, bytes: &[u8]) {
    output.push('"');
    for &byte in bytes {
        match byte {
            b'"' => output.push_str(r#"\""#),
            b'\\' => output.push_str(r"\\"),
            b'?' => output.push_str(r"\?"),
            b'\n' => output.push_str(r"\n"),
            b'\r' => output.push_str(r"\r"),
            b'\t' => output.push_str(r"\t"),
            0x20..=0x7e => output.push(char::from(byte)),
            _ => write!(output, "\\{byte:03o}").unwrap(),
        }
    }
    output.push('"');
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
        && !matches!(
            name,
            "alignas"
                | "alignof"
                | "auto"
                | "bool"
                | "break"
                | "case"
                | "char"
                | "const"
                | "constexpr"
                | "continue"
                | "default"
                | "do"
                | "double"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "float"
                | "for"
                | "goto"
                | "if"
                | "inline"
                | "int"
                | "long"
                | "nullptr"
                | "register"
                | "restrict"
                | "return"
                | "short"
                | "signed"
                | "sizeof"
                | "static"
                | "static_assert"
                | "struct"
                | "switch"
                | "thread_local"
                | "true"
                | "typedef"
                | "typeof"
                | "typeof_unqual"
                | "union"
                | "unsigned"
                | "void"
                | "volatile"
                | "while"
                | "_Alignas"
                | "_Alignof"
                | "_Atomic"
                | "_BitInt"
                | "_Bool"
                | "_Complex"
                | "_Decimal32"
                | "_Decimal64"
                | "_Decimal128"
                | "_Generic"
                | "_Imaginary"
                | "_Noreturn"
                | "_Static_assert"
                | "_Thread_local"
        )
}

#[cfg(test)]
mod test;
