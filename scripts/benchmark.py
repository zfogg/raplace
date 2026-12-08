#!/usr/bin/env python3
"""Generate equivalent file-rendering workloads and verify timed engine runs."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import random
import shutil
import statistics
import subprocess
import sys
import time

LANGUAGES = ("raplace", "minijinja", "tera", "jinja2", "gomplate", "mustach", "cmake")
TOOLS = {"minijinja": "minijinja-cli", "tera": "tera", "mustach": "mustach",
         "gomplate": "gomplate", "cmake": "cmake"}
RAPLACE = ("raplace-utf8", "raplace-ascii", "raplace-binary")
JINJA = """revision={{ revision }}
name={{ name }}
{% for row in rows %}{{ row.label }}:{% if row.enabled %}{% if row.confirmed %}up{% else %}pending{% endif %}{% else %}off{% endif %}:{{ row.port }}
{% endfor %}{{ payload }}
end
"""
GO = """revision={{ .revision }}
name={{ .name }}
{{ range .rows }}{{ .label }}:{{ if .enabled }}{{ if .confirmed }}up{{ else }}pending{{ end }}{{ else }}off{{ end }}:{{ .port }}
{{ end }}{{ file.Read "payload" }}
end
"""
MUSTACHE = """revision={{{revision}}}
name={{{name}}}
{{#rows}}{{{label}}}:{{#enabled}}{{#confirmed}}up{{/confirmed}}{{^confirmed}}pending{{/confirmed}}{{/enabled}}{{^enabled}}off{{/enabled}}:{{{port}}}
{{/rows}}{{{payload}}}
end
"""
CMAKE = """file(READ "payload" payload)
foreach(id IN LISTS ids)
  include("data/${id}.cmake")
  set(rendered "")
  foreach(i RANGE 0 ${last_row})
    if(enabled_${i})
      if(confirmed_${i})
        set(status up)
      else()
        set(status pending)
      endif()
    else()
      set(status off)
    endif()
    string(APPEND rendered "${label_${i}}:${status}:${port_${i}}\\n")
  endforeach()
  configure_file("template/${id}.in" "out/${id}" @ONLY)
endforeach()
"""


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=True), encoding="ascii")


def fixture(args):
    root = args.directory.resolve()
    root.mkdir(parents=True, exist_ok=False)
    rng = random.Random(args.seed)
    languages = LANGUAGES if args.template_language == "all" else (args.template_language,)
    if args.corpus == "binary":
        languages = tuple(lang for lang in languages if lang in {"raplace", "gomplate"})
        if not languages:
            raise RuntimeError("The binary corpus supports Raplace and gomplate")
    payload = b'certificate-test-content <&>"\nsecond line\n' * args.payload_lines
    prefix = ("café ".encode() if args.corpus == "unicode" else b"")
    if args.corpus == "binary":
        prefix = bytes([0xff, 0x00, 0x80])
        payload += bytes(range(256))
    elif args.corpus == "unicode":
        payload += "café α λ 😀\n".encode()

    kids = {}
    for lang in languages:
        child = root / lang
        (child / "template").mkdir(parents=True)
        (child / "data").mkdir()
        (child / "payload").write_bytes(payload)
        kids[lang] = child
    dataset = {}
    expected = {}
    for index in range(args.files):
        key = f"item-{index:05d}"
        rows = [
            {"label": f"route-{rng.getrandbits(40):010x}", "enabled": rng.randrange(5) != 0,
             "confirmed": rng.randrange(4) != 0, "port": rng.randrange(1024, 65536)}
            for _ in range(args.rows)
        ]
        data = {"name": f"service-{rng.getrandbits(64):016x}", "revision": rng.randrange(100000), "rows": rows}
        dataset[key] = data
        header = f"fixture={rng.getrandbits(64):016x}\n".encode() + prefix
        body = f"revision={data['revision']}\nname={data['name']}\n"
        for row in rows:
            status = ("up" if row["confirmed"] else "pending") if row["enabled"] else "off"
            body += f"{row['label']}:{status}:{row['port']}\n"
        expected[key] = hashlib.sha256(header + body.encode() + payload + b"\nend\n").hexdigest()

        for lang, child in kids.items():
            if lang == "raplace":
                scope = ('{% set case = dataset["' + key + '"] %}'
                         '{% set name = case.name %}{% set rows = case.rows %}'
                         '{% set revision = case.revision %}')
                # Put the assignments before the first emitted bytes.
                (child / "template" / (key + ".j2")).write_bytes(
                    scope.encode() + header + JINJA.encode())
                continue
            if lang == "cmake":
                config = [f'set(revision {data["revision"]})', f'set(name "{data["name"]}")',
                          f"set(last_row {len(rows) - 1})"]
                for i, row in enumerate(rows):
                    config.extend([f'set(label_{i} "{row["label"]}")', f'set(port_{i} {row["port"]})',
                                   f'set(enabled_{i} {int(row["enabled"])})',
                                   f'set(confirmed_{i} {int(row["confirmed"])})'])
                (child / "data" / (key + ".cmake")).write_text("\n".join(config) + "\n", encoding="ascii")
                template, extension = "revision=@revision@\nname=@name@\n@rendered@@payload@\nend\n", ".in"
            else:
                if lang == "gomplate":
                    template, extension = ('{{ with (datasource "case" "data/' + key + '.json") }}'
                                           + GO + "{{ end }}"), ".tmpl"
                    write_json(child / "data" / (key + ".json"), data)
                else:
                    template, extension = (MUSTACHE, ".mustache") if lang == "mustach" else (JINJA, ".j2")
                    context = {**data, "payload": payload.decode()} if lang != "jinja2" else data
                    write_json(child / "data" / (key + ".json"), context)
            (child / "template" / (key + extension)).write_bytes(header + template.encode())

    if "raplace" in kids:
        child = kids["raplace"]
        write_json(child / "cases.json", dataset)
        encoding = "binary" if args.corpus == "binary" else "utf8"
        (child / "raplace.toml").write_text(
            f'env = []\n[data]\ndataset = "cases.json"\n[import]\n'
            f'payload = {{ path = "payload", encoding = "{encoding}" }}\n',
            encoding="ascii",
        )
    if "cmake" in kids:
        (kids["cmake"] / "render.cmake").write_text(CMAKE, encoding="ascii")
    write_json(root / "fixture.json", {"corpus": args.corpus, "files": expected, "rows": args.rows,
                                     "seed": args.seed, "languages": languages})
    print(f"Generated {args.files} files × {args.rows} rows per language in {root}")


def jinja_worker(ids):
    from jinja2 import Environment, StrictUndefined

    env = Environment(undefined=StrictUndefined, autoescape=False, keep_trailing_newline=True)
    payload = Path("payload").read_text(encoding="utf8")
    for key in ids:
        data = json.loads(Path("data", key + ".json").read_text(encoding="utf8"))
        source = Path("template", key + ".j2").read_text(encoding="utf8")
        Path("out", key).write_bytes(env.from_string(source).render(**data, payload=payload).encode())


def invoke(command, root, env=None, stdout=None):
    result = subprocess.run(command, cwd=root, env=env, stdout=stdout, stderr=subprocess.PIPE)
    if result.returncode:
        raise RuntimeError(f"{command[0]} exited {result.returncode}: {result.stderr.decode(errors='replace')}")


def shard(engine, root, ids):
    if engine == "cmake":
        invoke(["cmake", "-Dids=" + ";".join(ids), "-P", "render.cmake"], root)
    elif engine == "jinja2":
        invoke([sys.executable, str(Path(__file__).resolve()), "_jinja", *ids], root)
    elif engine == "gomplate":
        cmd = ["gomplate", "--datasource", "case=.", "--missing-key", "error"]
        for key in ids:
            cmd.extend(["--file", f"template/{key}.tmpl", "--out", f"out/{key}"])
        # The outer executor runs one gomplate batch on each available worker.
        invoke(cmd, root, {**os.environ, "GOMAXPROCS": "1"})
    else:
        for key in ids:
            data = f"data/{key}.json"
            if engine == "tera":
                invoke(["tera", "--template", f"template/{key}.j2", "--out", f"out/{key}", data], root)
                continue
            commands = {
                "minijinja": ["minijinja-cli", "--strict", "--autoescape", "none",
                             f"template/{key}.j2", data],
                "mustach": ["mustach", data, f"template/{key}.mustache"],
            }
            with (root / "out" / key).open("wb") as output:
                invoke(commands[engine], root, stdout=output)


def verify(root, checksums):
    outputs = {path.name for path in (root / "out").iterdir()}
    if outputs != checksums.keys():
        raise RuntimeError(f"Unexpected files in {root / 'out'}")
    for name, digest in checksums.items():
        if hashlib.sha256((root / "out" / name).read_bytes()).hexdigest() != digest:
            raise RuntimeError(f"Incorrect output: {root / 'out' / name}")


def run_once(engine, root, files, jobs, raplace):
    directory = root / ("raplace" if engine in RAPLACE else engine)
    output = directory / "out"
    if output.exists():
        shutil.rmtree(output)
    if engine not in RAPLACE:
        output.mkdir()
    begin = time.perf_counter()
    if engine in RAPLACE:
        invoke([raplace, "render", "--jobs", str(jobs), "--encoding", engine.split("-", 1)[1],
                "--output", "out", "--cache-dir", f"cache-{engine}"], directory)
    else:
        groups = [files[i::jobs] for i in range(jobs)]
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            work = [pool.submit(shard, engine, directory, group) for group in groups if group]
            for result in work:
                result.result()
    return (time.perf_counter() - begin) * 1000


def timing(args):
    root = args.directory.resolve()
    manifest = json.loads((root / "fixture.json").read_text(encoding="utf8"))
    corpus = manifest["corpus"]
    if args.engines:
        engines = args.engines
    else:
        engines = {
            "ascii": [*RAPLACE, *LANGUAGES[1:]],
            "unicode": ["raplace-utf8", *LANGUAGES[1:]],
            "binary": ["raplace-binary", "gomplate"],
        }[corpus]
        engines = [engine for engine in engines
                   if ("raplace" if engine in RAPLACE else engine) in manifest["languages"]]
    if not engines:
        raise RuntimeError("No selected engines have fixtures for this corpus")
    raplace = shutil.which(args.raplace)
    if raplace is not None:
        raplace = str(Path(raplace).resolve())
    for engine in engines:
        if engine in RAPLACE and raplace is None:
            raise RuntimeError(f"Raplace executable not found: {args.raplace}")
        if engine in TOOLS and not shutil.which(TOOLS[engine]):
            raise RuntimeError(f"Missing tool: {TOOLS[engine]}")
    checksums = manifest["files"]
    samples = {engine: [] for engine in engines}
    rng = random.Random(manifest["seed"])
    print(f"{corpus}: {len(checksums)} files, {manifest['rows']} rows, {args.jobs} workers", flush=True)
    for trial in range(args.rounds + 1):
        order = engines.copy()
        rng.shuffle(order)
        for engine in order:
            elapsed = run_once(engine, root, list(checksums), args.jobs, raplace)
            verify(root / ("raplace" if engine in RAPLACE else engine), checksums)
            print(f"{engine:16} {'warmup' if trial == 0 else trial!s:>6} {elapsed:8.1f} ms", flush=True)
            if trial:
                samples[engine].append(elapsed)
    for engine, values in samples.items():
        print(f"{engine:16} median {statistics.median(values):8.1f} ms")


def positive(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("expected a positive integer")
    return number


def main():
    if sys.argv[1:2] == ["_jinja"]:
        jinja_worker(sys.argv[2:])
        return
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    generate = commands.add_parser("generate", help="create a new fixture directory")
    generate.add_argument("directory", type=Path)
    generate.add_argument("--template-language", choices=("all", *LANGUAGES), default="all")
    generate.add_argument("--corpus", choices=("ascii", "unicode", "binary"), default="ascii")
    generate.add_argument("--files", type=positive, default=512)
    generate.add_argument("--rows", type=positive, default=48, help="randomized route records per file")
    generate.add_argument("--payload-lines", type=positive, default=8, help="lines of imported test data")
    generate.add_argument("--seed", type=int, default=5826)
    run = commands.add_parser("run", help="time engines and verify every output")
    run.add_argument("directory", type=Path)
    run.add_argument("--engines", nargs="+", choices=(*RAPLACE, *LANGUAGES[1:]))
    run.add_argument("--jobs", type=positive, default=os.cpu_count() or 1)
    run.add_argument("--rounds", type=positive, default=5, help="timed rounds after one warmup")
    run.add_argument("--raplace", default="raplace", help="Raplace executable")
    args = parser.parse_args()
    (fixture if args.command == "generate" else timing)(args)


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError) as error:
        sys.exit(str(error))
