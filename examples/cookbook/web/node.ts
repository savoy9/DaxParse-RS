import { DaxDocument, init, parse, quoteBracketedName } from '@daxparse/wasm';

await init(); // The Node export reads the installed .wasm file.
const query = 'EVALUATE ROW("Total", /* keep 🌍 */ [Tax])';
const report = parse(query, { sourceKind: 'Measure' });
if (report.valid || !report.diagnostics.length) throw new Error('Expected a query, not a measure');

const doc = new DaxDocument('EVALUATE {1}', { sourceKind: 'Query' });
try {
    doc.update(query);
    if (!doc.valid()) throw new Error(JSON.stringify(doc.diagnostics()));
    const refs = doc.references();
    const tax = refs.find(r => r.kind === 'Measure' && r.name === 'Tax');
    if (!tax || !refs.some(r => r.kind === 'Function' && r.name === 'ROW')) {
        throw new Error('Expected ROW and Tax');
    }
    const { start, length } = tax;
    if (query.slice(start, start + length) !== '[Tax]' ||
        doc.nodeAtUtf16(start).kind !== 'BracketedName') throw new Error('Wrong target');
    doc.applyEdits([{ start, length, replacement: quoteBracketedName('VAT') }]);
    if (!doc.valid() || doc.render() !== 'EVALUATE ROW("Total", /* keep 🌍 */ [VAT])') {
        throw new Error('Unexpected rewrite');
    }
    console.log(doc.render());
} finally {
    doc.free();
}
