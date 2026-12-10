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
    if !require_tool("getopt") || !require_tool("bash") {
        return;
    }
    let pairs = [("'", r"'\''")];
    for text in ARGV {
        let escaped = convert(text, rules(&pairs), false).unwrap();
        assert_eq!(convert(&escaped, rules(&pairs), true).unwrap(), *text);
        for flag in [
            format!("--flag '{escaped}'"),
            format!("--flag='{escaped}'"),
            format!("-f '{escaped}'"),
        ] {
            let script = format!(
                "set -e\nparsed=$(getopt -o f: -l flag: -- {flag} -- '--literal')\neval \"set -- $parsed\"\ncase \"$1\" in --flag|-f) ;; *) exit 1 ;; esac\n[ \"$3\" = -- ]\n[ \"$#\" = 4 ]\nprintf '%s\\0' \"$2\" \"$4\"\n"
            );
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
fn generic_cli_option_values_and_argument_boundary() {
    use clap::Parser;

    #[derive(Parser)]
    struct Options {
        #[arg(short, long, allow_hyphen_values = true)]
        flag: String,
        #[arg(short, long)]
        port: u16,
        tail: String,
    }

    let pairs = [("'", r"'\''"), ("\n", r"\n"), ("\t", r"\t"), ("\\", r"\\")];
    for value in ARGV {
        let encoded = convert(value, rules(&pairs), false).unwrap();
        let decoded = convert(&encoded, rules(&pairs), true).unwrap();
        let parsed = Options::try_parse_from([
            "example",
            "--flag",
            &decoded,
            "-p",
            "27224",
            "--",
            "--literal",
        ])
        .unwrap();
        assert_eq!(parsed.flag, *value);
        assert_eq!(parsed.port, 27224);
        assert_eq!(parsed.tail, "--literal");
        let inline = format!("--flag={decoded}");
        let parsed =
            Options::try_parse_from(["example", &inline, "--port=65535", "--", "--literal"])
                .unwrap();
        assert_eq!(parsed.flag, *value);
        assert_eq!(parsed.port, 65535);
    }
}
