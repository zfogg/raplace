use super::*;
use crate::render::environment;
use minijinja::context;
use std::{
    fs,
    io::Write,
    process::{Command, Output, Stdio},
};

fn rules(pairs: &[(&str, &str)]) -> Map {
    ViaDeserialize(
        pairs
            .iter()
            .map(|(from, to)| (from.to_string(), to.to_string()))
            .collect(),
    )
}

fn roundtrip(text: &str, expected: &str, replacements: &[(&str, &str)]) {
    let escaped = convert(text, rules(replacements), false).unwrap();
    assert_eq!(escaped, expected);
    assert_eq!(convert(&escaped, rules(replacements), true).unwrap(), text);
}

#[test]
fn selected_characters_and_unicode() {
    for (text, expected) in [
        ("", ""),
        ("plain é", "plain é"),
        ("♥ & 你好", "<heart> & <hello>"),
        ("♥♥", "<heart><heart>"),
        ("🙂<plain>", "🙂<plain>"),
    ] {
        roundtrip(text, expected, &[("♥", "<heart>"), ("你好", "<hello>")]);
    }
}

#[test]
fn longest_match_and_no_reprocessing() {
    roundtrip(
        "xxxy",
        "<pair>y<leaf>",
        &[("xx", "<pair>"), ("x", "y"), ("y", "<leaf>")],
    );
    roundtrip("abcab", "12x", &[("abc", "12"), ("ab", "x"), ("a", "1")]);
    assert_eq!(
        convert("12 z1", rules(&[("abc", "12"), ("a", "1")]), true).unwrap(),
        "abc za"
    );
}

#[test]
fn invalid_and_ambiguous_maps() {
    for pairs in [&[("a", ""), ("b", "x")][..], &[("a", "x"), ("b", "x")]] {
        assert!(convert("x", rules(pairs), true).is_err());
    }
    assert!(convert("text", rules(&[("", "x")]), false).is_err());
    assert_eq!(convert("abc", rules(&[("b", "")]), false).unwrap(), "ac");
    let engine = environment(crate::encoding::Encoding::Utf8);
    assert!(
        engine
            .render_str(r#"{{ escape("abc", {"a": 12}) }}"#, context!())
            .is_err()
    );
    assert!(
        engine
            .render_str(r#"{{ "abc"|unescape("x") }}"#, context!())
            .is_err()
    );
}

#[test]
fn template_function_filter_and_null_bytes() {
    let engine = environment(crate::encoding::Encoding::Utf8);
    let values = context!(text => "a\0b\nc\td\re\\f", map => rules(&[
        ("\0", r"\0"), ("\n", r"\n"), ("\t", r"\t"), ("\r", r"\r"), ("\\", r"\\"),
    ]).0);
    let encoded = engine
        .render_str("{{ escape(text, map) }}", &values)
        .unwrap();
    assert_eq!(encoded, r"a\0b\nc\td\re\\f");
    assert_eq!(
        engine
            .render_str("{{ text|escape(map) }}", &values)
            .unwrap(),
        encoded
    );
    for template in [
        "{{ unescape(escape(text, map), map) }}",
        "{{ text|escape(map)|unescape(map) }}",
    ] {
        assert_eq!(
            engine.render_str(template, &values).unwrap(),
            "a\0b\nc\td\re\\f"
        );
    }
}

#[test]
fn long_multiline_certificate_and_unknown_sequences() {
    let certificate = format!(
        "-----BEGIN CERTIFICATE-----\r\n{}\r\n-----END CERTIFICATE-----\n",
        "e\u{0301}/+0123==\r\n".repeat(8192)
    );
    let pairs = [("\\", r"\\"), ("\r", r"\r"), ("\n", r"\n")];
    let encoded = convert(&certificate, rules(&pairs), false).unwrap();
    assert!(encoded.starts_with(r"-----BEGIN CERTIFICATE-----\r\n"));
    assert!(encoded.ends_with(r"-----END CERTIFICATE-----\n"));
    assert_eq!(encoded.matches(r"\n").count(), 8195);
    assert_eq!(convert(&encoded, rules(&pairs), true).unwrap(), certificate);
    assert_eq!(convert(r"abc\q\", rules(&pairs), true).unwrap(), r"abc\q\");
}

fn require_tool(program: &str) -> bool {
    match Command::new(program).arg("--version").output() {
        Ok(output) if output.status.success() => true,
        result => {
            assert!(
                std::env::var_os("RAPLACE_REQUIRE_TOOLS").is_none(),
                "{program} unavailable: {result:?}"
            );
            eprintln!("skipping external check for {program}");
            false
        }
    }
}

fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "status: {}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn shell(program: &str, args: &[&str], script: &str) -> Vec<u8> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    success(child.wait_with_output().unwrap())
}

const ARGV: &[&str] = &[
    "",
    " leading and trailing ",
    "quote's \"here\"",
    "C:\\path\\",
    "a\r\nb\tc",
    "$HOME $(printf unwanted)",
    "* ? [abc] ! # | ; & < >",
    "-42",
    "--other=still data",
    "--",
    "☃ ⣿ e\u{0301}",
];

fn shell_case(program: &str, args: &[&str], pairs: &[(&str, &str)], sample: &str) {
    assert_eq!(convert("a'b", rules(pairs), false).unwrap(), sample);
    let mut script = String::new();
    let mut expected = Vec::new();
    for text in ARGV {
        let escaped = convert(text, rules(pairs), false).unwrap();
        assert_eq!(convert(&escaped, rules(pairs), true).unwrap(), *text);
        script.push_str(&format!("printf '%s\\000' '{escaped}'\n"));
        expected.extend_from_slice(text.as_bytes());
        expected.push(0);
    }
    if require_tool(program) {
        assert_eq!(shell(program, args, &script), expected);
    }
}

#[test]
fn bash_shell_arguments() {
    shell_case(
        "bash",
        &["--noprofile", "--norc", "-s"],
        &[("'", r"'\''")],
        r"a'\''b",
    );
}

#[test]
#[cfg(unix)]
fn zsh_shell_arguments() {
    shell_case("zsh", &["-f", "-s"], &[("'", r"'\''")], r"a'\''b");
}

#[test]
fn fish_shell_arguments() {
    shell_case(
        "fish",
        &["--no-config"],
        &[("'", r"\'"), ("\\", r"\\")],
        r"a\'b",
    );
}

#[test]
#[cfg(target_os = "linux")]
fn cli_command_flag_with_getopt() {
    const SOURCE: &str = include_str!("getopt.c");
    if !(require_tool("cc") && require_tool("bash")) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("getopt.c"), SOURCE).unwrap();
    success(
        Command::new("cc")
            .current_dir(dir.path())
            .args(["-Wall", "-Wextra", "-Werror", "getopt.c", "-o", "flag"])
            .output()
            .unwrap(),
    );
    let executable = dir.path().join("flag");
    let pairs = [("'", r"'\''")];
    let executable = convert(executable.to_str().unwrap(), rules(&pairs), false).unwrap();
    for text in ARGV {
        let escaped = convert(text, rules(&pairs), false).unwrap();
        assert_eq!(convert(&escaped, rules(&pairs), true).unwrap(), *text);
        for flag in [
            format!("--flag '{escaped}'"),
            format!("--flag='{escaped}'"),
            format!("-f '{escaped}'"),
        ] {
            let script = format!("'{executable}' {flag} -- '--literal'\n");
            let actual = shell("bash", &["--noprofile", "--norc", "-s"], &script);
            assert_eq!(actual, [text.as_bytes(), b"\0--literal\0"].concat());
        }
    }
}

fn editor(program: &str, dir: &std::path::Path, script: &str) {
    fs::write(dir.join("input.vim"), format!("{script}\nqa!\n")).unwrap();
    let mut command = Command::new(program);
    if program == "nvim" {
        command.args(["--headless", "-u", "NONE"]);
    } else {
        command.args(["-Nu", "NONE", "-es"]);
    }
    success(
        command
            .current_dir(dir)
            .args(["-i", "NONE", "-n", "-S", "input.vim"])
            .output()
            .unwrap(),
    );
}

const VIM_STRING: &[(&str, &str)] = &[
    ("\\", r"\\"),
    ("\"", r#"\""#),
    ("\n", r"\n"),
    ("\r", r"\r"),
    ("\t", r"\t"),
];

fn editor_arguments(program: &str) {
    if !require_tool(program) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut script = String::new();
    for (index, text) in ARGV.iter().enumerate() {
        let escaped = convert(text, rules(VIM_STRING), false).unwrap();
        assert_eq!(convert(&escaped, rules(VIM_STRING), true).unwrap(), *text);
        script.push_str(&format!(
            "call writefile(split(\"{escaped}\", \"\\n\", 1), 'arg-{index}', 'b')\n"
        ));
    }
    editor(program, dir.path(), &script);
    for (index, text) in ARGV.iter().enumerate() {
        assert_eq!(
            fs::read(dir.path().join(format!("arg-{index}"))).unwrap(),
            text.as_bytes()
        );
    }
}

#[test]
fn vim_command_line_input() {
    editor_arguments("vim");
}

#[test]
fn neovim_command_line_input() {
    editor_arguments("nvim");
}

#[test]
#[cfg(unix)]
fn editor_open_write_and_literal_search() {
    let pairs = [
        (" ", r"\ "),
        ("#", r"\#"),
        ("%", r"\%"),
        ("|", r"\|"),
        ("[", r"\["),
    ];
    let name = "a #1%[x]| notes.txt";
    let escaped = convert(name, rules(&pairs), false).unwrap();
    roundtrip(name, r"a\ \#1\%\[x]\|\ notes.txt", &pairs);
    let search = "foo/a[b].*";
    let pattern = convert(search, rules(&[("/", r"\/")]), false).unwrap();
    roundtrip(search, r"foo\/a[b].*", &[("/", r"\/")]);
    for program in ["vim", "nvim"] {
        if !require_tool(program) {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(name), "zero\nfoo/a[b].*\nfoo/axxx\n").unwrap();
        editor(
            program,
            dir.path(),
            &format!(
                "edit {escaped}\nnormal! gg0\n/\\V{pattern}\ncall setline(line('.'), 'found')\nwrite"
            ),
        );
        assert_eq!(
            fs::read_to_string(dir.path().join(name)).unwrap(),
            "zero\nfound\nfoo/axxx\n"
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
fn ascii_chat_value_forms_through_real_libflags() {
    let Some(source) = std::env::var_os("RAPLACE_LIBFLAGS_SOURCE") else {
        eprintln!("set RAPLACE_LIBFLAGS_SOURCE to run the libflags parser fixture");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("CMakeLists.txt"),
        r#"
cmake_minimum_required(VERSION 3.24)
project(raplace_libflags_fixture LANGUAGES C CXX)
add_subdirectory("$ENV{RAPLACE_LIBFLAGS_SOURCE}" libflags EXCLUDE_FROM_ALL)
add_executable(flag input.c)
target_link_libraries(flag PRIVATE libflags)
"#,
    )
    .unwrap();
    fs::write(dir.path().join("input.c"), include_str!("libflags.c")).unwrap();
    success(
        Command::new("cmake")
            .current_dir(dir.path())
            .env("RAPLACE_LIBFLAGS_SOURCE", source)
            .args([
                "-S",
                ".",
                "-B",
                "build",
                "-G",
                "Ninja",
                "-DCMAKE_BUILD_TYPE=Release",
            ])
            .output()
            .unwrap(),
    );
    success(
        Command::new("cmake")
            .current_dir(dir.path())
            .args(["--build", "build", "--target", "flag"])
            .output()
            .unwrap(),
    );
    let executable = dir.path().join("build/flag");
    let pairs = [("'", r"'\''")];
    let quote = |text: &str| {
        let escaped = convert(text, rules(&pairs), false).unwrap();
        assert_eq!(convert(&escaped, rules(&pairs), true).unwrap(), text);
        format!("'{escaped}'")
    };
    let executable = quote(executable.to_str().unwrap());
    let url = "https://example.test/a?query=a%20b&other=x'y=$value#☃";
    for (idx, palette) in [
        "standard", "blocks", "digital", "minimal", "cool", "custom", "braille",
    ]
    .into_iter()
    .enumerate()
    {
        let chars = ARGV[idx];
        let arguments = format!(
            "-P={} -C {} --url={} --speakers-index -1 --port=27224 --volume 0.375 --zalgo --flip-x=false -- {}",
            quote(palette),
            quote(chars),
            quote(url),
            quote("--literal")
        );
        let output = shell(
            "bash",
            &["--noprofile", "--norc", "-s"],
            &format!("{executable} {arguments}\n"),
        );
        let line = format!("{idx},-1,7,27224,0,1,0.375\n");
        assert_eq!(
            output,
            [
                chars.as_bytes(),
                b"\0",
                url.as_bytes(),
                b"\0",
                line.as_bytes(),
                b"--literal\0"
            ]
            .concat()
        );
    }
    for (argument, digit) in [
        ("--zalgo=10", 10),
        ("--zalgo 1", 1),
        ("--zalgo '4'", 4),
        ("--zalgo", 7),
    ] {
        let output = shell(
            "bash",
            &["--noprofile", "--norc", "-s"],
            &format!("{executable} --palette-chars='--' {argument} --flip-x\n"),
        );
        assert_eq!(
            output,
            [
                b"--\0\0".as_slice(),
                format!("0,0,{digit},0,1,0,0.000\n").as_bytes()
            ]
            .concat()
        );
    }
    for assignment in [
        format!("--palette={}", quote("cool shades")),
        format!("--zalgo={}", quote("11")),
        format!("--zalgo={}", quote("1 0")),
        format!("--port={}", quote("27224/tcp")),
        format!("--speakers-index={}", quote("one")),
        format!("--volume={}", quote("half")),
        format!("--flip-x={}", quote("maybe")),
        "--palette-chars --".to_owned(),
    ] {
        shell(
            "bash",
            &["--noprofile", "--norc", "-s"],
            &format!("{executable} {assignment}\ntest $? -eq 2\n"),
        );
    }
}

#[test]
fn editor_command_line_option_and_ex_output() {
    let cases = [
        "",
        "single' double\" slash\\",
        "line\nbreak\t☃",
        "$HOME | '\"",
    ];
    for program in ["vim", "nvim"] {
        if !require_tool(program) {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        for (index, text) in cases.into_iter().enumerate() {
            let escaped = convert(text, rules(VIM_STRING), false).unwrap();
            assert_eq!(convert(&escaped, rules(VIM_STRING), true).unwrap(), text);
            let ex =
                format!("call writefile(split(\"{escaped}\", \"\\n\", 1), 'out-{index}', 'b')");
            let mut command = Command::new(program);
            if program == "nvim" {
                command.args(["--headless", "-u", "NONE"]);
            } else {
                command.args(["-Nu", "NONE", "-es"]);
            }
            success(
                command
                    .current_dir(dir.path())
                    .args(["-n", "-i", "NONE", "-c", &ex, "-c", "qa!"])
                    .output()
                    .unwrap(),
            );
            assert_eq!(
                fs::read(dir.path().join(format!("out-{index}"))).unwrap(),
                text.as_bytes()
            );
        }
    }
}
