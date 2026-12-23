use dax_core::{Document, ParseArena, parse_into};
use dax_editor::Editor;
use std::{hint::black_box, time::Instant};

fn time<T>(label: &str, count: u128, mut work: impl FnMut() -> T) {
    black_box(work());
    let mut samples = [0; 15];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..count {
            black_box(work());
        }
        *sample = start.elapsed().as_nanos() / count;
    }
    samples.sort();
    println!("{label}: {} ns", samples[7]);
}

fn main() {
    let text = "SUM(Sales[Amount])";
    let mut tree = ParseArena::default();
    time("warm parse", 10000, || {
        parse_into(black_box(text), Default::default(), &mut tree)
    });
    time("cold document", 5000, || {
        Document::parse(text.into(), Default::default()).unwrap()
    });
    let mut d = Document::parse(text.into(), Default::default()).unwrap();
    let mut editor = Editor::new(&d);
    time("cursor + neighbors + calls", 10000, || {
        let c = editor.cursor(&d, black_box(12)).unwrap();
        black_box(c.neighbors(&d).unwrap());
        c.calls(&d).unwrap()
    });
    time("update + calls", 5000, || {
        d.update(text.into()).unwrap();
        editor.cursor(&d, 12).unwrap().calls(&d).unwrap()
    });
    let c = editor.cursor(&d, 4).unwrap();
    time("grammar", 5000, || c.expectations(&d).unwrap());
    d.update("VAR x = 1 RETURN F(x, ".into()).unwrap();
    let c = editor.cursor(&d, d.source().len() as u32).unwrap();
    time("cold scope", 5000, || {
        Editor::new(&d).visible(&d, &c).unwrap()
    });
    time("warm scope", 5000, || editor.visible(&d, &c).unwrap());
    d.update("VAR x=1\r\nF(x)".into()).unwrap();
    time("grouped explanation", 5000, || {
        editor.explain(&d, 0, true).unwrap()
    });
    time("correction", 5000, || editor.correction(&d, 0).unwrap());
    d.update("VAR x=1 RETURN F(x,'x')".into()).unwrap();
    let c = editor.cursor(&d, 4).unwrap();
    time("rename", 5000, || editor.rename(&d, &c, "amount").unwrap());
    let q = Document::parse(
        "EVALUATE {1,2,3}\n".repeat(100),
        dax_core::ParseOptions {
            source_kind: dax_core::SourceKind::Query,
            ..Default::default()
        },
    )
    .unwrap();
    let mut editor = Editor::new(&q);
    time("large cursor", 10000, || {
        editor.cursor(&q, 1200).unwrap().calls(&q).unwrap()
    });
    time("large token traversal", 500, || {
        q.root().tokens().map(|t| t.span().length).sum::<u32>()
    });
    for count in [10, 5000] {
        let statements = "EVALUATE F(1,2)\n".repeat(count);
        let q = Document::parse(
            format!("EVALUATE G(1 2)\n{statements}EVALUATE G(1 2)"),
            dax_core::ParseOptions {
                source_kind: dax_core::SourceKind::Query,
                ..Default::default()
            },
        )
        .unwrap();
        let mut editor = Editor::new(&q);
        let byte = q.source().rfind(",2").unwrap() as u32 + 1;
        time(
            &format!("intact call among {count} statements with recovery"),
            100,
            || {
                let c = editor.cursor(&q, black_box(byte)).unwrap();
                black_box(c.neighbors(&q).unwrap());
                c.calls(&q).unwrap()
            },
        );
    }
}
