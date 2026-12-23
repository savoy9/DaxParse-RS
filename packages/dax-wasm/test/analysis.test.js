import assert from 'node:assert/strict';
import test from 'node:test';
import { init, DaxDocument } from '@daxparse/wasm';
import { readFileSync } from 'node:fs';
await init();

const fixture = name => readFileSync(new URL(`../../../fixtures/${name}.tsv`, import.meta.url), 'utf8').trim().split(/\r?\n/);

test('shared ownership', () => {
    for (const line of fixture('analysis')) {
        const [sourceKind, source, expected] = line.split('\t');
        const doc = new DaxDocument(source, {sourceKind}), a = doc.analysis();
        const ids = [...a.outputs(), ...a.declarations()].map(r => r.id);
        const uses = a.occurrences();
        const edges = uses.map(u => `${ids.indexOf(u.owner)}:${u.target ? ids.indexOf(u.target) : u.ambiguous ? '?' : '-'}`);
        assert.equal(edges.join(' '), expected, source);
        if (source.includes('😀')) {
            assert.equal(uses[0].start, 7);
            assert.equal(uses[0].qualifier, "O'Brien");
        }
        doc.free();
    }
});

test('visibility at the destination', () => {
    const doc = new DaxDocument('VAR x=1 RETURN TOPN(3, VAR x=x RETURN F(x), x)'), fork = doc.snapshot();
    const a = doc.analysis(), [outer, inner] = a.declarations();
    const [top, f] = doc.root.walk('CallExpression');
    assert.equal(inner.shadowed, outer.id);
    assert.deepEqual(a.visible(top), [outer.id]);
    assert.deepEqual(a.visible(f), [inner.id]);
    assert.equal(a.traverse(f, 'parents').edges[0].target, inner.id);
    assert.equal(a.traverse(f).maxChain, 1);
    assert.throws(() => a.visible(fork.root), {code: 'ForeignDocument'});
    doc.update('1');
    assert.throws(() => doc.analysis().visible(top), {code: 'StaleRevision'});
    doc.free();
    fork.free();
});

test('traversal rejects invalid direction options without coercion', () => {
    const doc = new DaxDocument('VAR a=1 RETURN a');
    try {
        const a = doc.analysis(), root = doc.root;
        for (const [direction, name] of [['up', 'RangeError'], [42, 'TypeError'], [['above'], 'TypeError']]) {
            assert.throws(() => a.traverse(root, direction), {
                name, code: 'InvalidOptions', message: /parents, children, above, below, full/,
            });
        }
        assert.deepEqual(a.traverse(root), a.traverse(root, 'above'));
    } finally { doc.free(); }
});

test('shared graph cases', () => {
    for (const line of fixture('graph')) {
        const [sourceKind, source, chain, ...counts] = line.split('\t');
        const doc = new DaxDocument(source, {sourceKind}), g = doc.analysis().graph();
        assert.equal(g.maxChain, chain === '-' ? undefined : Number(chain));
        assert.deepEqual([g.reachable.length, g.cycles.length, g.edges.length], counts.map(Number));
        if (source.includes('a+a+a')) assert.deepEqual(g.edges[0].sites, [0,1,2]);
        doc.free();
    }
});

test('shared structural counts', () => {
    for (const line of fixture('metrics')) {
        const [sourceKind, source, expected] = line.split('\t');
        const doc = new DaxDocument(source, {sourceKind});
        const {calls, maxCallDepth, maxExpressionDepth, argumentSlots, supplied, omitted,
            references, variables, maxScopeDepth} = doc.analysis().metrics();
        assert.equal([calls, maxCallDepth, maxExpressionDepth, argumentSlots, supplied, omitted,
            references, variables, maxScopeDepth].join(' '), expected, source);
        doc.free();
    }
});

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
