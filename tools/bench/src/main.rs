use dax_core::{
    NodeKind, ParseArena, ParseOptions, SourceKind, TextEdit, TextSpan, TokenKind,
    apply_edits_and_parse_into, parse, parse_into,
};
use std::{env, fs, hint::black_box, io, path::Path, time::Instant};

#[path = "../../allocation_counter.rs"]
mod counter;

struct Input {
    options: ParseOptions,
    text: String,
}

impl Input {
    fn new(kind: SourceKind, text: String) -> Self {
        // All shared inputs are ASCII, so byte and UTF-16 checks agree.
        assert!(text.is_ascii());
        Self {
            options: ParseOptions {
                source_kind: kind,
                ..Default::default()
            },
            text,
        }
    }

    fn shared(index: usize) -> io::Result<Self> {
        let file = fs::read_to_string(format!("tools/bench/obj/inputs/{index}.dax"))?;
        let (kind, text) = file.split_once('\n').expect("missing input header");
        let kind = match kind {
            "Query" => SourceKind::Query,
            "Expression" => SourceKind::Expression,
            "UdfBody" => SourceKind::UdfBody,
            _ => panic!("unknown Quickstart kind: {kind}"),
        };
        Ok(Self::new(kind, text.into()))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Parse,
    RoundTrip,
    Rewrite,
    Rename,
}

fn execute(work: Work, input: &Input, arena: &mut ParseArena, out: &mut String) -> usize {
    let source = black_box(input.text.as_str());
    let root = parse_into(source, input.options, arena);
    assert!(arena.diagnostics.is_empty());
    let (check, rewritten) = match work {
        Work::Parse => return arena.nodes[root.index()].full_span.length as usize,
        Work::RoundTrip => {
            let text = arena.to_full_string(root, source);
            assert!(text == source);
            return text.len();
        }
        Work::Rewrite => {
            let mut site = None;
            let mut count = 0;
            for n in arena.descendant_nodes(root, false) {
                count += 1;
                if arena.nodes[n.index()].kind == NodeKind::EvaluateStatement {
                    assert!(site.replace(n).is_none());
                }
            }
            let expression = arena.children(site.expect("missing EVALUATE"))[1]
                .node()
                .unwrap();
            let span = arena.trimmed_span(expression);
            let insert = |start, replacement| TextEdit {
                span: TextSpan { start, length: 0 },
                replacement,
            };
            let edits = [
                insert(span.start, "CALCULATETABLE("),
                insert(span.end(), ")"),
            ];
            let rewritten =
                apply_edits_and_parse_into(source, &edits, input.options, arena, out).unwrap();
            (
                count + span.start as usize * 31 + span.end() as usize,
                rewritten,
            )
        }
        Work::Rename => {
            let span = arena
                .tokens
                .iter()
                .find(|t| t.kind == TokenKind::BracketedIdentifierToken)
                .unwrap()
                .span;
            let rewritten = apply_edits_and_parse_into(
                source,
                &[TextEdit {
                    span,
                    replacement: "[Renamed]",
                }],
                input.options,
                arena,
                out,
            )
            .unwrap();
            (span.start as usize, rewritten)
        }
    };
    assert!(arena.diagnostics.is_empty());
    check + arena.nodes[rewritten.index()].full_span.length as usize
}

// Isolate retained parser storage (including capacity and scratch vectors)
// from transient allocations, caller-owned text, and reused output buffers.
fn arena_bytes(input: &Input) -> usize {
    let before = counter::snapshot();
    let arena = parse(&input.text, input.options);
    let after = counter::snapshot();
    black_box(&arena);
    size_of::<ParseArena>() + (after.bytes - before.bytes) - (after.freed - before.freed)
}

fn run(name: &str, inputs: &[Input], rows: usize, work: Work) {
    let mut arena = ParseArena::default();
    let mut out = String::new();
    let sample_bytes = inputs.iter().map(|s| s.text.len()).sum::<usize>();
    let density = inputs.iter().map(arena_bytes).sum::<usize>() as f64 / sample_bytes as f64;
    let mut operation = |input: &Input| execute(work, input, &mut arena, &mut out);
    let expected: Vec<_> = inputs.iter().map(&mut operation).collect();
    for sample in inputs
        .iter()
        .cycle()
        .take(if rows == 100 { 12 } else { 1200 })
    {
        black_box(operation(sample));
    }
    let mut timings = Vec::with_capacity(rows);
    let before = counter::snapshot();
    let start = Instant::now();
    for i in 0..rows {
        let j = i % inputs.len();
        let t = Instant::now();
        let check = operation(&inputs[j]);
        timings.push(t.elapsed());
        assert_eq!(check, expected[j]);
    }
    let seconds = start.elapsed().as_secs_f64();
    let after = counter::snapshot();
    let calls = after.calls - before.calls;
    if matches!(work, Work::Parse | Work::Rewrite | Work::Rename) {
        assert_eq!(calls, 0, "{name}: unexpected warmed allocations");
    }
    timings.sort_unstable();
    let p = |percent: usize| timings[rows * percent / 100 - 1].as_secs_f64() * 1e6;
    let bytes = sample_bytes as f64 / inputs.len() as f64;
    let rate = rows as f64 / seconds;
    println!(
        "{name},{bytes:.2},{rows},{:.2},{:.3},{:.3},{:.1},{rate:.0},{},{:.2},{density:.2}",
        bytes * rate / 1e6,
        p(50),
        p(95),
        (after.bytes - before.bytes) as f64 / rows as f64,
        expected.iter().sum::<usize>(),
        calls as f64 / rows as f64
    );
}

fn main() -> io::Result<()> {
    let quick = (0..6).map(Input::shared).collect::<io::Result<Vec<_>>>()?;
    let large = [Input::shared(6)?];
    println!(
        "case,bytes/row,rows,MB/s,p50_us,p95_us,allocated_B/row,rows/s,check,allocs/row,arena_B/char"
    );
    run("quick-parse", &quick, 12_000, Work::Parse);
    run("large-parse", &large, 100, Work::Parse);
    run("quick-roundtrip", &quick, 12_000, Work::RoundTrip);
    run("large-roundtrip", &large, 100, Work::RoundTrip);
    if let Some(dir) = env::args_os().nth(1) {
        let mut paths = fs::read_dir(Path::new(&dir))?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<io::Result<Vec<_>>>()?;
        paths.retain(|p| p.extension().is_some_and(|ext| ext == "dax"));
        paths.sort();
        assert_eq!(paths.len(), 6, "expected six external .dax files");
        for path in paths {
            let source = fs::read_to_string(&path)?;
            let query = Input::new(
                SourceKind::Query,
                source.trim_start_matches('\u{feff}').into(),
            );
            run(
                path.file_name().unwrap().to_str().unwrap(),
                &[query],
                2_000,
                Work::Rewrite,
            );
        }
    }
    run("batch-10000", &quick[..4], 10_000, Work::Rename);
    Ok(())
}
