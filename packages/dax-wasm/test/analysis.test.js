import assert from 'node:assert/strict';
import test from 'node:test';
import { init, DaxDocument } from '@daxparse/wasm';
await init();

test('analysis lifetime and whole-document rejection', () => {
    const doc = new DaxDocument('EVALUATE {"😀"} EVALUATE {2}', {sourceKind: 'Query'});
    const a = doc.analysis(), outputs = a.outputs();
    a.release();
    assert.deepEqual(a.outputs(), outputs);
    assert.equal(outputs[1].start, 16);
    doc.update('EVALUATE {1} EVALUATE {');
    assert.throws(() => a.outputs(), {code: 'StaleRevision'});
    assert.throws(() => doc.analysis(), {code: 'SyntaxRejected', diagnostics: doc.diagnostics()});
    doc.update('// empty');
    assert.equal(doc.analysis(), undefined);
    doc.free();
    assert.throws(() => a.outputs(), {code: 'Disposed'});
    assert.equal(outputs.length, 2);
});
