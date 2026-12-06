use crate::encoding::Encoding;
use minijinja::{Environment, Error, ErrorKind, Value, value::ValueKind};
use std::fmt::Write;

pub fn register(engine: &mut Environment<'_>, encoding: Encoding) {
    engine.add_filter("tocstruct", move |value: Value| {
        let mut output = String::new();
        initializer(&mut output, value, encoding)?;
        Ok::<_, Error>(output)
    });
}

fn invalid(message: impl Into<std::borrow::Cow<'static, str>>) -> Error {
    Error::new(ErrorKind::InvalidOperation, message)
}

fn initializer(output: &mut String, value: Value, encoding: Encoding) -> Result<(), Error> {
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
                    value.get_item(&item)?
                } else {
                    item
                };
                initializer(output, field, encoding)?;
            }
            output.push_str(" }");
        }
        ValueKind::String => {
            let text = value.as_str().unwrap();
            if encoding == Encoding::Binary {
                let bytes = encoding
                    .output(text.to_owned())
                    .map_err(|error| invalid(error.to_string()))?;
                quoted(output, &bytes);
            } else {
                quoted(output, text.as_bytes());
            }
        }
        ValueKind::Bytes => quoted(output, value.as_bytes().unwrap()),
        ValueKind::Bool => output.push(if value.is_true() { '1' } else { '0' }),
        ValueKind::None => output.push('0'),
        ValueKind::Number => number(output, value)?,
        kind => return Err(invalid(format!("cannot make a C initializer from {kind}"))),
    }
    Ok(())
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
