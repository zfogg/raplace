use crate::{encoding::Encoding, render::environment};
use minijinja::{Value, context};
use serde_json::json;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn render(source: &str, data: Value) -> Result<String, minijinja::Error> {
    environment(Encoding::Utf8).render_str(source, context! { data => data })
}

#[test]
fn emits_nested_structs_arrays_and_zero_initializers() {
    let value = Value::from_serialize(json!({
        "active": true,
        "entries": [{"name": "one"}, {"name": "two"}],
        "limits": [4, 8],
        "missing": null,
        "unused": []
    }));
    assert_eq!(
        render("{{ data | tocstruct }}", value).unwrap(),
        "{ .active = 1, .entries = { { .name = \"one\" }, { .name = \"two\" } }, .limits = { 4, 8 }, .missing = 0, .unused = {0} }"
    );
    assert_eq!(
        render("{{ {} | tocstruct }}", Value::UNDEFINED).unwrap(),
        "{0}"
    );
    assert_eq!(
        render("{{ false | tocstruct }}", Value::UNDEFINED).unwrap(),
        "0"
    );
}

#[test]
fn escapes_c_strings_without_consuming_adjacent_digits() {
    let text = "\0".to_owned() + "7\"\\?\n\t\r café";
    assert_eq!(
        render("{{ data | tocstruct }}", Value::from(text)).unwrap(),
        r#""\0007\"\\\?\n\t\r caf\303\251""#
    );
    let encoding = Encoding::Binary;
    let bytes = encoding.source(b"\xff\0").unwrap().into_owned();
    let output = environment(encoding)
        .render_str("{{ data | tocstruct }}", context! { data => bytes })
        .unwrap();
    assert_eq!(output, r#""\377\000""#);
}

#[test]
fn rejects_invalid_members_undefined_and_unrepresentable_numbers() {
    for key in [
        "",
        "123field",
        "bad-name",
        "int",
        "café",
        "x = 1, .injected",
    ] {
        let value = Value::from_iter([(key, 1)]);
        let error = render("{{ data | tocstruct }}", value).unwrap_err();
        assert!(
            error.to_string().contains("invalid C struct member name"),
            "{error}"
        );
    }
    for (value, message) in [
        (Value::from_iter([(7, 1)]), "member names must be strings"),
        (Value::UNDEFINED, "undefined"),
        (Value::from(f64::INFINITY), "finite floating-point"),
        (Value::from(f64::NAN), "finite floating-point"),
        (Value::from(u128::MAX), "64-bit ranges"),
    ] {
        let error = render("{{ data | tocstruct }}", value).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}

fn compiler() -> Option<&'static str> {
    let programs = if cfg!(windows) {
        ["gcc", "clang"]
    } else {
        ["cc", "clang"]
    };
    let compiler = programs.into_iter().find(|program| {
        Command::new(program)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    });
    assert!(
        compiler.is_some() || std::env::var_os("RAPLACE_REQUIRE_TOOLS").is_none(),
        "a C compiler is required"
    );
    compiler
}

fn compile(compiler: &str, dir: &Path, source: &str, warnings_as_errors: bool) -> Output {
    fs::write(dir.join("test.c"), source).unwrap();
    Command::new(compiler)
        .current_dir(dir)
        .args([
            "-std=c99",
            "-pedantic-errors",
            "-Wall",
            "-Wextra",
            "-Wwrite-strings",
            if warnings_as_errors {
                "-Werror"
            } else {
                "-Wno-error"
            },
            "test.c",
            "-o",
            "test.exe",
        ])
        .output()
        .unwrap()
}

#[test]
fn compiles_and_runs_with_pointer_array_and_heap_storage() {
    let Some(compiler) = compiler() else { return };
    let dir = tempfile::tempdir().unwrap();
    let data = Value::from_serialize(json!({
        "embedded": "\0".to_owned() + "7 café??/\\\"",
        "label": "hello",
        "max": u64::MAX,
        "min": i64::MIN,
        "nested": [{"count": 5}, {"count": 7}],
        "ptr": "hello",
        "ratio": 1.25,
        "sentinel": null
    }));
    let source = render(r#"
#include <assert.h>
#include <stdlib.h>
#include <string.h>

struct item { int count; };
struct config {
    char embedded[32];
    char label[6];
    unsigned long long max;
    long long min;
    struct item nested[2];
    const char *ptr;
    double ratio;
    void *sentinel;
};

static struct config generated = {{ data | tocstruct }};

int main(void) {
    const unsigned char expected[] = {0, '7', ' ', 'c', 'a', 'f', 0xc3, 0xa9, '?', '?', '/', '\\', '"', 0};
    assert(memcmp(generated.embedded, expected, sizeof expected) == 0);
    assert(generated.label[5] == '\0');
    assert(generated.sentinel == NULL);
    assert(generated.nested[1].count == 7);
    assert(generated.max == 18446744073709551615ULL);
    assert(generated.min == (-9223372036854775807LL - 1LL));
    assert(generated.ratio == 1.25);
    generated.label[0] = 'H';
    assert(strcmp(generated.label, "Hello") == 0);
    assert(strcmp(generated.ptr, "hello") == 0);

    size_t size = strlen(generated.ptr) + 1;
    struct runtime { char *name; } runtime = { .name = malloc(size) };
    assert(runtime.name != NULL);
    memcpy(runtime.name, generated.ptr, size);
    runtime.name[0] = 'H';
    assert(strcmp(runtime.name, "Hello") == 0);
    assert(strcmp(generated.ptr, "hello") == 0);
    free(runtime.name);

    struct config copy;
    copy = (struct config){{ data | tocstruct }};
    assert(copy.label[0] == 'h');
    return 0;
}
"#, data).unwrap();
    let compiled = compile(compiler, dir.path(), &source, true);
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run = Command::new(dir.path().join("test.exe")).output().unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn compiler_rejects_an_overlong_fixed_array_initializer() {
    let Some(compiler) = compiler() else { return };
    let dir = tempfile::tempdir().unwrap();
    let source = render(
        "struct config { char name[3]; };\nstatic struct config value = {{ {'name': 'four'} | tocstruct }};\nint main(void) { return value.name[0]; }\n",
        Value::UNDEFINED,
    ).unwrap();
    assert!(
        !compile(compiler, dir.path(), &source, true)
            .status
            .success()
    );
}

#[test]
fn exact_fit_array_has_no_terminator() {
    let Some(compiler) = compiler() else { return };
    let dir = tempfile::tempdir().unwrap();
    let source = render(
        r#"
#include <string.h>
struct config { char name[2]; };
static struct config value = {{ {'name': 'hi'} | tocstruct }};
int main(void) { return memchr(value.name, '\0', sizeof value.name) != NULL; }
"#,
        Value::UNDEFINED,
    )
    .unwrap();
    // C permits this initializer. Compilers can still warn that the NUL is dropped.
    let compiled = compile(compiler, dir.path(), &source, false);
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert!(
        Command::new(dir.path().join("test.exe"))
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn validates_c_string_capacities_and_intentional_byte_arrays() {
    let data = Value::from_serialize(json!({"label": "é", "tag": "raw"}));
    let template = "{{ data | tocstruct(buffers={'label': 3, 'tag': 3}, nonstring=['tag']) }}";
    let initializer = render(template, data.clone()).unwrap();
    assert_eq!(
        initializer,
        r#"{ .label = "\303\251", .tag = { '\162', '\141', '\167' } }"#
    );
    for (template, message) in [
        (
            "{{ data | tocstruct(buffers={'label': 2}) }}",
            "including the terminating NUL",
        ),
        (
            "{{ data | tocstruct(buffers={'tag': 2}, nonstring=['tag']) }}",
            "capacity is 2",
        ),
        (
            "{{ data | tocstruct(nonstring=['tag']) }}",
            "needs a capacity",
        ),
        (
            "{{ data | tocstruct(buffers={'absent': 5}) }}",
            "missing from the initializer",
        ),
        (
            "{{ data | tocstruct(buffers={'tag': 0}) }}",
            "needs a positive capacity",
        ),
        (
            "{{ {'tag': '\\u0000'} | tocstruct(buffers={'tag': 2}) }}",
            "embedded NUL",
        ),
    ] {
        let error = render(template, data.clone()).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
    let Some(compiler) = compiler() else { return };
    let dir = tempfile::tempdir().unwrap();
    let source = format!(
        r#"
#include <string.h>
struct settings {{ char label[3]; char tag[3]; }};
static const struct settings value = {initializer};
int main(void) {{
    return value.label[2] != 0 || memcmp(value.tag, "raw", sizeof value.tag) != 0;
}}
"#
    );
    let compiled = compile(compiler, dir.path(), &source, true);
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert!(
        Command::new(dir.path().join("test.exe"))
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn guarded_nonstring_rejects_string_calls_and_compiles_byte_operations() {
    let template =
        "{{ data | tocstruct(buffers={'tag': 3}, nonstring=['tag'], guard_nonstring=true) }}";
    let initializer = render(template, Value::from_serialize(json!({"tag": "rå"}))).unwrap();
    assert_eq!(initializer, "{ .tag = { .bytes = { 0x72, 0xC3, 0xA5 } } }");
    let overflow = render(template, Value::from_serialize(json!({"tag": "long"}))).unwrap_err();
    assert!(
        overflow
            .to_string()
            .contains("nonstring buffer \"tag\" needs 4 bytes, capacity is 3")
    );
    let unmarked = render(
        "{{ data | tocstruct(guard_nonstring=true) }}",
        Value::from_serialize(json!({"tag": "raw"})),
    )
    .unwrap_err();
    assert!(
        unmarked
            .to_string()
            .contains("guard_nonstring requires at least one nonstring member")
    );

    let Some(compiler) = compiler() else { return };
    let dir = tempfile::tempdir().unwrap();
    let declarations = format!(
        r#"
#include <stdio.h>
#include <string.h>
struct settings {{ struct {{ unsigned char bytes[3]; }} tag; }};
static const struct settings option = {initializer};
"#
    );
    let valid = format!(
        r#"{declarations}
int main(void) {{
    const unsigned char expected[] = {{0x72, 0xC3, 0xA5}};
    return memcmp(option.tag.bytes, expected, sizeof expected) != 0;
}}
"#
    );
    let compiled = compile(compiler, dir.path(), &valid, true);
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert!(
        Command::new(dir.path().join("test.exe"))
            .status()
            .unwrap()
            .success()
    );

    for (call, function) in [
        ("(int)strlen(option.tag)", "strlen"),
        ("printf(\"%s\", option.tag)", "printf"),
        ("(int)strlen(option.tag.bytes)", "strlen"),
    ] {
        let invalid = format!("{declarations}\nint main(void) {{ return {call}; }}\n");
        let compiled = compile(compiler, dir.path(), &invalid, true);
        let diagnostic = String::from_utf8_lossy(&compiled.stderr);
        assert!(!compiled.status.success(), "{call} unexpectedly compiled");
        assert!(diagnostic.contains(function), "{diagnostic}");
    }
}
