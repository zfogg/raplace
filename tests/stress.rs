use serde_json::json;
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
    process::Command,
    thread::available_parallelism,
    time::{Duration, Instant},
};

const SITES: usize = 64;
const FILES: usize = 256;
const SERVICES: usize = 16_384;
const STRESS_SITES: usize = 512;
const STRESS_FILES: usize = 1_536;
const STRESS_SERVICES: usize = 131_072;
const TRIALS: usize = 3;
const STRESS_WINDOW: Duration = Duration::from_secs(12);

const ROUTES: &str = r#"revision={{ revision }}
{% for service in services if service.site == site and service.enabled -%}
route {{ service.name }}.{{ service.zone }}.example {
  upstream https://{{ service.address }}:{{ service.port }};
  retry {{ retry_by_tier[service.tier] }};
  {% if service.tls %}verify_certificate on;{% endif %}
}
{% endfor -%}
"#;

fn project(root: &Path) {
    fs::create_dir(root.join("template")).unwrap();
    fs::write(
        root.join("raplace.toml"),
        "[data]\nservices = 'services.json'\n[value.retry_by_tier]\nedge = 1\ninternal = 3\n",
    )
    .unwrap();
    inventory(root, SERVICES, SITES);
    templates(root, FILES, SITES);
}

fn inventory(root: &Path, count: usize, sites: usize) {
    let services: Vec<_> = (0..count)
        .map(|id| {
            json!({
                "name": format!("service-{id}"),
                "site": id % sites,
                "zone": if id % 2 == 0 { "west" } else { "east" },
                "address": format!("10.{}.{}.{}", id / 4096, (id / 64) % 64, id % 64 + 1),
                "port": 8000 + id % 2000,
                "tier": if id % 3 == 0 { "edge" } else { "internal" },
                "enabled": id % 5 != 0,
                "tls": id % 7 != 0,
            })
        })
        .collect();
    let mut inventory = BufWriter::new(fs::File::create(root.join("services.json")).unwrap());
    serde_json::to_writer(&mut inventory, &services).unwrap();
    inventory.flush().unwrap();
}

fn templates(root: &Path, count: usize, sites: usize) {
    for id in 0..count {
        let template = format!("{{% set site = {} %}}\n{ROUTES}", id % sites);
        fs::write(
            root.join("template")
                .join(format!("routes-{id:04}.conf.j2")),
            template,
        )
        .unwrap();
    }
}

fn render(root: &Path, workers: usize, revision: &mut usize, sites: usize) -> Duration {
    *revision += 1;
    fs::write(root.join(".env.local"), format!("revision={revision}\n")).unwrap();
    let start = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_raplace"))
        .current_dir(root)
        .env("RAPLACE_TEMPLATING_CORES", workers.to_string())
        .arg("render")
        .output()
        .unwrap();
    let elapsed = start.elapsed();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let routes = fs::read_to_string(root.join("routes-0000.conf")).unwrap();
    assert!(routes.contains(&format!("revision={revision}\n")));
    assert!(routes.contains(&format!("route service-{sites}.west.example")));
    elapsed
}

#[test]
#[ignore = "opt-in CPU stress and timing; run with --release --test stress -- --ignored --nocapture"]
fn templating_stress() {
    let available = available_parallelism()
        .expect("could not detect logical CPUs")
        .get();
    assert!(
        available > 1,
        "templating_stress needs at least two logical CPUs"
    );

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root);
    println!("{FILES} templates, {SERVICES} service records, {available} logical CPUs");
    let mut revision = 0;
    render(root, available, &mut revision, SITES);
    assert_eq!(
        fs::read_dir(root)
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "conf")
            })
            .count(),
        FILES
    );

    let mut serial = Vec::new();
    let mut parallel = Vec::new();
    for trial in 0..TRIALS {
        let order = if trial % 2 == 0 {
            [1, available]
        } else {
            [available, 1]
        };
        for workers in order {
            let elapsed = render(root, workers, &mut revision, SITES);
            println!("{workers:2} workers: {:.3} s", elapsed.as_secs_f64());
            if workers == 1 {
                serial.push(elapsed);
            } else {
                parallel.push(elapsed);
            }
        }
    }
    serial.sort_unstable();
    parallel.sort_unstable();
    let serial = serial[TRIALS / 2].as_secs_f64();
    let parallel = parallel[TRIALS / 2].as_secs_f64();
    println!(
        "Median: 1 worker {serial:.3} s; {available} workers {parallel:.3} s; {:.2}x speedup",
        serial / parallel
    );

    // Give each worker more routing decisions without increasing the output per
    // template. This keeps the measured load in rendering instead of disk writes.
    inventory(root, STRESS_SERVICES, STRESS_SITES);
    templates(root, STRESS_FILES, STRESS_SITES);
    let stress_workers = available - 1;
    println!(
        "Stress start: {stress_workers} workers, {STRESS_FILES} templates, {STRESS_SERVICES} service records"
    );
    let start = Instant::now();
    let mut renders = 0;
    while start.elapsed() < STRESS_WINDOW {
        render(root, stress_workers, &mut revision, STRESS_SITES);
        renders += 1;
    }
    println!(
        "Stress end: {renders} renders in {:.2} s",
        start.elapsed().as_secs_f64()
    );
    let last =
        fs::read_to_string(root.join(format!("routes-{:04}.conf", STRESS_FILES - 1))).unwrap();
    assert!(last.contains(&format!("revision={revision}\n")));
}
