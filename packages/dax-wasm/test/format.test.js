import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { init, DaxDocument, format, parse } from '@daxparse/wasm';
import { DaxDocument as NativeDocument } from '../pkg/dax_wasm.js';

await init();

test('retained and one-shot formatting match the shared Rust goldens', () => {
    const file = new URL('../../../fixtures/format.jsonl', import.meta.url);
    for (const line of readFileSync(file, 'utf8').trim().split(/\r?\n/)) {
        const row = JSON.parse(line);
        const options = {
            sourceKind: row.source_kind, allowLeadingEquals: row.allow_leading_equals, maxDepth: row.max_depth,
        };
        const style = {
            lineWidth: row.line_width, compactParentheses: row.compact_parentheses,
            leadingCommas: row.leading_commas, knownFunctions: row.known_functions,
        };
        const doc = new DaxDocument(row.source, options);
        try {
            for (const call of [() => doc.format(style), () => format(row.source, {...options, ...style})]) {
                if (row.expected === null) {
                    assert.throws(call, {name: 'SyntaxError', code: 'SyntaxRejected', diagnostics: doc.diagnostics()});
                } else {
                    assert.equal(call(), row.expected, row.id);
                }
            }
        } finally { doc.free(); }
    }
});

test('format preserves views and UTF-16 diagnostics and releases one-shot documents', t => {
    const freed = t.mock.method(NativeDocument.prototype, 'free');
    const doc = new DaxDocument('sum(T[X])');
    try {
        const root = doc.root, analysis = doc.analysis();
        assert.equal(doc.format({knownFunctions: ['SUM']}), 'SUM ( T[X] )');
        assert.equal(doc.revision, 0);
        assert.equal(root.text, 'sum(T[X])');
        assert.equal(analysis.metrics().calls, 1);
        const broken = '/*😀*/ f(1 +';
        doc.update(broken);
        const recovered = doc.root, diagnostics = parse(broken).diagnostics;
        for (const call of [() => doc.format(), () => format(broken)]) {
            assert.throws(call, {name: 'SyntaxError', code: 'SyntaxRejected', diagnostics});
        }
        assert.equal(doc.revision, 1);
        assert.equal(doc.source, broken);
        assert.equal(recovered.text, 'f(1 +');
        doc.applyEdits([{start: broken.length, length: 0, replacement: '2)'}]);
        assert.equal(doc.format(), '/*😀*/ f ( 1 + 2 )');
        assert.equal(format('1+2'), '1 + 2');
        assert.equal(freed.mock.callCount(), 2);
    } finally { doc.free(); }
    assert.throws(() => doc.format(), {code: 'Disposed'});
});

test('caller options cannot silently switch the revision or use a freed handle', () => {
    const doc = new DaxDocument('sum(1)');
    try {
        assert.throws(() => doc.format({get knownFunctions() {
            doc.update('sum(2)');
            return ['SUM'];
        }}), {code: 'StaleRevision'});
        assert.equal(doc.source, 'sum(2)');
        assert.throws(() => doc.format({get lineWidth() {
            doc.free();
            return 10;
        }}), {code: 'Disposed'});
    } finally { doc.free(); }
});

test('format validates options and names before crossing into WASM', () => {
    for (const options of [{lineWidth: -1}, {lineWidth: 2 ** 32}, {lineWidth: 1.5},
        {compactParentheses: 1}, {leadingCommas: null}]) {
        assert.throws(() => format('1', options), {code: 'InvalidOptions'});
    }
    for (const knownFunctions of ['SUM', [1], ['\ud800']]) {
        assert.throws(() => format('1', {knownFunctions}), {code: 'InvalidInput'});
    }
});
