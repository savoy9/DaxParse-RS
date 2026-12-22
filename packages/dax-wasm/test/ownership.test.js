import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { init, DaxDocument, formatDiagnostics } from '@daxparse/wasm';

await init();

test('independent revisions, detached diagnostics and strict construction', () => {
    const rows = readFileSync(new URL('../../../fixtures/documents.tsv', import.meta.url), 'utf8');
    for (const row of rows.trim().split(/\r?\n/)) {
        const [sourceKind, source, expected] = row.split('\t');
        const doc = new DaxDocument(source, { sourceKind });
        doc.update(source);
        const fork = doc.snapshot();
        assert.equal(doc.revision, 1);
        assert.deepEqual(fork.options, doc.options);
        assert.equal(fork.revision, 0);
        const issues = doc.diagnostics();
        doc.update('(');
        doc.free();
        assert.throws(() => doc.source, { code: 'Disposed' });
        assert.equal(fork.source, source);
        assert.equal(fork.valid(), expected === 'true');
        assert.deepEqual(fork.diagnostics(), issues);
        fork.free();
        const strict = () => new DaxDocument(source, { sourceKind, strict: true });
        if (expected === 'true') {
            const good = strict();
            assert.deepEqual(good.diagnostics(), issues);
            good.update('(');
            assert.equal(good.valid(), false);
            good.free();
        } else {
            assert.throws(strict, { name: 'SyntaxError', code: 'SyntaxRejected', diagnostics: issues });
        }
        assert.equal(formatDiagnostics(source, issues).length, issues.length);
    }
});
