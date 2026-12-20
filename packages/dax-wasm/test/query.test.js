import assert from 'node:assert/strict';
import test from 'node:test';
import { DaxDocument, init, references, validate } from '@daxparse/wasm';
import { inputs, query, rewrite } from './workload.js';

await init();
for (const [name, source] of inputs()) {
    test(`inspect, patch and revalidate ${name}`, () => {
        const doc = new DaxDocument(source, query);
        try {
            assert.equal(validate(source, query), true);
            const { start, length } = references(source, query).find(r => ['Column', 'Measure'].includes(r.kind));
            const result = rewrite(doc, source);
            assert.equal(result, source.slice(0, start) + '[NewValue]' + source.slice(start + length));
            assert.equal(validate(result, query), true);
            assert.ok(doc.references().some(r => r.name === 'NewValue'));
        } finally { doc.free(); }
    });
}
