import { init, DaxDocument, type Span } from '@daxparse/wasm';

// The consumer decides which ranges to fold, which colors to use, and
// whether to accept a proposal. No DOM, catalog or framework is required.
export function structure(doc: DaxDocument, offset: number) {
    const pairs: [Span, Span][] = [], folds: Span[] = [];
    for (const kind of ['CallExpression', 'ParenthesizedExpression', 'RowConstructorExpression',
        'TableConstructorExpression', 'LambdaExpression'] as const) {
        for (const {open, close} of doc.root.walk(kind)) {
            if (open.isMissing || close.isMissing) continue;
            pairs.push([open.span, close.span]);
            const start = open.span.start + open.span.length, end = close.span.start;
            if (/[\r\n]/.test(doc.source.slice(start, end))) folds.push({start, length: end - start});
        }
    }
    const highlights = [];
    for (const token of doc.root.tokens()) {
        for (const part of [...token.leadingTrivia, token, ...token.trailingTrivia]) {
            if (part.span.length) highlights.push({kind: part.kind, ...part.span});
        }
    }
    const token = doc.tokenAt(offset);
    const selection: Span[] = [];
    for (const item of [token, token.parent, ...token.parent.ancestors()]) {
        if (item.span.length > (selection.at(-1)?.length ?? 0)) selection.push(item.span);
    }
    return {pairs, folds, highlights, selection};
}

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
    if (doc.source !== 'VAR amount=1\r\nRETURN F(amount)') throw new Error('Unexpected rename');

    // Both ranges refer to the same pre-edit buffer.
    doc.update('1 /*keep*/ + 2');
    doc.applyEdits([{start: 0, length: 1, replacement: '10'}, {start: 13, length: 1, replacement: '20'}]);
    if (doc.render() !== '10 /*keep*/ + 20') throw new Error('Unexpected transaction');
    for (const source of ['F({(1,2),\r\n(3,4)}, G("😀,)"), /* } */ \'a\'\'b\'[x]]y])', 'F(1, G(2)', 'VAR x=1 DIVIDE(x, 2)']) {
        doc.update(source);
        console.log(structure(doc, source.indexOf('(')));
    }
} finally { doc.free(); }
