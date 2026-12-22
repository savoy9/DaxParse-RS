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
        assert.deepEqual([...doc.root.walk('ReferenceUse')].map(r => r.span),
            doc.references().map(({start, length}) => ({start, length})));
        assert.equal([...doc.root.tokens()].flatMap(t => [...t.leadingTrivia, t, ...t.trailingTrivia])
            .map(t => t.text).join(''), source);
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

test('point lookup agrees with detached facts, including skipped text and EOF', () => {
    for (const source of ['', '1 garbage', '/*😀*/[A]]b]\r\n', 'F(1,', 'A + B']) {
        const doc = new DaxDocument(source);
        for (let i = 0; i <= source.length; i++) {
            if (i && source.codePointAt(i - 1) > 0xffff) {
                assert.throws(() => doc.tokenAt(i), { code: 'InvalidRange' });
                continue;
            }
            const token = doc.tokenAt(i), parent = token.parent, old = doc.nodeAtUtf16(i);
            assert.deepEqual(token.facts, doc.syntaxFacts(i));
            assert.deepEqual({ kind: parent.kind, ...parent.span, fullStart: parent.fullSpan.start,
                fullLength: parent.fullSpan.length, containsDiagnostics: parent.containsDiagnostics,
                containsRecovery: parent.containsRecovery }, old);
        }
        doc.free();
    }
    const doc = new DaxDocument('/*😀*/[A]]b]');
    const [name] = doc.root.walk('Name', { name: 'a]B' });
    const parent = doc.tokenAt(6).parent, it = name.ancestors();
    assert.ok(it.next().value.sameNode(doc.root));
    doc.update('1 garbage');
    assert.ok(name.sameNode(parent));
    assert.throws(() => it.next(), { code: 'StaleRevision' });
    assert.throws(() => name.text, { code: 'StaleRevision' });
    assert.equal(doc.tokenAt(2).parent.ownerToken.kind, 'EndOfFileToken');
    const tokens = doc.root.tokens();
    const root = doc.root;
    for (const t of root.walk()) { doc.free(); break; }
    assert.throws(() => tokens.next(), { code: 'Disposed' });
    assert.throws(() => root.kind, { code: 'Disposed' });
});

test('typed call slots preserve recovery, names and contextual references', () => {
    for (const [source, states] of [['F()', []], ['F(1,,3)', ['Present', 'Omitted', 'Present']],
        ['F(1,', ['Present', 'Missing']], ['F(1+,2)', ['Recovered', 'Present']]]) {
        const doc = new DaxDocument(source);
        const [call] = doc.root.walk('CallExpression', { name: 'f' });
        assert.deepEqual([...call.arguments].map(s => s.state), states);
        assert.equal(call.arguments.at(states.length), undefined);
        doc.free();
    }
    const doc = new DaxDocument('DIVIDE([Net], T[X].[Date])');
    const [call] = doc.root.walk('CallExpression');
    assert.deepEqual([...call.arguments.at(0).expression.walk('ReferenceUse')].map(r => r.text), ['[Net]']);
    const [r] = doc.root.walk('ReferenceUse', { name: 'x' });
    assert.deepEqual([r.member.text, r.qualifier.text], ['[X]', 'T']);
    const [v] = doc.root.walk('VariationExpression');
    assert.deepEqual([...v.suffix.walk('ReferenceUse')], []);
    const slots = call.arguments;
    doc.update('-1 + 2 * 3 IN {5}');
    assert.throws(() => slots.at(0), { code: 'StaleRevision' });
    const [expr] = doc.root.walk('MembershipExpression');
    assert.equal(expr.left.right.operator.text, '*');
    doc.free();
});
