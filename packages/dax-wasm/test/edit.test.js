import assert from 'node:assert/strict';
import test from 'node:test';
import { init, applyEdits, DaxDocument } from '@daxparse/wasm';

await init();

test('unsorted edits address the original UTF-16 buffer and reparse in place', () => {
    const src = '\uFEFF/* keep 😄 */ [a] + [b]';
    const changes = [
        { start: src.indexOf('[b]'), length: 3, replacement: '[β]' },
        { start: src.indexOf('[a]'), length: 3, replacement: '[🥑]' },
        { start: src.length, length: 0, replacement: ' + ' },
        { start: src.length, length: 0, replacement: '42' },
    ];
    const result = '\uFEFF/* keep 😄 */ [🥑] + [β] + 42';
    assert.equal(applyEdits(src, changes), result);
    const doc = new DaxDocument(src);
    try {
        doc.applyEdits(changes);
        assert.equal(doc.render(), result);
        assert.deepEqual(doc.diagnostics(), []);
        const [a, b] = doc.references();
        assert.equal(a.name, '🥑');
        assert.equal(b.start, result.indexOf('[β]'));
        doc.applyEdits([{ start: b.start, length: b.length, replacement: '(' }]);
        assert.equal(doc.valid(), false);
        assert.equal(doc.diagnostics()[0].column, doc.render().length + 1);
    } finally { doc.free(); }
});

test('invalid ranges and non-scalar text leave a usable document unchanged', () => {
    const src = '"😀"';
    const doc = new DaxDocument(src);
    const edit = (start, length = 0, replacement = '') => ({ start, length, replacement });
    try {
        for (const edits of [
            [edit(1, 2), edit(0, 3)], [edit(0, 4), edit(3, 0, 'x')],
            [edit(2)], [edit(1, 1)], [edit(4, 1)], [edit(5)], [edit(-1)],
            [edit(2 ** 32)], [edit(0, 2 ** 32)], [edit(3, 0xffffffff)], [edit(0, 1.5)],
            [edit(NaN)],
        ]) {
            assert.throws(() => applyEdits(src, edits), RangeError);
            assert.throws(() => doc.applyEdits(edits), RangeError);
            assert.equal(doc.render(), src);
        }
        for (const edits of [
            [edit(0, 0, '\ud800')], [edit(0, 0, '\udc00')], [edit(0, 0, 42)],
            [edit(0, 0, '\ud800'), edit(0, 0, '\udc00')], { 0: edit(0), length: 1 },
        ]) {
            assert.throws(() => applyEdits(src, edits), TypeError);
            assert.throws(() => doc.applyEdits(edits), TypeError);
            assert.equal(doc.render(), src);
        }
        assert.throws(() => doc.update('\udfff'), TypeError);
        doc.applyEdits([edit(1, 2, 'x')]);
        assert.equal(doc.render(), '"x"');
        assert.throws(() => applyEdits(src, [edit(0, 4), edit(3)]), RangeError);
        doc.update(src);
        doc.applyEdits([edit(0, 4), edit(3)]);
        assert.equal(doc.source, '');
    } finally { doc.free(); }
});

test('cached renders agree with Rust across revision changes', () => {
    const doc = new DaxDocument('');
    const edit = (start, length, replacement) => ({ start, length, replacement });
    try {
        for (const prefix of ['x'.repeat(120), 'x'.repeat(121), '中'.repeat(257), '😀'.repeat(65536)]) {
            const source = `/*${prefix}*/[a]`;
            doc.update(source);
            assert.equal(doc.render(), source);
            assert.equal(doc.references()[0].start, source.length - 3);
            assert.throws(() => doc.update(source + '\ud800'), TypeError);
            const change = [edit(source.length - 3, 3, '[😀]')];
            doc.applyEdits(change);
            const result = applyEdits(source, change);
            assert.equal(doc.render(), result);
            assert.equal(doc.references()[0].name, '😀');
            assert.throws(() => doc.applyEdits([edit(result.length - 2, 0, 'x')]), RangeError);
            assert.equal(doc.render(), result);
            // An empty batch forces the next render to use Rust's own buffer.
            doc.applyEdits([]);
            assert.equal(doc.render(), result);
        }
        doc.update('[a]');
        doc.applyEdits([edit(0, 3, '[b]'), edit(0, 0, '1+'), edit(0, 0, '2+')]);
        doc.applyEdits([edit(4, 3, '[c]')]);
        assert.equal(doc.render(), '1+2+[c]');
        doc.applyEdits([edit(0, 7, '')]);
        assert.equal(doc.render(), '');
    } finally { doc.free(); }
});
