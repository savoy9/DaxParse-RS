import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { init, DaxDocument, formatDiagnostics, applyEditsInSpan, parse } from '@daxparse/wasm';
import { Cursor, DaxDocument as NativeDocument } from '../pkg/dax_wasm.js';

await init();

test('contextual query syntax retains typed controls and UTF-16 callee spans', () => {
    const source = 'DEFINE TABLE V=T WITH VISUAL SHAPE AXIS rows GROUP [X] DENSIFY "d" VAR a=1 ' +
        'EVALUATE /*😀*/ T.DIST.2T(VAR.S(T[X]), columns ROWS, ASC blanks LAST)';
    const doc = new DaxDocument(source, {sourceKind: 'Query', strict: true});
    try {
        assert.equal(parse(source, {sourceKind: 'Query'}).valid, true);
        const [table] = doc.root.walk('TableDefinition');
        assert.equal(table.shape.densify.expression.text, '"d"');
        const [axes] = doc.root.walk('AxisPair');
        const [sort] = doc.root.walk('SortDirection');
        assert.equal(axes.rowsFirst, false);
        assert.equal(sort.descending, false);
        assert.equal(sort.blanksFirst, false);
        const [call] = doc.root.walk('CallExpression', {name: 'T.DIST.2T'});
        assert.deepEqual(call.callee.span, {start: source.indexOf('T.DIST'), length: 9});
        assert.ok(call.arguments.at(1).expression.sameNode(axes));
        assert.deepEqual(doc.references().map(r => r.name), ['T', 'X', 'T.DIST.2T', 'VAR.S', 'X']);
    } finally { doc.free(); }
});

test('optional query and parameter getters close native cursors before returning', t => {
    const created = t.mock.method(NativeDocument.prototype, 'cursor');
    const freed = t.mock.method(Cursor.prototype, 'free');
    const doc = new DaxDocument('DEFINE FUNCTION F = (x: INT64 = 1) => x EVALUATE F(1) ORDER BY [x] START AT 1',
        {sourceKind: 'Query'});
    try {
        const [query] = doc.root.walk('QueryCompilationUnit');
        const [fn] = query.define.definitions;
        assert.equal(fn.body.parameters.at(0).defaultValue.text, '1');
        const [evaluation] = query.evaluations;
        assert.ok(evaluation.orderBy && evaluation.startAt);
        assert.equal(evaluation.shape, undefined);
        assert.equal(freed.mock.callCount(), created.mock.callCount());
    } finally { doc.free(); }
});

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
    assert.throws(() => new DaxDocument('1', {maxDepth: '1'}), {name:'TypeError', code:'InvalidOptions'});
    const broken = new DaxDocument('..Foo()');
    assert.equal([...broken.root.walk('CallExpression', {name:'Foo'})].length, 0);
    assert.equal([...broken.root.walk('CallExpression', {name:'..foo'})].length, 1);
    broken.free();
    for (const [source, states] of [['F()', []], ['F(1,,3)', ['Present', 'Omitted', 'Present']],
        ['F(1 2,3)', ['Recovered', 'Present']], ['F(1 2)', ['Recovered']],
        ['F(1 2', ['Recovered']], ['F(1 2,3', ['Recovered', 'Present']],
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

test('declarations retain lexical context, and dotted calls are not bound', () => {
    const doc = new DaxDocument('DEFINE VAR x = 1 EVALUATE F(2 * VAR x = x RETURN x + 1, x)', {sourceKind: 'Query'});
    const [call] = doc.root.walk('CallExpression');
    const refs = [...call.walk('ReferenceUse', {name: 'X'})];
    assert.equal(refs.length, 3);
    assert.ok(refs[0].declaration.sameNode(refs[2].declaration));
    assert.ok(!refs[0].declaration.sameNode(refs[1].declaration));
    doc.update('DEFINE FUNCTION My.F = (x: INT64 = 1) => x + @p EVALUATE My.F(2)');
    const [f] = doc.root.walk('FunctionDefinition', {name: 'my.f'});
    const p = f.body.parameters.at(0);
    assert.equal(p.defaultValue.text, '1');
    assert.equal([...p.hints][0].text, 'INT64');
    const [x, external, fn] = doc.root.walk('ReferenceUse');
    assert.ok(x.declaration.sameNode(p));
    assert.equal(external.referenceKind, 'Parameter');
    assert.equal(fn.name, 'My.F');
    assert.equal(fn.declaration, undefined);
    doc.free();
});

test('query clauses and constructor elements do not flatten nested syntax', () => {
    const doc = new DaxDocument('EVALUATE {(1,2), (3,4)} ORDER BY [x] DESC START AT 1 EVALUATE {{5}}',
        {sourceKind: 'Query'});
    const [query] = doc.root.walk('QueryCompilationUnit');
    const [a, b] = query.evaluations;
    assert.equal(a.table.elements.length, 2);
    assert.equal(a.table.elements.at(1).elements.at(0).text, '3');
    assert.equal([...a.orderBy.items][0].direction.text, 'DESC');
    assert.equal([...a.startAt.expressions][0].text, '1');
    assert.equal(b.table.elements.at(0).text, '{5}');
    assert.equal(b.orderBy, undefined);
    doc.update('DEFINE VAR x=1 WITH VISUAL SHAPE AXIS 0 GROUP [a] EVALUATE {x} garbage EVALUATE {2}');
    const [mixed] = doc.root.walk('QueryCompilationUnit');
    assert.deepEqual([...mixed.statements].map(n => n.text), ['EVALUATE {x}', 'garbage', 'EVALUATE {2}']);
    doc.free();
});

test('splices reserve only their lists', () => {
    const doc = new DaxDocument('F()+G()');
    const [f, g] = [...doc.root.walk('CallExpression')].map((c, i) => c.arguments.splice(0, 0, [String(i + 1)]));
    const insert = (start, replacement) => ({start, length: 0, replacement});
    assert.throws(() => doc.applyEdits([g, insert(2, '3'), f]), {code: 'Conflict'});
    doc.applyEdits([g, insert(3, ' '), insert(2, ''), f, insert(1, ' ')]);
    assert.equal(doc.source, 'F (1) +G(2)');
    doc.update('F("😀")');
    const [call] = doc.root.walk('CallExpression');
    const splice = call.arguments.splice(0, 0, ['1']);
    for (const [start, length] of [[2, 99], [4, 0], [2, 2]]) {
        assert.throws(() => doc.applyEdits([splice, {start, length, replacement:'x'}]), {code:'InvalidRange'});
    }
    assert.equal(doc.source, 'F("😀")');
    doc.free();
});

test('guarded splice matrix', () => {
    const rows = readFileSync(new URL('../../../fixtures/splices.tsv', import.meta.url), 'utf8');
    for (const line of rows.trim().split(/\r?\n/)) {
        const [source, start, count, items, expected] = line.split('\t');
        const doc = new DaxDocument(source);
        const [call] = doc.root.walk('CallExpression');
        const change = () => call.arguments.splice(+start, +count, items ? items.split('|') : []);
        if (expected.startsWith('F(')) {
            doc.applyEdits([change()]);
            assert.equal(doc.source, expected);
        } else assert.throws(change, {code: expected});
        doc.free();
    }
});

test('transaction identity, conflicts, no-ops and selected rendering', () => {
    const doc = new DaxDocument('DIVIDE([Net], [Units], /* keep */ 0)');
    const [call] = doc.root.walk('CallExpression');
    const edit = call.arguments.at(2).expression.replaceWith('BLANK()');
    const fork = doc.snapshot();
    assert.throws(() => fork.applyEdits([edit]), {code:'ForeignDocument'});
    fork.free();
    doc.applyEdits([edit]);
    assert.equal(doc.source, 'DIVIDE([Net], [Units], /* keep */ BLANK())');
    const raw = (start, replacement) => ({start, length: 0, replacement});
    assert.throws(() => doc.applyEdits([raw(0, '+'), edit]), {code:'StaleRevision'});
    assert.equal(doc.revision, 1);
    doc.update('F(1,,3)');
    const [f] = doc.root.walk('CallExpression');
    const a = f.arguments;
    assert.throws(() => doc.applyEdits([a.splice(0, 1, []), a.splice(2, 1, [])]), {code:'Conflict'});
    doc.applyEdits([a.splice(1, 0, []), raw(3, '')]);
    doc.applyEdits([a.at(0).replaceWith(a.at(2).text), raw(2, '+'), raw(2, '-')]);
    assert.equal(doc.source, 'F(+-3,,3)');
    doc.applyEdits([doc.root.replaceWith('F(')]);
    assert.equal(doc.valid(), false);
    assert.deepEqual(doc.diagnostics(), parse('F(').diagnostics);
    doc.free();
    const edits = [raw(1, 'L'), raw(2, 'R')];
    assert.deepEqual(['Neither', 'Start', 'End', 'Both'].map(p =>
        applyEditsInSpan('abc', {start: 1, length: 1}, edits, p)), ['b', 'Lb', 'bR', 'LbR']);
    assert.equal(applyEditsInSpan('abc', {start: 1, length: 0}, edits, 'Both'), 'L');
});
