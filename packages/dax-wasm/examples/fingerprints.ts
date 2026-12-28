import { init, DaxDocument, type Fingerprints } from '@daxparse/wasm';

await init();
const prefix = 'EVALUATE FILTER(Sales, Sales[Amount] >';
const events = [' 100)', ' 100)', ' 500)', ''].map((suffix, id) => ({id, source: prefix + suffix}));
const captures = new Map<string, Fingerprints | undefined>();
for (const {source} of events) {
    if (captures.has(source)) continue;
    const doc = new DaxDocument(source, {sourceKind: 'Query'});
    try {
        captures.set(source, doc.analysis()?.fingerprints(['l1', 'l2', 'l2Canonical', 'template']));
    } catch (error) {
        if (!(error instanceof SyntaxError)) throw error;
        captures.set(source, undefined);
    } finally { doc.free(); }
}
const facts = events.map(event => ({...event, result: captures.get(event.source)}));
const valid = facts.flatMap(f => f.result ? [f.result] : []);
// Compare byte content, not Uint8Array object identity.
const distinct = (field: 'l1' | 'l2' | 'l2Canonical') => new Set(valid.map(r => r[field]!.join(','))).size;
if (facts.length !== 4 || captures.size !== 3 || valid.length !== 3 ||
    distinct('l1') !== 2 || distinct('l2') !== 1 || distinct('l2Canonical') !== 1) {
    throw new Error('Unexpected workload grouping');
}
console.log(valid[0].template); // First valid event in input order, not a canonical query.
