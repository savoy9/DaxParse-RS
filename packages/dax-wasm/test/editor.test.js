import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {init, DaxDocument} from '@daxparse/wasm';

await init();
test('rename inventory', () => {
    for (const [sourceKind, marked, name, expected] of cases('rename')) {
        const d = new DaxDocument(marked.replace('|',''), {sourceKind});
        try {
            const result = d.cursor(marked.indexOf('|')).rename(name);
            if (expected.startsWith('!')) assert.equal(result.reason, expected.slice(1));
            else {
                result.apply(d);
                assert.equal(d.source, expected);
                assert.throws(() => result.apply(d), {code: 'StaleRevision'});
            }
        } finally { d.free(); }
    }
});
test('verified corrections', () => {
    for (const [sourceKind, source, i, expected] of cases('corrections')) {
        const d = new DaxDocument(source, {sourceKind});
        const other = d.snapshot();
        try {
            const p = d.correction(Number(i));
            assert.equal(d.source, source);
            if (expected === '-') assert.ok(p.reason, source);
            else {
                assert.equal(p.changes.length, 1);
                assert.throws(() => p.apply(other), {code: 'ForeignDocument'});
                p.apply(d);
                assert.equal(d.source, expected);
                assert.throws(() => p.apply(d), {code: 'StaleRevision'});
            }
        } finally { d.free(); other.free(); }
    }
});
test('explanation evidence', () => {
    for (const [source, i, hint, group] of cases('explain')) {
        const d = new DaxDocument(source);
        try {
            const original = d.diagnostics();
            assert.ok(d.explain(Number(i)).hint.includes(hint));
            assert.deepEqual(d.explain(Number(i)).grouped, []);
            assert.equal(d.explain(Number(i), true).grouped.join(','), group.replace('-',''));
            assert.deepEqual(original, d.diagnostics());
        } finally { d.free(); }
    }
});
test('local navigation', () => {
    for (const [sourceKind, marked, names, resolution, count, status] of cases('scope')) {
        const d = new DaxDocument(marked.replace('|',''), {sourceKind});
        try {
            const c = d.cursor(marked.indexOf('|'));
            assert.equal(c.visible().value.map(s => d.source.slice(s.start,s.start+s.length)).join(','), names.replace('-',''));
            assert.equal(c.definition().value.kind, resolution);
            assert.equal(c.references().value.length, Number(count));
            assert.equal(c.references().confidence, status);
        } finally { d.free(); }
    }
});
test('grammar', () => {
    for (const [sourceKind, marked, end, required, excluded, depth = '256', equals, confidence] of cases('grammar')) {
        const doc = new DaxDocument(marked.replace('|', ''), {sourceKind, maxDepth: Number(depth), allowLeadingEquals: equals === 'true'});
        try {
            const result = doc.cursor(marked.indexOf('|')).expectations();
            if (confidence) assert.equal(result.confidence, confidence, marked);
            const fact = result.value;
            const choices = fact.items.map(e => e.spelling ?? e.role);
            assert.equal(fact.canTerminate, end === '1');
            for (const word of required.split(' ')) if (word !== '-') assert.ok(choices.includes(word), marked);
            assert.ok(!choices.includes(excluded));
        } finally { doc.free(); }
    }
});
function cases(name) {
    return readFileSync(new URL(`../../../fixtures/editor-${name}.tsv`, import.meta.url), 'utf8')
        .trimEnd().split(/\r?\n/).map(line => line.replaceAll('\\r\\n', '\r\n').split('\t'));
}

test('caret gaps', () => {
    const expression = new DaxDocument('');
    const query = new DaxDocument('', {sourceKind: 'Query'});
    try {
        for (const [marked, confidence, expected, kind] of cases('calls')) {
            const doc = kind === 'Query' ? query : expression;
            const source = marked.replace('|', '');
            doc.update(source);
            const c = doc.cursor(marked.indexOf('|'));
            const result = c.calls();
            assert.equal(result.confidence, confidence);
            const rows = result.value.map(({callee: {start, length}, position, slot}) =>
                `${source.slice(start, start+length)}:${position}:${slot ?? '-'}`);
            assert.equal(rows.join(',') || '-', expected);
            for (let i = 0; i <= source.length; i++) {
                if (source.codePointAt(i-1) > 0xffff) assert.throws(() => doc.cursor(i), {code: 'InvalidRange'});
                else doc.cursor(i).neighbors();
            }
            doc.update(source);
            assert.throws(() => c.calls(), {code: 'StaleRevision'});
        }
    } finally { expression.free(); query.free(); }
});
