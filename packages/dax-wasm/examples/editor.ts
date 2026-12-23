import { init, DaxDocument } from '@daxparse/wasm';

await init();
const doc = new DaxDocument('F(1, ');
try {
    const caret = doc.cursor(doc.source.length);
    console.log(caret.calls(), doc.cursor(2).neighbors()[0]?.text);
    console.log(caret.expectations());
    doc.update('Sales[Revenue]');
    const editing = doc.cursor(8);
    const [name] = editing.neighbors();
    if (name) console.log(name.text, name.kind, name.parent.kind, name.span,
        editing.expectations(), doc.cursor(name.span.start).expectations());
    doc.update('F(1, 2)');
    try {
        caret.calls();
        throw new Error('Expected an expired cursor');
    } catch (error) {
        if (!(error instanceof Error && 'code' in error && error.code === 'StaleRevision')) throw error;
    }
    doc.update('VAR x=1 RETURN F(x, ');
    console.log(doc.cursor(17).definition(), doc.cursor(doc.source.length).visible());
    doc.update('VAR x=1\r\nF(x)');
    console.log(doc.diagnostics(), doc.explain(0), doc.explain(0, true));
    const repair = doc.correction(0);
    if ('changes' in repair) {
        console.log(repair.changes);
        repair.apply(doc);
    }
    const rename = doc.cursor(4).rename('amount');
    if ('changes' in rename) {
        console.log(rename.changes);
        rename.apply(doc);
    }
} finally { doc.free(); }
