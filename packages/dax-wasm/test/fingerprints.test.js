import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { init, DaxDocument } from '@daxparse/wasm';
await init();

const fields = ['l1', 'l2', 'l1Canonical', 'l2Canonical', 'literals', 'template'];

test('shared v1 canonical bytes, digests, equality classes and slots', () => {
    const file = new URL('../../../fixtures/fingerprint-v1.jsonl', import.meta.url);
    const groups = new Map(), reverse = new Map();
    for (const line of readFileSync(file, 'utf8').trim().split(/\r?\n/)) {
        const row = JSON.parse(line);
        if (row.source === null) continue;
        const doc = new DaxDocument(row.source, {sourceKind: row.kind});
        try {
            if (row.status === 'invalid') {
                assert.throws(() => doc.analysis(), {code: 'SyntaxRejected', diagnostics: doc.diagnostics()});
                continue;
            }
            const a = doc.analysis();
            if (row.status === 'empty') {
                assert.equal(a, undefined);
                continue;
            }
            const out = a.fingerprints(fields);
            assert.deepEqual(a.fingerprints(), {version: 1, sourceKind: row.kind, l1: out.l1, l2: out.l2});
            for (const level of ['l1', 'l2']) {
                const bytes = out[level + 'Canonical'], key = out[level];
                assert.ok(bytes instanceof Uint8Array && key instanceof Uint8Array && key.length === 16);
                const pair = [bytes, key].map(x => Buffer.from(x).toString('hex'));
                if (row.golden) assert.deepEqual(pair, row.golden[level], row.id);
                const group = level + ':' + row[level];
                if (!groups.has(group)) groups.set(group, pair);
                if (!reverse.has(pair[0])) reverse.set(pair[0], group);
                assert.deepEqual(groups.get(group), pair, row.id);
                assert.equal(reverse.get(pair[0]), group, row.id);
            }
            assert.deepEqual(out.literals.flatMap((l, i) => l.slot === undefined ? [] : [[i, l.slot]]),
                row.slots.map((i, slot) => [i, slot]), row.id);
            assert.equal(out.placeholders.length, row.slots.length);
            let restored = out.template;
            for (let slot = row.slots.length - 1; slot >= 0; slot--) {
                const literal = out.literals[row.slots[slot]];
                assert.equal(row.source.slice(literal.start, literal.start + literal.length), literal.spelling);
                const {start, length} = out.placeholders[slot];
                assert.match(restored.slice(start, start + length), /^@p[0-9]+$/);
                restored = restored.slice(0, start) + literal.spelling + restored.slice(start + length);
            }
            assert.equal(restored, row.source, row.id);
        } finally { doc.free(); }
    }
});

test('inspection uses UTF-16 ranges and owns its bytes after edits and disposal', () => {
    const source = '/*😀 @p1*/ ROW("😀", @P0 + -"a""😀")';
    const doc = new DaxDocument(source), a = doc.analysis();
    const out = a.fingerprints(['l2Canonical', 'template', 'literals']);
    const saved = out.l2Canonical.slice();
    assert.equal(out.l2, undefined);
    assert.deepEqual(out.literals[1], {slot: 0, category: 'StringLiteralToken', spelling: '"a""😀"',
        value: 'a"😀', start: source.indexOf('"a'), length: 7, role: 'Value', operator: 'MinusToken',
        side: 'Unary', callStart: source.indexOf('ROW'), callLength: 3, argument: 1});
    assert.equal(out.template, '/*😀 @p1*/ ROW("😀", @P0 + -@p1)');
    assert.deepEqual(out.placeholders, [{start: out.template.lastIndexOf('@p1'), length: 3}]);
    a.release();
    assert.deepEqual(a.fingerprints(['template']).placeholders, out.placeholders);
    doc.update('1');
    assert.throws(() => a.fingerprints(), {code: 'StaleRevision'});
    doc.analysis().fingerprints(fields);
    doc.free();
    assert.throws(() => a.fingerprints(), {code: 'Disposed'});
    assert.deepEqual(out.l2Canonical, saved);
});

test('fingerprint selector errors apply only to live analyses', () => {
    const doc = new DaxDocument('1'), a = doc.analysis();
    const invalid = [[], 'l1', ['bad'], ['l1', 'l1']];
    function check(code) {
        for (const bad of invalid) assert.throws(() => a.fingerprints(bad), {code});
    }
    check('InvalidOptions');
    doc.update('2');
    check('StaleRevision');
    doc.free();
    check('Disposed');
});

test('fingerprints recheck the analysis after selector iteration', () => {
    for (const [code, invalidate] of [
        ['StaleRevision', doc => doc.update('2')],
        ['Disposed', doc => doc.free()],
    ]) {
        const doc = new DaxDocument('1'), a = doc.analysis();
        const selectors = ['l1'];
        selectors[Symbol.iterator] = function* () {
            yield 'l1';
            invalidate(doc);
        };
        assert.throws(() => a.fingerprints(selectors), {code});
        doc.free();
    }
});
