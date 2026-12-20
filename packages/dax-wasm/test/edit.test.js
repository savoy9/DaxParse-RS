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
            [edit(1, 2), edit(0, 3)], [edit(0, 4), edit(3)],
            [edit(2)], [edit(1, 1)], [edit(4, 1)], [edit(5)], [edit(-1)],
            [edit(2 ** 32)], [edit(0, 2 ** 32)], [edit(3, 0xffffffff)], [edit(0, 1.5)],
            [edit(NaN)], [edit(0, 0, '\ud800'), edit(0, 0, '\udc00')],
        ]) {
            assert.throws(() => applyEdits(src, edits), Error);
            assert.throws(() => doc.applyEdits(edits), Error);
            assert.equal(doc.render(), src);
        }
        assert.throws(() => doc.update('\udfff'), TypeError);
        doc.applyEdits([edit(1, 2, 'x')]);
        assert.equal(doc.render(), '"x"');
    } finally { doc.free(); }
});
