//! Runs the engine next to the code extracted from the original C Angolmois, frame by frame.
//! Port of the comparisons in `AngolmoisComparisonTest.java`.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use beatoraja::play::AngolmoisEngine;
use beatoraja::play::angolmois_engine::{BPM, ChartObject, END, FRAME_US, HEAD, MINE, NOTE, STOP};

#[derive(Clone, Copy)]
struct Edge {
    us: i64,
    key: usize,
    down: bool,
}

fn edge(us: i64, key: usize, down: bool) -> Edge {
    Edge { us, key, down }
}

fn down(us: i64) -> Edge {
    edge(us, 0, true)
}

fn up(us: i64) -> Edge {
    edge(us, 0, false)
}

fn object(position: f64, lane: usize, kind: i32, value: f64) -> ChartObject {
    ChartObject::new(position, lane, kind, value)
}

fn note(position: f64, lane: usize) -> ChartObject {
    object(position, lane, NOTE, 0.0)
}

struct Reference(PathBuf);

impl Reference {
    /// Compiles the C code.
    fn compile(name: &str) -> Self {
        let source = "../test/resources/play/angolmois/reference.c";
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(source);
        let program = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".into());
        let status = Command::new(&compiler)
            .args(["-std=c99", "-O0", "-w", "-o"])
            .args([&program, &source])
            .status()
            .unwrap_or_else(|error| panic!("a C compiler is needed ({compiler}): {error}"));
        assert!(status.success(), "compile the extracted C code");
        Self(program)
    }

    /// Prints one line of state per frame.
    fn run(&self, input: String) -> String {
        let mut process = Command::new(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // The program reads all of its input before it writes.
        let mut stdin = process.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
        drop(stdin);
        let output = process.wait_with_output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    }

    fn compare_chart(
        &self,
        label: &str,
        objects: &[ChartObject],
        (rank, bpm, lengths): (i32, f64, &[f64]),
        inputs: &[Edge],
        frames: usize,
    ) {
        // C consumes each frame's events in arrival order, including distinct timestamps in one frame.
        let mut inputs = inputs.to_vec();
        inputs.sort_by_key(|e| (e.us + FRAME_US - 1) / FRAME_US);

        let mut rates = lengths.to_vec();
        rates.resize(1000, 1.0);
        let mut engine = AngolmoisEngine::new(objects, bpm, &rates, rank);
        for e in &inputs {
            engine.offer(e.key, e.down, e.us).unwrap();
        }

        let mut text = String::new();
        let (count, input_count) = (objects.len(), inputs.len());
        writeln!(text, "{count} {bpm} {rank} {frames} {input_count}").unwrap();
        writeln!(text, "{}", lengths.len()).unwrap();
        for (i, length) in lengths.iter().enumerate() {
            writeln!(text, "{i} {length}").unwrap();
        }
        for o in objects {
            writeln!(text, "{} {} {} {}", o.position, o.lane, o.kind, o.value).unwrap();
        }
        for e in &inputs {
            writeln!(text, "{} {} {}", e.us, e.key, u8::from(e.down)).unwrap();
        }

        let output = self.run(text);
        assert!(!output.is_empty());
        for line in output.lines() {
            let c: Vec<i32> = line.split(' ').map(|v| v.parse().unwrap()).collect();
            engine
                .advance(i64::from(c[0]) * FRAME_US + 1, &mut ())
                .unwrap();
            let counts = engine.counts();
            // From the worst grade to the best
            let grade = |i: usize| counts[8 - i * 2] + counts[9 - i * 2];
            let rust = [
                c[0],
                engine.score(),
                engine.gauge(),
                engine.combo(),
                engine.max_combo(),
                grade(0),
                grade(1),
                grade(2),
                grade(3),
                grade(4),
                engine.is_failed().into(),
                engine.max_score(),
            ];
            assert_eq!(c, rust, "{label}, frame {}", c[0]);
        }
    }

    /// Rank 2, 120 BPM and measures of the normal length
    fn compare(&self, label: &str, objects: &[ChartObject], inputs: &[Edge], frames: usize) {
        self.compare_chart(label, objects, (2, 120.0, &[]), inputs, frames);
    }
}

#[test]
fn boundaries() {
    let c = Reference::compile("angolmois_boundaries");
    for rank in -1..=6 {
        let scale = 1.5 - f64::from(rank.min(5)) * 0.25;
        for boundary in [14.4, 48.0, 84.0, 144.0] {
            for (side, extra) in [-1, 1].into_iter().flat_map(|s| [-1, 0, 1].map(|e| (s, e))) {
                let at = 2_000_000 + side * ((boundary / scale * 1000.0) as i64 + extra);
                let label = format!("rank={rank} edge={at}");
                let chart = (rank, 120.0, &[][..]);
                c.compare_chart(&label, &[note(1.0, 0)], chart, &[down(at)], 3000);
            }
        }
    }
    c.compare(
        "early input does not consume",
        &[note(1.0, 0)],
        &[down(1_800_000), up(1_801_000), down(2_000_000)],
        2300,
    );
    c.compare(
        "dense processed blocker and midpoint",
        &[note(1.0, 0), note(1.02, 0)],
        &[
            down(2_000_000),
            up(2_001_000),
            down(2_010_000),
            up(2_011_000),
            down(2_020_000),
        ],
        2300,
    );
    c.compare(
        "scratch two keys hold one lane",
        &[note(1.0, 7), note(1.025, 7)],
        &[
            edge(2_000_000, 7, true),
            edge(2_001_000, 8, true),
            edge(2_002_000, 7, false),
            edge(2_050_000, 8, false),
        ],
        2300,
    );
}

#[test]
fn long_notes() {
    let c = Reference::compile("angolmois_long_notes");
    let notes = [
        object(1.0, 0, HEAD, 0.0),
        object(1.5, 0, END, 0.0),
        note(1.6, 0),
    ];
    for release in [
        2_500_000, 2_855_999, 2_856_000, 2_999_999, 3_000_000, 3_143_999, 3_144_000, 3_145_000,
    ] {
        let label = format!("LN release {release}");
        c.compare(&label, &notes, &[down(2_000_000), up(release)], 3500);
    }
    c.compare("LN head missed", &notes, &[], 3500);
    c.compare("LN held past tail", &notes, &[down(2_000_000)], 3500);
    let inputs = [down(2_000_000), up(3_000_000), down(3_050_000)];
    c.compare("LN tail blocks following note", &notes, &inputs, 3500);
}

#[test]
fn clocks() {
    let c = Reference::compile("angolmois_clocks");
    c.compare(
        "BPM changes",
        &[
            note(0.99, 0),
            object(1.0, BPM, 1, 240.0),
            note(1.0, 1),
            note(1.05, 2),
            object(1.1, BPM, 1, 90.0),
            note(1.12, 0),
        ],
        &[edge(4_001_000, 1, true), edge(4_050_000, 2, true)],
        5000,
    );
    c.compare_chart(
        "measure changes / miss cursor",
        &[note(0.99, 0), note(1.0, 1), note(1.05, 0), note(2.5, 2)],
        (2, 120.0, &[1.0, 0.5, 0.1, 2.0, 1.0]),
        &[
            edge(4_001_000, 1, true),
            down(4_050_000),
            edge(5_100_000, 2, true),
        ],
        6500,
    );
    // The press is near the missed note once the short measure shrinks the distance.
    c.compare_chart(
        "missed note stays missed",
        &[note(1.9, 0), note(4.0, 1)],
        (2, 120.0, &[1.0, 1.0, 0.1]),
        &[down(4_100_000)],
        5000,
    );
    c.compare(
        "STOP / LN release / BPM",
        &[
            object(1.0, 0, HEAD, 0.0),
            object(1.5, STOP, 0, 0.5),
            object(1.5, 0, END, 0.0),
            object(1.5, BPM, 1, 240.0),
            note(1.6, 1),
        ],
        &[down(2_000_000), up(3_500_000), edge(4_101_000, 1, true)],
        5000,
    );
    c.compare_chart(
        "fractional STOP truncation",
        &[
            object(1.0, STOP, 0, 1.0 / 192.0),
            note(1.0, 0),
            note(1.1, 1),
        ],
        (2, 137.0, &[]),
        &[down(1_760_001)],
        2500,
    );
    c.compare(
        "FIFO score bonus within frame",
        &[note(1.0, 0), note(1.005, 1)],
        &[edge(2_019_999, 1, true), edge(2_019_001, 0, true)],
        2300,
    );
}

/// A press and a release every eighth of a second
fn taps(count: i32, start: i64) -> Vec<Edge> {
    (0..count)
        .map(|i| start + i64::from(i) * 125_000)
        .flat_map(|at| [down(at), up(at + 1_000)])
        .collect()
}

#[test]
fn gauges() {
    let c = Reference::compile("angolmois_gauges");
    let run = |start: f64, count: i32, spacing: f64| {
        (0..count).map(move |i| note(start + f64::from(i) / spacing, 0))
    };
    let notes: Vec<_> = run(1.0, 180, 16.0).collect();
    let inputs = taps(180, 2_000_000);
    c.compare("combo 50/100 and upper clamp", &notes, &inputs, 25000);
    let debt: Vec<_> = run(1.0, 12, 8.0).chain(run(3.0, 120, 16.0)).collect();
    let inputs = taps(120, 6_000_000);
    c.compare("negative gauge and recovery", &debt, &inputs, 21500);
    let debt: Vec<_> = run(1.0, 40, 16.0).chain(run(4.0, 170, 16.0)).collect();
    let inputs = taps(170, 8_000_000);
    c.compare("combo bonus stops growing at 100", &debt, &inputs, 30000);
    for damage in [30.0, 512.0, -1.0, 108.0, 109.0, 110.0] {
        let objects = [note(1.0, 0), object(1.1, 0, MINE, damage), note(2.0, 1)];
        let label = format!("mine {damage}");
        c.compare(&label, &objects, &[down(2_000_000)], 4500);
        let label = format!("mine release on crossing frame {damage}");
        let inputs = [down(2_000_000), up(2_200_001)];
        c.compare(&label, &objects, &inputs, 4500);
    }
}

#[test]
fn mixed() {
    let c = Reference::compile("angolmois_mixed");
    let mut state = 1u32;
    let mut random = |bound: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        i64::from(((state >> 16) * bound) >> 16)
    };
    for seed in 0..12 {
        let mut notes = Vec::new();
        let mut inputs = Vec::new();
        for i in 0..80 {
            let lane = random(8) as usize;
            notes.push(note(1.0 + i as f64 / 32.0, lane));
            let at = 2_000_000 + i * 62_500 + random(400) * 1_000 + random(1_000) - 200_000;
            inputs.push(edge(at, lane, true));
            inputs.push(edge(at + 1_000, lane, false));
        }
        inputs.sort_by_key(|e| e.us);
        let label = format!("mixed {seed}");
        c.compare_chart(&label, &notes, (seed % 4, 120.0, &[]), &inputs, 7500);
    }
}
