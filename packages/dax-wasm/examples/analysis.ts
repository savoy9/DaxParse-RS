import { init, DaxDocument } from '@daxparse/wasm';

await init();
const source = '/* totals */ DEFINE VAR a=1 VAR b=a+a EVALUATE TOPN(3, {b}) EVALUATE {a}';
const doc = new DaxDocument(source, {sourceKind: 'Query'});
try {
    const [token] = doc.root.tokens();
    const [comment] = token.leadingTrivia;
    if (comment.text !== '/* totals */') throw new Error('Expected leading comment');
    const analysis = doc.analysis();
    if (!analysis) throw new Error('Empty query');
    const [top] = doc.root.walk('CallExpression', {name: 'TOPN'});
    const [first] = doc.root.walk('EvaluateStatement');
    const [a] = analysis.declarations();
    const sites = analysis.occurrences().filter(u => u.target === a.id);
    if (analysis.visible(top).length !== 2 || analysis.traverse(first).maxChain !== 1 ||
        sites.length !== 3 || analysis.metrics().calls !== 1) throw new Error('Unexpected query facts');
    console.log(sites, analysis.graph().edges);
} finally {
    doc.free();
}
