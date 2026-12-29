/// <reference lib="esnext.disposable" preserve="true" />
import initialize, * as wasm from '../pkg/dax_wasm.js';

let memory: WebAssembly.Memory;

/** Load the bundled module once, or provide the WASM bytes directly. */
export async function init(bytes?: Uint8Array | ArrayBuffer): Promise<void> {
    const module = await initialize({ module_or_path: bytes ?? new URL('../pkg/dax_wasm_bg.wasm', import.meta.url) });
    memory = module.memory;
}

const kinds = [
    'Expression', 'Measure', 'CalculatedColumn', 'CalculatedTable', 'CalculationItem',
    'FormatStringExpression', 'RowLevelSecurity', 'DetailRows', 'DataCoverage', 'UdfBody',
    'Query', 'VisualCalculation', 'FormulaDefinition',
] as const;
export type SourceKind = typeof kinds[number];
export interface ParseOptions {
    sourceKind?: SourceKind;
    allowLeadingEquals?: boolean;
    maxDepth?: number;
}
export interface FormatOptions {
    lineWidth?: number;
    compactParentheses?: boolean;
    leadingCommas?: boolean;
    /** Preferred spellings, not a catalog used to validate calls. */
    knownFunctions?: readonly string[];
}
/** Zero-based UTF-16 code units in the original buffer. */
export interface Span { start: number; length: number }
export interface TextEdit extends Span { replacement: string }
export interface Diagnostic extends Span {
    code: string;
    severity: 'Hidden' | 'Info' | 'Warning' | 'Error';
    /** One-based line and UTF-16 column. */
    line: number;
    column: number;
}
export interface DiagnosticDefault {
    code: string;
    severity: Diagnostic['severity'];
    message: string;
}
export interface FormattedDiagnostic extends Diagnostic, DiagnosticDefault {
    /** One-based, exclusive end position. */
    endLine: number;
    endColumn: number;
    /** Absolute UTF-16 start, with a highlight relative to the excerpt text. */
    excerpt: { start: number; text: string; highlight: Span } | null;
}
export interface ParseResult { valid: boolean; diagnostics: Diagnostic[] }
export interface Reference extends Span {
    kind: 'Table' | 'Column' | 'Measure' | 'Function' | 'Variable' | 'Parameter';
    name: string;
    qualifier?: string;
}
export interface SyntaxNode extends Span {
    kind: string;
    fullStart: number;
    fullLength: number;
    containsDiagnostics: boolean;
    containsRecovery: boolean;
}
export interface Directive extends Span { text: string }
export interface Token extends Span {
    kind: string;
    kindId: number;
    isTerminated: boolean;
    isTerminalRecovery: boolean;
    valueText: string;
}
export interface LexResult { tokens: Token[]; diagnostics: Diagnostic[] }
export interface SyntaxFacts extends Token {
    isKeyword: boolean;
    isIdentifier: boolean;
    isLiteral: boolean;
    isBinaryOperator: boolean;
    isPrefixUnaryOperator: boolean;
    isRightAssociative: boolean;
    binaryPrecedence: number;
}

// wire.rs: read synchronously after the call (which may grow memory).
// Neither the scratch view nor a pointer into it may escape to a caller.
const decoder = new TextDecoder('utf-8', { ignoreBOM: true });
const labels = new Map<number, string>();
const refKinds: Reference['kind'][] = ['Table', 'Column', 'Measure', 'Function', 'Variable', 'Parameter'];
const severities: Diagnostic['severity'][] = ['Hidden', 'Info', 'Warning', 'Error'];
const header = 3, tokenWords = 8;

// A document writes every reply to one buffer, so repeated calls share a view.
// Growing memory detaches it, which resets its offset to 0.
let scratch = new Uint32Array();
function reply(ptr: number): Uint32Array {
    return scratch.byteOffset === ptr ? scratch : scratch = new Uint32Array(memory.buffer, ptr);
}

function payload(w: Uint32Array): string {
    return w[2] ? decoder.decode(new Uint8Array(w.buffer, w[1], w[2])) : '';
}

// Only immutable ASCII labels point into the module's static data.
function label(ptr: number, length: number): string {
    let value = labels.get(ptr);
    if (value?.length !== length) {
        value = decoder.decode(new Uint8Array(memory.buffer, ptr, length));
        labels.set(ptr, value);
    }
    return value;
}

function diagnostics(w: Uint32Array, i: number): Diagnostic[] {
    const result: Diagnostic[] = [];
    for (; i < w[0]; i += 7) {
        result.push({
            start: w[i], length: w[i + 1], code: label(w[i + 2], w[i + 3]),
            severity: severities[w[i + 4]], line: w[i + 5], column: w[i + 6],
        });
    }
    return result;
}

/** A detached snapshot of the parser's English diagnostic defaults. */
export function diagnosticCatalog(): DiagnosticDefault[] {
    if (!memory) throw new Error('Call await init() before using DAX');
    const w = reply(wasm.diagnostic_catalog());
    const result: DiagnosticDefault[] = [];
    for (let i = header; i < w[0]; i += 5) {
        result.push({
            code: label(w[i], w[i + 1]), severity: severities[w[i + 2]],
            message: label(w[i + 3], w[i + 4]),
        });
    }
    return result;
}

let defaults: Map<string, DiagnosticDefault> | undefined;

/** Enrich diagnostics from parse, lex or a document using the same source revision. */
export function formatDiagnostics(
    source: string, issues: readonly Diagnostic[], { includeExcerpt = false } = {},
): FormattedDiagnostic[] {
    text(source);
    if (!Array.isArray(issues)) throw new TypeError('Expected an array of diagnostics');
    if (typeof includeExcerpt !== 'boolean') throw new TypeError('Expected a boolean');
    if (!issues.length) return [];
    const catalog = defaults ??= new Map(diagnosticCatalog().map(d => [d.code, d]));
    const spans = new Uint32Array(issues.length * 2);
    const entries: DiagnosticDefault[] = [];
    for (const { code, severity, start, length } of issues) {
        const entry = catalog.get(code);
        if (!entry || entry.severity !== severity) throw new RangeError('Unknown diagnostic code or severity');
        spans[2 * entries.length] = unit(start);
        spans[2 * entries.length + 1] = unit(length);
        entries.push(entry);
    }
    const locations = checked(() => wasm.diagnostic_locations(source, spans, includeExcerpt));
    return entries.map((entry, i) => {
        const start = spans[2 * i], length = spans[2 * i + 1];
        const j = i * (includeExcerpt ? 6 : 4);
        const left = locations[j + 4], right = locations[j + 5];
        return {
            ...entry, start, length, line: locations[j], column: locations[j + 1],
            endLine: locations[j + 2], endColumn: locations[j + 3],
            excerpt: includeExcerpt ? {
                start: left, text: source.slice(left, right),
                highlight: { start: start - left, length: Math.min(length, right - start) },
            } : null,
        };
    });
}

function token(w: Uint32Array, i: number, valueText: string): Token {
    return {
        start: w[i], length: w[i + 1], kind: label(w[i + 2], w[i + 3]), kindId: w[i + 4],
        isTerminated: !!w[i + 5], isTerminalRecovery: !!w[i + 6], valueText,
    };
}

function facts(w: Uint32Array): SyntaxFacts {
    const i = header + tokenWords;
    return {
        ...token(w, header, payload(w)),
        isKeyword: !!w[i], isIdentifier: !!w[i + 1], isLiteral: !!w[i + 2],
        isBinaryOperator: !!w[i + 3], isPrefixUnaryOperator: !!w[i + 4],
        isRightAssociative: !!w[i + 5], binaryPrecedence: w[i + 6],
    };
}

const wellFormed = typeof String.prototype.isWellFormed === 'function'
    ? (value: string) => value.isWellFormed()
    : (value: string) => !/[\uD800-\uDFFF]/u.test(value);

function text(value: string): string {
    if (!memory) throw new Error('Call await init() before using DAX');
    // TextEncoder silently replaces lone surrogates, breaking lossless editing.
    if (typeof value !== 'string' || !wellFormed(value)) {
        throw coded(new TypeError('Expected a well-formed UTF-16 string'), 'InvalidInput');
    }

    return value;
}

function coded(error: Error, code: string): Error {
    return Object.assign(error, { code });
}

function unit(value: number): number {
    if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) {
        throw coded(new RangeError('Expected an unsigned 32-bit UTF-16 offset or length'), 'InvalidRange');
    }
    return value;
}

// wasm-bindgen throws Rust Result::Err(String) as a JS string.
function checked<T>(operation: () => T): T {
    try { return operation(); } catch (error) {
        if (typeof error === 'string') throw coded(new RangeError(error),
            error === 'overlapping edits' ? 'Conflict' :
            ['UnsupportedSplice', 'UnsupportedSyntax', 'InvalidOptions', 'LimitExceeded'].includes(error) ? error : 'InvalidRange');
        throw error;
    }
}

let proposal: (doc: DaxDocument, raw: TextEdit, guard?: Span) => Edit;
let unpack: (edit: Edit, doc?: DaxDocument) => [TextEdit, Span | undefined];

class Edit {
    readonly #owner: DaxDocument;
    readonly #revision: number;
    readonly #raw: TextEdit;
    readonly #guard?: Span;
    private constructor(owner: DaxDocument, raw: TextEdit, guard?: Span) {
        this.#owner = owner;
        this.#revision = owner.revision;
        this.#raw = raw;
        this.#guard = guard;
    }
    static {
        proposal = (doc, raw, guard) => new Edit(doc, raw, guard);
        unpack = (edit, doc) => {
            if (!doc) throw coded(new TypeError('Expected raw edits'), 'InvalidInput');
            if (edit.#owner !== doc) throw coded(new Error('Foreign document'), 'ForeignDocument');
            if (edit.#revision !== doc.revision) throw coded(new Error('Stale edit'), 'StaleRevision');
            return [edit.#raw, edit.#guard];
        };
    }
}

export type { Edit };

function checkPosition(source: string, offset: number): void {
    if (offset > source.length || (offset && source.codePointAt(offset - 1)! > 0xffff)) {
        throw coded(new RangeError('Invalid UTF-16 position'), 'InvalidRange');
    }
}

function pack(edits: readonly (TextEdit | Edit)[], single?: Uint32Array, doc?: DaxDocument): [Uint32Array, string] {
    if (!Array.isArray(edits)) throw coded(new TypeError('Expected an array of edits'), 'InvalidInput');
    const count = edits.length;
    const ranges = count === 1 && single ? single : new Uint32Array(3 * count);
    let replacements = '';
    let guards: Map<number, Span> | undefined;
    for (let i = 0; i < count; i++) {
        let raw = edits[i];
        if (raw instanceof Edit) {
            const [patch, guard] = unpack(raw, doc);
            if (guard && (patch.length || patch.replacement)) (guards ??= new Map()).set(i, guard);
            raw = patch;
        }
        if (!raw || typeof raw !== 'object') throw coded(new TypeError('Expected an edit'), 'InvalidInput');
        const { start, length, replacement } = raw;
        ranges[3 * i] = unit(start);
        ranges[3 * i + 1] = unit(length);
        replacements += text(replacement);
        ranges[3 * i + 2] = unit(replacements.length);
    }
    if (doc && guards && count > 1) {
        const source = doc.source;
        const spans: Span[] = [];
        for (let i = 0; i < count; i++) {
            const j = 3 * i, start = ranges[j], length = ranges[j + 1];
            checkPosition(source, start);
            if (length) checkPosition(source, start + length);
            if (!length && ranges[j + 2] === (i ? ranges[j - 1] : 0)) continue;
            spans.push(guards.get(i) ?? {start, length});
        }
        spans.sort((a, b) => a.start - b.start || a.length - b.length);
        for (let i = 1; i < spans.length; i++) {
            const prev = spans[i - 1];
            if (prev.start + prev.length > spans[i].start) {
                throw coded(new RangeError('Overlapping edits or spliced lists'), 'Conflict');
            }
        }
    }
    return [ranges, replacements];
}

export function applyEdits(source: string, edits: readonly TextEdit[]): string {
    const [ranges, replacements] = pack(edits);
    return checked(() => wasm.apply_edits(text(source), ranges, replacements));
}

export function applyEditsInSpan(source: string, span: Span, edits: readonly TextEdit[],
                                 ownership: 'Neither' | 'Start' | 'End' | 'Both'): string {
    if (!span || typeof span !== 'object') throw coded(new TypeError('Expected a span'), 'InvalidRange');
    const policy = ['Neither', 'Start', 'End', 'Both'].indexOf(ownership);
    if (policy < 0) throw coded(new RangeError('Invalid insertion ownership'), 'InvalidOptions');
    const [ranges, replacements] = pack(edits);
    return checked(() => wasm.apply_edits_in_span(text(source), unit(span.start), unit(span.length),
        ranges, replacements, policy));
}

function parseArgs(source: string, {
    sourceKind = 'Expression', allowLeadingEquals = false, maxDepth = 256,
}: ParseOptions = {}, owning = false) {
    if (owning && (typeof sourceKind !== 'string' || typeof maxDepth !== 'number')) {
        throw coded(new TypeError('Expected a string source kind and numeric depth'), 'InvalidOptions');
    }
    const kind = kinds.indexOf(sourceKind);
    if (kind < 0) throw coded(new RangeError('Unknown DAX source kind'), 'InvalidOptions');
    if (!Number.isInteger(maxDepth) || maxDepth < 0 || maxDepth > 256) {
        throw coded(new RangeError('maxDepth must be an integer in 0..256'), 'InvalidOptions');
    }
    if (typeof allowLeadingEquals !== 'boolean') throw coded(new TypeError('Expected a boolean'), 'InvalidOptions');
    return [text(source), kind, allowLeadingEquals, maxDepth] as const;
}

let native: (doc: DaxDocument) => wasm.DaxDocument;

export class DaxDocument {
    static { native = doc => doc.#doc; }
    #handle?: wasm.DaxDocument;
    #singleEdit?: Uint32Array;
    #source?: string;
    #revision = 0;
    readonly #options: Readonly<Required<ParseOptions>>;

    constructor(source: string, options: ParseOptions & { strict?: boolean } = {}) {
        if (!options || typeof options !== 'object' || Array.isArray(options)) {
            throw coded(new TypeError('Expected document options'), 'InvalidOptions');
        }
        const { strict = false } = options;
        if (typeof strict !== 'boolean') throw coded(new TypeError('Expected a boolean'), 'InvalidOptions');
        const args = parseArgs(source, options, true);
        this.#options = Object.freeze({ sourceKind: kinds[args[1]], allowLeadingEquals: args[2], maxDepth: args[3] });
        this.#handle = new wasm.DaxDocument(...args);
        this.#source = source;
        if (strict && !this.#handle.valid()) {
            try {
                throw Object.assign(new SyntaxError('DAX contains syntax errors'), {
                    code: 'SyntaxRejected', diagnostics: this.diagnostics(),
                });
            } finally { this.free(); }
        }
    }

    get #doc(): wasm.DaxDocument {
        if (!this.#handle) throw coded(new Error('DaxDocument has been freed'), 'Disposed');
        return this.#handle;
    }
    get revision(): number { this.#doc; return this.#revision; }
    get options(): Readonly<Required<ParseOptions>> { this.#doc; return this.#options; }
    get source(): string { return this.#source ??= this.#doc.render(); }
    get root(): NodeView { return nodeView(this, this.#doc.root()); }
    tokenAt(offset: number): TokenView {
        return tokenView(this, checked(() => this.#doc.point(unit(offset))));
    }
    cursor(offset: number): Cursor {
        checkPosition(this.source, unit(offset));
        return new Cursor(this, offset);
    }
    explain(index: number, group = false): Explanation {
        if (typeof group !== 'boolean') throw coded(new TypeError('Expected a boolean'), 'InvalidOptions');
        const w = checked(() => this.#doc.explain(unit(index), group));
        const end = 6 + Number(w[5]);
        return {hint: w[0], observed: {start: Number(w[1]), length: Number(w[2])},
            related: Number(w[4]) ? {start: Number(w[3]), length: Number(w[4])} : undefined,
            grouped: w.slice(6, end).map(Number), expected: expectedWords(w.slice(end))};
    }
    correction(index: number): Proposal | Refusal {
        return decision(this, checked(() => this.#doc.correction(unit(index))));
    }
    snapshot(): DaxDocument { return new DaxDocument(this.source, this.#options); }
    #checkRevision(): void {
        if (this.#revision === Number.MAX_SAFE_INTEGER) {
            throw coded(new RangeError('Revision limit exceeded'), 'LimitExceeded');
        }
    }
    free(): void {
        this.#handle?.free();
        this.#handle = undefined;
        this.#source = undefined;
    }
    update(source: string): void {
        this.#checkRevision();
        this.#doc.update(text(source));
        this.#source = source;
        this.#revision++;
    }
    applyEdits(edits: readonly (TextEdit | Edit)[]): void {
        const revision = this.revision;
        const [ranges, replacements] = pack(edits, this.#singleEdit, this);
        if (revision !== this.revision) throw coded(new Error('Stale edit batch'), 'StaleRevision');
        if (!replacements.length && (ranges.length === 3 ? !ranges[1] :
            !ranges.some((n, i) => i % 3 === 1 && n !== 0))) {
            const source = this.source;
            for (let i = 0; i < ranges.length; i += 3) {
                checkPosition(source, ranges[i]);
            }
            return;
        }
        this.#checkRevision();
        if (ranges.length === 3) this.#singleEdit = ranges;
        checked(() => this.#doc.apply_edits(ranges, replacements));
        this.#revision++;
        // Use only validated, packed values. Let Rust resolve batch ordering.
        const source = this.#source;
        this.#source = undefined;
        if (ranges.length === 3 && source !== undefined) {
            this.#source = source.slice(0, ranges[0]) + replacements + source.slice(ranges[0] + ranges[1]);
        }
    }
    render(): string { return this.#source ??= this.#doc.render(); }
    /** Return checked DAX without changing this revision or its live views. */
    format(options: FormatOptions = {}): string {
        const revision = this.revision;
        if (!options || typeof options !== 'object' || Array.isArray(options)) {
            throw coded(new TypeError('Expected formatting options'), 'InvalidOptions');
        }
        const { lineWidth = 100, compactParentheses = false, leadingCommas = false, knownFunctions = [] } = options;
        if (!Number.isInteger(lineWidth) || lineWidth < 0 || lineWidth > 0xffffffff) {
            throw coded(new RangeError('Expected an unsigned 32-bit line width'), 'InvalidOptions');
        }
        if (typeof compactParentheses !== 'boolean' || typeof leadingCommas !== 'boolean') {
            throw coded(new TypeError('Expected boolean formatting switches'), 'InvalidOptions');
        }
        if (!Array.isArray(knownFunctions)) {
            throw coded(new TypeError('Expected an array of function names'), 'InvalidInput');
        }
        const names = Array.from(knownFunctions, text);
        if (revision !== this.revision) throw coded(new Error('Stale document'), 'StaleRevision');
        try {
            return this.#doc.format(lineWidth, compactParentheses, leadingCommas, names);
        } catch (error) {
            if (error === 'SyntaxRejected') {
                throw Object.assign(new SyntaxError('DAX contains syntax errors'), {
                    code: error, diagnostics: this.diagnostics(),
                });
            }
            if (error === 'FormatValidationFailed') {
                throw coded(new Error('Formatted DAX failed round-trip validation'), error);
            }
            throw error;
        }
    }
    valid(): boolean { return this.#doc.valid(); }
    diagnostics(): Diagnostic[] { return diagnostics(reply(this.#doc.diagnostics()), header); }
    references(): Reference[] { return readReferences(this.#doc); }
    analysis(): Analysis | undefined {
        switch (this.#doc.analysis_status()) {
            case 0: return undefined;
            case 1: return new Analysis(this);
            default: throw Object.assign(new SyntaxError('DAX contains syntax errors'), {
                code: 'SyntaxRejected', diagnostics: this.diagnostics(),
            });
        }
    }
    nodeAtUtf16(offset: number): SyntaxNode {
        const w = reply(checked(() => this.#doc.node_at_utf16(unit(offset))));
        return {
            start: w[3], length: w[4], kind: label(w[5], w[6]), fullStart: w[7],
            fullLength: w[8], containsDiagnostics: !!w[9], containsRecovery: !!w[10],
        };
    }
    syntaxFacts(offset: number): SyntaxFacts {
        return facts(reply(checked(() => this.#doc.syntax_facts(unit(offset)))));
    }
    precedingDirective(offset: number, marker = '@'): Directive | undefined {
        const result = checked(() => this.#doc.preceding_directive(unit(offset), text(marker)));
        if (!result) return undefined;
        const w = reply(result);
        return { start: w[3], length: w[4], text: payload(w) };
    }
}

export interface DaxDocument extends Disposable {}
if (Symbol.dispose) DaxDocument.prototype[Symbol.dispose] = DaxDocument.prototype.free;

const confidence = ['Complete', 'Partial', 'Unavailable'] as const;
const slots = [undefined, 'Present', 'Omitted', 'Missing', 'Recovered'] as const;
export interface Fact<T> { confidence: typeof confidence[number]; value: T }
export interface ActiveCall { callee: Span; position: number; slot?: typeof slots[number] }
export interface Expected { role: string; spelling?: string }
export interface Expectations { canTerminate: boolean; items: Expected[] }
const resolutions = ['Local', 'External', 'Ambiguous', 'Unknown'] as const;
export interface Definition { kind: typeof resolutions[number]; span?: Span }
export interface Explanation {
    observed: Span; related?: Span; hint: string; expected: Fact<Expectations>; grouped: number[];
}
export interface Refusal { reason: string; span: Span }
let decision: (doc: DaxDocument, w: string[]) => Proposal | Refusal;
class Proposal {
    readonly #edits: Edit[];
    readonly changes: readonly Readonly<TextEdit>[];
    private constructor(doc: DaxDocument, changes: TextEdit[]) {
        this.changes = Object.freeze(changes.map(c => Object.freeze(c)));
        this.#edits = changes.map(c => proposal(doc, c));
        Object.freeze(this);
    }
    static {
        decision = (doc, w) => {
            if (w[0]) return {reason: w[0], span: {start: Number(w[1]), length: Number(w[2])}};
            const changes = [];
            for (let i = 1; i < w.length; i += 3) {
                changes.push({start: Number(w[i]), length: Number(w[i+1]), replacement: w[i+2]});
            }
            return new Proposal(doc, changes);
        };
    }
    apply(doc: DaxDocument): void { doc.applyEdits(this.#edits); }
}
export type { Proposal };
function expectedWords(w: string[]): Fact<Expectations> {
    const items: Expected[] = [];
    for (let i = 2; i < w.length; i += 2) items.push({role: w[i], spelling: w[i+1] || undefined});
    return {confidence: w[0] as Fact<Expectations>['confidence'], value: {canTerminate: w[1] === 'true', items}};
}

class Cursor {
    readonly #doc: DaxDocument;
    readonly #revision: number;
    readonly #offset: number;
    /** @internal */
    constructor(doc: DaxDocument, offset: number) {
        this.#doc = doc;
        this.#revision = doc.revision;
        this.#offset = offset;
    }
    #handle(): wasm.DaxDocument {
        if (this.#revision !== this.#doc.revision) throw coded(new Error('Stale cursor'), 'StaleRevision');
        return native(this.#doc);
    }
    neighbors(): [TokenView | undefined, TokenView | undefined] {
        const [left, right] = this.#handle().caret(this.#offset, false);
        return [left ? tokenView(this.#doc, left) : undefined, right ? tokenView(this.#doc, right) : undefined];
    }
    calls(): Fact<ActiveCall[]> {
        const w = this.#handle().caret(this.#offset, true);
        const value: ActiveCall[] = [];
        for (let i = 1; i < w.length; i += 4) {
            value.push({callee: {start: w[i], length: w[i+1]}, position: w[i+2], slot: slots[w[i+3]]});
        }
        return {confidence: confidence[w[0]], value};
    }
    expectations(): Fact<Expectations> {
        return expectedWords(this.#handle().expectations(this.#offset));
    }
    #spans(question: number): Fact<Span[]> {
        const w = this.#handle().navigation(this.#offset, question);
        const value: Span[] = [];
        for (let i = 1; i < w.length; i += 2) value.push({start: w[i], length: w[i+1]});
        return {confidence: confidence[w[0]], value};
    }
    visible(): Fact<Span[]> { return this.#spans(0); }
    definition(): Fact<Definition> {
        const w = this.#handle().navigation(this.#offset, 1);
        return {confidence: confidence[w[0]], value: {kind: resolutions[w[1]],
            span: w[1] === 0 ? {start: w[2], length: w[3]} : undefined}};
    }
    references(): Fact<Span[]> { return this.#spans(2); }
    rename(name: string): Proposal | Refusal {
        return decision(this.#doc, checked(() => this.#handle().rename(this.#offset, text(name))));
    }
}
export type { Cursor };

export interface Declaration extends Span {
    id: number;
    kind: string;
    name: string;
    qualifier?: string;
    shadowed?: number;
}
export interface Occurrence extends Reference {
    owner: number;
    target?: number;
    ambiguous: boolean;
    argument?: number;
}

function analysisRows<T>(w: Uint32Array, width: number, decode: (i: number) => T) {
    const strings = payload(w), rows = [];
    let cursor = 0;
    for (let i = header; i < w[0]; i += width) {
        const start = w[i], length = w[i+1], end = w[i+2], q = w[i+3];
        const name = strings.slice(cursor, end);
        const qualifier = q === 0xffffffff ? undefined : strings.slice(end, q);
        cursor = q === 0xffffffff ? end : q;
        rows.push({start, length, name, qualifier, ...decode(i+4)});
    }
    return rows;
}

let analysisKey: (doc: DaxDocument, node: NodeView) => number;

const directions = ['parents', 'children', 'above', 'below', 'full'] as const;
export type Direction = typeof directions[number];
export interface Graph {
    edges: { owner: number; target: number; sites: number[] }[];
    cycles: number[];
    reachable: number[];
    maxChain?: number;
}

function readGraph(w: Uint32Array): Graph {
    let i = header + 3;
    const take = (count: number) => {
        const values = Array.from(w.subarray(i, i + count));
        i += count;
        return values;
    };
    const cycles = take(w[4]), reachable = take(w[5]), edges = [];
    while (i < w[0]) {
        const owner = w[i++], target = w[i++], count = w[i++];
        edges.push({owner, target, sites: take(count)});
    }
    return {edges, cycles, reachable, maxChain: w[3] === 0xffffffff ? undefined : w[3]};
}

const fingerprintFields = ['l1', 'l2', 'l1Canonical', 'l2Canonical', 'literals', 'template'] as const;
export type FingerprintField = typeof fingerprintFields[number];
const roles = ['Value', 'OutputName', 'SortDirection', 'Uncertain'] as const;
const sides = [undefined, 'Unary', 'Left', 'Right'] as const;
export interface LiteralFact extends Span {
    slot?: number;
    category: string;
    spelling: string;
    value: string;
    role: typeof roles[number];
    operator?: string;
    side?: typeof sides[number];
    callStart?: number;
    callLength?: number;
    argument?: number;
}
export interface Fingerprints {
    version: number;
    sourceKind: SourceKind;
    l1?: Uint8Array;
    l2?: Uint8Array;
    l1Canonical?: Uint8Array;
    l2Canonical?: Uint8Array;
    literals?: LiteralFact[];
    template?: string;
    /** UTF-16 spans in template, indexed by L2 slot. */
    placeholders?: Span[];
}

function readFingerprints(w: Uint32Array, mask: number, sourceKind: SourceKind): Fingerprints {
    let i = header, cursor = 0;
    const out: Fingerprints = {version: w[i++], sourceKind};
    function binary() {
        const length = w[i++];
        const bytes = new Uint8Array(w.buffer, w.byteOffset + i * 4, length).slice();
        i += Math.ceil(length / 4);
        return bytes;
    }
    if (mask & 1) out.l1 = binary();
    if (mask & 4) out.l1Canonical = binary();
    if (mask & 2) out.l2 = binary();
    if (mask & 8) out.l2Canonical = binary();
    const strings = payload(w);
    if (mask & 16) {
        out.literals = [];
        for (let n = w[i++]; n > 0; n--, i += 14) {
            const slot = w[i+6], argument = w[i+13], call = argument !== 0xffffffff;
            out.literals.push({
                start: w[i], length: w[i+1], spelling: strings.slice(cursor, w[i+2]),
                value: strings.slice(w[i+2], w[i+3]), category: label(w[i+4], w[i+5]),
                slot: slot === 0xffffffff ? undefined : slot, role: roles[w[i+7]],
                operator: w[i+9] ? label(w[i+8], w[i+9]) : undefined, side: sides[w[i+10]],
                callStart: call ? w[i+11] : undefined, callLength: call ? w[i+12] : undefined,
                argument: call ? argument : undefined,
            });
            cursor = w[i+3];
        }
    }
    if (mask & 32) {
        out.template = strings.slice(cursor);
        out.placeholders = [];
        for (; i < w[0]; i += 2) out.placeholders.push({start: w[i], length: w[i+1]});
    }
    return out;
}

class Analysis {
    readonly #doc: DaxDocument;
    readonly #revision: number;
    constructor(doc: DaxDocument) {
        this.#doc = doc;
        this.#revision = doc.revision;
    }
    get #handle(): wasm.DaxDocument {
        if (this.#doc.revision !== this.#revision) throw coded(new Error('Stale analysis'), 'StaleRevision');
        return native(this.#doc);
    }
    release(): void { this.#handle.release_analysis(); }
    fingerprints(fields: readonly FingerprintField[] = ['l1', 'l2']): Fingerprints {
        // Reject invalid handles first, then recheck before WASM because iteration can edit or free the document.
        this.#handle;
        if (!Array.isArray(fields) || !fields.length) {
            throw coded(new TypeError('Expected fingerprint fields'), 'InvalidOptions');
        }
        let mask = 0;
        for (const field of fields) {
            const index = fingerprintFields.indexOf(field);
            if (index < 0 || (mask & (1 << index))) {
                throw coded(new RangeError('Invalid or duplicate fingerprint field'), 'InvalidOptions');
            }
            mask |= 1 << index;
        }
        const sourceKind = this.#doc.options.sourceKind;
        return readFingerprints(reply(checked(() => this.#handle.fingerprints(mask))), mask, sourceKind);
    }
    declarations(): Declaration[] {
        const w = reply(this.#handle.declarations());
        return analysisRows(w, 8, i => ({kind: label(w[i], w[i+1]), id: w[i+2], shadowed: w[i+3] || undefined}));
    }
    occurrences(): Occurrence[] {
        const w = reply(this.#handle.occurrences());
        return analysisRows(w, 9, i => ({kind: refKinds[w[i]], owner: w[i+1], target: w[i+2] || undefined,
            ambiguous: !!w[i+3], argument: w[i+4] === 0xffffffff ? undefined : w[i+4]}));
    }
    visible(at: NodeView): number[] {
        return Array.from(this.#handle.visible(analysisKey(this.#doc, at)));
    }
    graph(): Graph { return readGraph(reply(this.#handle.graph())); }
    metrics() {
        const [calls, maxCallDepth, maxExpressionDepth, argumentSlots, supplied, omitted,
            references, variables, maxScopeDepth] = this.#handle.metrics();
        return {calls, maxCallDepth, maxExpressionDepth, argumentSlots, supplied, omitted,
            references, variables, maxScopeDepth};
    }
    traverse(root: NodeView, direction: Direction = 'above'): Graph {
        const handle = this.#handle, id = analysisKey(this.#doc, root);
        if (!directions.includes(direction)) {
            const message = `Expected a traversal direction: ${directions.join(', ')}`;
            throw coded(typeof direction === 'string' ? new RangeError(message) : new TypeError(message), 'InvalidOptions');
        }
        return readGraph(reply(checked(() => handle.traverse(id, direction))));
    }
    outputs(): (Span & { id: number })[] {
        const w = this.#handle.outputs();
        const rows = [];
        for (let i = 0; i < w.length; i += 3) rows.push({ id: w[i], start: w[i+1], length: w[i+2] });
        return rows;
    }
}

class LiveView {
    readonly #revision: number;
    readonly #kind: string;
    #span?: Span;
    readonly #document: DaxDocument;
    readonly #key: number;
    /** @internal */
    protected get doc(): DaxDocument { return this.#document; }
    /** @internal */
    protected get id(): number { return this.#key; }
    /** @internal */
    constructor(doc: DaxDocument, id: number,
                kind: string, start?: number, length?: number) {
        this.#document = doc;
        this.#key = id;
        this.#revision = doc.revision;
        this.#kind = kind;
        if (start !== undefined && length !== undefined) this.#span = Object.freeze({ start, length });
    }
    /** @internal */
    protected check(): void {
        if (this.doc.revision !== this.#revision) throw coded(new Error('Stale syntax view'), 'StaleRevision');
    }
    /** @internal */
    protected same(other: LiveView): boolean {
        return this.doc === other.doc && this.id === other.id && this.#revision === other.#revision &&
            this.#kind === other.#kind;
    }
    get kind(): string { this.check(); return this.#kind; }
    get span(): Readonly<Span> {
        this.check();
        if (!this.#span) {
            const w = reply(native(this.doc).node_span(this.id));
            this.#span = Object.freeze({ start: w[3], length: w[4] });
        }
        return this.#span;
    }
    get text(): string {
        const { start, length } = this.span;
        return this.doc.source.slice(start, start + length);
    }
}

class LiveTrivia extends LiveView {
    readonly #structure: number;
    /** @internal */
    constructor(doc: DaxDocument, i: number, w: Uint32Array) {
        super(doc, i, label(w[5], w[6]), w[3], w[4]);
        this.#structure = w[7];
    }
    get structure(): NodeView | undefined {
        this.check();
        return this.#structure ? nodeView(this.doc, this.#structure) : undefined;
    }
}
type TriviaView = LiveTrivia;
export type { LiveTrivia as TriviaView };

function tokenView(doc: DaxDocument, id: number): TokenView {
    return new LiveToken(doc, id, reply(native(doc).token_info(id)));
}

class Editable extends LiveView {
    replaceWith(replacement: string): Edit {
        return proposal(this.doc, { ...this.span, replacement: text(replacement) });
    }
}

class LiveToken extends Editable {
    readonly #facts: SyntaxFacts;
    readonly #data: Uint32Array;
    /** @internal */
    constructor(doc: DaxDocument, id: number, w: Uint32Array) {
        const record = facts(w);
        super(doc, id, record.kind, record.start, record.length);
        this.#facts = Object.freeze(record);
        this.#data = w.slice(18, 23);
    }
    get facts(): Readonly<SyntaxFacts> { this.check(); return this.#facts; }
    get valueText(): string { return this.facts.valueText; }
    get parent(): NodeView { this.check(); return nodeView(this.doc, this.#data[0]); }
    get isMissing(): boolean { this.check(); return !!this.#data[1]; }
    *#trivia(i: number, end: number): IterableIterator<TriviaView> {
        for (; i < end; i++) {
            this.check();
            yield new LiveTrivia(this.doc, i, reply(native(this.doc).trivia_info(i)));
        }
        this.check();
    }
    get leadingTrivia(): IterableIterator<TriviaView> { this.check(); return this.#trivia(this.#data[2], this.#data[3]); }
    get trailingTrivia(): IterableIterator<TriviaView> { this.check(); return this.#trivia(this.#data[3], this.#data[4]); }
}
type TokenView = LiveToken;
export type { LiveToken as TokenView };

function nodeView(doc: DaxDocument, id: number): NodeView {
    const w = reply(native(doc).node_info(id));
    const kind = label(w[3], w[4]);
    const View = constructors.get(kind) ?? LiveNode;
    return new View(doc, id, kind, w);
}

function first<T>(items: Iterable<T>): T | undefined {
    for (const item of items) return item;
    return undefined;
}

type Filter<K> = K extends NamedKind ? { name?: string } : { name?: never };
class LiveNode extends Editable {
    static {
        analysisKey = (doc, node) => {
            if (!(node instanceof LiveNode)) throw new TypeError('Expected a syntax node');
            if (node.doc !== doc) throw coded(new Error('Foreign syntax node'), 'ForeignDocument');
            node.check();
            return node.id;
        };
    }
    readonly #data: Uint32Array;
    /** @internal */
    constructor(doc: DaxDocument, id: number, kind: string, w: Uint32Array) {
        super(doc, id, kind);
        this.#data = w.slice(5, 13);
    }
    /** @internal */
    protected get slotState(): number { this.check(); return this.#data[7]; }
    sameNode(other: NodeView): boolean { return this.same(other); }
    /** @internal */
    protected direct(kind: number): IterableIterator<NodeView> {
        this.check();
        return this.#iterate(2, nodeView, kind);
    }
    /** @internal */
    protected *nested(nodes: Iterable<NodeView>): IterableIterator<NodeView> {
        for (const node of nodes) yield* node.children;
    }
    /** @internal */
    protected cast<T extends NodeView>(node: NodeView, type: new (...args: never[]) => T): T {
        if (!(node instanceof type)) throw new Error('Unexpected syntax relation');
        return node;
    }
    /** @internal */
    protected *typed<T extends NodeView>(nodes: Iterable<NodeView>, type: new (...args: never[]) => T): IterableIterator<T> {
        for (const node of nodes) yield this.cast(node, type);
    }
    /** @internal */
    protected node(index: number, parent: LiveNode = this): NodeView {
        parent.check();
        return nodeView(parent.doc, native(parent.doc).child(parent.id, index));
    }
    /** @internal */
    protected token(index: number, parent: LiveNode = this): TokenView {
        parent.check();
        return tokenView(parent.doc, native(parent.doc).child(parent.id, index));
    }
    /** @internal */
    protected optionalToken(index: number): TokenView | undefined {
        this.check();
        return this.#data[6] > index ? this.token(index) : undefined;
    }
    /** @internal */
    protected targetName(): LiveName | undefined {
        this.check();
        return this.#data[6] >= 4 ? asName(this.node(-4)) : undefined;
    }
    /** @internal */
    protected separated<T extends NodeView>(cast: (value: NodeView) => T, parent: LiveNode = this): Separated<T> {
        parent.check();
        return new Separated(() => { parent.check(); return Math.floor((parent.#data[6] - 1) / 2); },
            i => cast(parent.node(i * 2 + 1)), (start, count, texts) => {
                if (!Array.isArray(texts)) throw coded(new TypeError('Expected a list of elements'), 'InvalidInput');
                const ends = new Uint32Array(texts.length);
                let parts = '';
                for (let i = 0; i < ends.length; i++) {
                    parts += text(texts[i]);
                    ends[i] = unit(parts.length);
                }
                parent.check();
                const w = reply(checked(() => native(parent.doc).splice(parent.id, unit(start), unit(count), ends, parts)));
                return proposal(parent.doc, { start: w[3], length: w[4], replacement: payload(w) },
                    { start: w[5], length: w[6] });
            });
    }
    get fullSpan(): Span { this.check(); return { start: this.#data[0], length: this.#data[1] }; }
    get containsDiagnostics(): boolean { this.check(); return !!this.#data[2]; }
    get containsRecovery(): boolean { this.check(); return !!this.#data[3]; }
    get parent(): NodeView | undefined {
        this.check();
        return this.#data[4] ? nodeView(this.doc, this.#data[4]) : undefined;
    }
    get ownerToken(): TokenView | undefined {
        this.check();
        return this.#data[5] ? tokenView(this.doc, this.#data[5]) : undefined;
    }
    *#iterate<T>(mode: number, make: (doc: DaxDocument, id: number, cursor: wasm.Cursor) => T,
                 kind = 0, name?: string): IterableIterator<T> {
        this.check();
        const cursor = native(this.doc).cursor(this.id, mode, kind, name);
        try {
            for (;;) {
                this.check();
                const id = native(this.doc).advance(cursor);
                if (!id) return;
                yield make(this.doc, id, cursor);
            }
        } finally { cursor.free(); }
    }
    #nodes(mode: number, kind?: keyof SyntaxMap, name?: string) {
        this.check();
        if ((kind !== undefined && !filters.has(kind)) ||
            (name !== undefined && (!kind || !namedKinds.has(kind) || typeof name !== 'string'))) {
            throw coded(new RangeError('Invalid syntax filter'), 'InvalidOptions');
        }
        return this.#iterate(mode, kind === 'ReferenceUse' ? referenceView : nodeView, kind === undefined ? 0 : filters.get(kind),
            name === undefined ? undefined : text(name));
    }
    get children(): IterableIterator<NodeView> { return this.#nodes(2); }
    tokens(): IterableIterator<TokenView> { this.check(); return this.#iterate(3, tokenView); }
    walk(): IterableIterator<NodeView>;
    walk<K extends keyof SyntaxMap>(kind: K, options?: Filter<K>): IterableIterator<SyntaxMap[K]>;
    walk(kind?: keyof SyntaxMap, options?: { name?: string }) { return this.#nodes(0, kind, options?.name); }
    ancestors(): IterableIterator<NodeView>;
    ancestors<K extends keyof SyntaxMap>(kind: K, options?: Filter<K>): IterableIterator<SyntaxMap[K]>;
    ancestors(kind?: keyof SyntaxMap, options?: { name?: string }) { return this.#nodes(1, kind, options?.name); }
}
type NodeView = LiveNode;
export type { LiveNode as NodeView };

class LiveName extends LiveNode {
    get name(): string { this.check(); return native(this.doc).decoded_name(this.id)!; }
    get qualifier(): LiveName | undefined { return this.kind === 'QualifiedName' ? asName(this.node(0)) : undefined; }
    get member(): LiveName { return this.kind === 'QualifiedName' ? asName(this.node(1)) : this; }
}

function asName(n: NodeView): LiveName {
    if (!(n instanceof LiveName)) throw new Error('Expected name');
    return n;
}

class ReferenceUse extends LiveName {
    /** @internal */
    constructor(doc: DaxDocument, id: number, kind: string, w: Uint32Array,
                private readonly candidate: Reference['kind'], private readonly binding: number) {
        super(doc, id, kind, w);
    }
    get referenceKind(): Reference['kind'] { this.check(); return this.candidate; }
    get declaration(): NodeView | undefined { this.check(); return this.binding ? nodeView(this.doc, this.binding) : undefined; }
}
function referenceView(doc: DaxDocument, id: number, cursor: wasm.Cursor): ReferenceUse {
    const kind = refKinds[cursor.reference_kind()], decl = cursor.declaration();
    const w = reply(native(doc).node_info(id));
    return new ReferenceUse(doc, id, label(w[3], w[4]), w, kind, decl);
}

class Argument extends LiveNode {
    get expression(): NodeView | undefined { return this.kind === 'OmittedArgument' ? undefined : this.node(0); }
    get state(): 'Omitted' | 'Missing' | 'Recovered' | 'Present' {
        return (['Present', 'Omitted', 'Missing', 'Recovered'] as const)[this.slotState];
    }
}

class Separated<T> implements Iterable<T> {
    readonly #propose: (start: number, count: number, texts: readonly string[]) => Edit;
    /** @internal */
    constructor(private readonly size: () => number, private readonly item: (i: number) => T,
                propose: (start: number, count: number, texts: readonly string[]) => Edit) {
        this.#propose = propose;
    }
    splice(start: number, count: number, texts: readonly string[]): Edit {
        return this.#propose(start, count, texts);
    }
    get length(): number { return this.size(); }
    at(i: number): T | undefined {
        const length = this.length;
        if (i < 0) i += length;
        return Number.isInteger(i) && i >= 0 && i < length ? this.item(i) : undefined;
    }
    *[Symbol.iterator](): IterableIterator<T> {
        for (let i = 0; i < this.length; i++) yield this.item(i);
    }
}

export type { LiveName as Name, ReferenceUse, Argument, Separated };

// BEGIN generated syntax
class ExpressionUnit extends LiveNode {
    get body(): NodeView { return this.node(-2); }
}

class VisualCalculation extends LiveNode {
    get body(): NodeView { return this.node(-2); }
}

class UdfBody extends LiveNode {
    get body(): Lambda { return this.cast(this.node(0), Lambda); }
}

class FormulaDefinition extends LiveNode {
    get target(): LiveName | undefined { return this.targetName(); }
    get body(): NodeView { return this.node(-2); }
}

class Query extends LiveNode {
    get statements(): IterableIterator<NodeView> { return this.direct(4); }
    get define(): Define | undefined { return first(this.typed(this.direct(3104), Define)); }
    get shape(): VisualShape | undefined { return first(this.typed(this.direct(3300), VisualShape)); }
    get evaluations(): IterableIterator<Evaluate> { return this.typed(this.direct(3100), Evaluate); }
}

class Define extends LiveNode {
    get definitions(): IterableIterator<NodeView> { return this.children; }
}

class Evaluate extends LiveNode {
    get table(): NodeView { return this.node(1); }
    get shape(): VisualShape | undefined { return first(this.typed(this.direct(3300), VisualShape)); }
    get orderBy(): OrderBy | undefined { return first(this.typed(this.direct(3101), OrderBy)); }
    get startAt(): StartAt | undefined { return first(this.typed(this.direct(3103), StartAt)); }
}

class OrderBy extends LiveNode {
    get items(): IterableIterator<OrderItem> { return this.typed(this.direct(3102), OrderItem); }
}

class OrderItem extends LiveNode {
    get expression(): NodeView { return this.node(0); }
    get direction(): TokenView | undefined { return this.optionalToken(1); }
}

class StartAt extends LiveNode {
    get expressions(): IterableIterator<NodeView> { return this.children; }
}

class VisualShape extends LiveNode {
    get axes(): IterableIterator<Axis> { return this.typed(this.direct(3301), Axis); }
    get densify(): Densify | undefined { return first(this.typed(this.direct(3304), Densify)); }
}

class Axis extends LiveNode {
    get axis(): NodeView { return this.node(1); }
    get groups(): IterableIterator<Group> { return this.typed(this.direct(3302), Group); }
    get totals(): IterableIterator<Total> { return this.typed(this.direct(3303), Total); }
    get orderBy(): OrderBy | undefined { return first(this.typed(this.direct(3101), OrderBy)); }
}

class Group extends LiveNode {
    get expressions(): IterableIterator<NodeView> { return this.children; }
}

class Total extends LiveNode {
    get expressions(): IterableIterator<NodeView> { return this.children; }
}

class Densify extends LiveNode {
    get expression(): NodeView { return this.node(1); }
}

class AxisPair extends LiveNode {
    get rowsFirst(): boolean { return this.token(0).text.toUpperCase() === 'ROWS'; }
}

class SortDirection extends LiveNode {
    get descending(): boolean { return this.token(0).text.toUpperCase() === 'DESC'; }
    get blanksFirst(): boolean { return this.token(2).text.toUpperCase() === 'FIRST'; }
}

class Variables extends LiveNode {
    get declarations(): IterableIterator<Variable> { return this.typed(this.direct(2401), Variable); }
    get returnClause(): Return { return this.cast(this.node(-1), Return); }
}

class Variable extends LiveNode {
    get name(): TokenView { return this.token(1); }
    get initializer(): NodeView { return this.node(3); }
}

class QueryVariable extends LiveNode {
    get name(): TokenView { return this.token(1); }
    get initializer(): NodeView { return this.node(3); }
}

class Return extends LiveNode {
    get expression(): NodeView { return this.node(1); }
}

class Lambda extends LiveNode {
    get open(): TokenView { return this.token(0, this.node(0)); }
    get parameters(): Separated<Parameter> { return this.separated(n => { if (!(n instanceof Parameter)) throw new Error('Expected Parameter'); return n; }, this.node(0)); }
    get close(): TokenView { return this.token(-1, this.node(0)); }
    get body(): NodeView { return this.node(2); }
}

class Parameter extends LiveNode {
    get name(): TokenView { return this.token(0); }
    get hints(): IterableIterator<NodeView> { return this.nested(this.direct(2603)); }
    get defaultValue(): NodeView | undefined { return first(this.nested(this.direct(2607))); }
}

class Measure extends LiveNode {
    get name(): LiveName { return asName(this.node(1)); }
    get initializer(): NodeView { return this.node(3); }
    get annotations(): IterableIterator<Annotation> { return this.typed(this.direct(3207), Annotation); }
}

class Function extends LiveNode {
    get name(): LiveName { return asName(this.node(1)); }
    get body(): Lambda { return this.cast(this.node(3), Lambda); }
    get annotations(): IterableIterator<Annotation> { return this.typed(this.direct(3207), Annotation); }
}

class Annotation extends LiveNode {
    get name(): TokenView { return this.token(0); }
    get value(): NodeView { return this.node(2); }
}

class Call extends LiveNode {
    get callee(): LiveName { return asName(this.node(0)); }
    get open(): TokenView { return this.token(0, this.node(1)); }
    get arguments(): Separated<Argument> { return this.separated(n => { if (!(n instanceof Argument)) throw new Error('Expected Argument'); return n; }, this.node(1)); }
    get close(): TokenView { return this.token(-1, this.node(1)); }
}

class Literal extends LiveNode {
    get literal(): TokenView { return this.token(0); }
}

class Variation extends LiveNode {
    get base(): LiveName { return asName(this.node(0)); }
    get dot(): TokenView { return this.token(1); }
    get suffix(): LiveName { return asName(this.node(2)); }
}

class Unary extends LiveNode {
    get operator(): TokenView { return this.token(0); }
    get operand(): NodeView { return this.node(1); }
}

class Parentheses extends LiveNode {
    get open(): TokenView { return this.token(0); }
    get expression(): NodeView { return this.node(1); }
    get close(): TokenView { return this.token(2); }
}

class ColumnDefinition extends LiveNode {
    get name(): LiveName { return asName(this.node(1)); }
    get initializer(): NodeView { return this.node(3); }
    get annotations(): IterableIterator<Annotation> { return this.typed(this.direct(3207), Annotation); }
}

class TableDefinition extends LiveNode {
    get name(): LiveName { return asName(this.node(1)); }
    get initializer(): NodeView { return this.node(3); }
    get annotations(): IterableIterator<Annotation> { return this.typed(this.direct(3207), Annotation); }
    get shape(): VisualShape | undefined { return first(this.typed(this.direct(3300), VisualShape)); }
}

class MParameterDefinition extends LiveNode {
    get name(): LiveName { return asName(this.node(1)); }
    get initializer(): NodeView { return this.node(3); }
    get annotations(): IterableIterator<Annotation> { return this.typed(this.direct(3207), Annotation); }
}

class EntityDefinition extends LiveNode {
    get name(): LiveName { return asName(this.node(1)); }
    get initializer(): NodeView { return this.node(3); }
    get annotations(): IterableIterator<Annotation> { return this.typed(this.direct(3207), Annotation); }
}

class RowConstructor extends LiveNode {
    get open(): TokenView { return this.token(0); }
    get elements(): Separated<NodeView> { return this.separated(n => n, this); }
    get close(): TokenView { return this.token(-1); }
}

class TableConstructor extends LiveNode {
    get open(): TokenView { return this.token(0); }
    get elements(): Separated<NodeView> { return this.separated(n => n, this); }
    get close(): TokenView { return this.token(-1); }
}

class Binary extends LiveNode {
    get left(): NodeView { return this.node(0); }
    get operator(): TokenView { return this.token(1); }
    get right(): NodeView { return this.node(2); }
}

class Membership extends LiveNode {
    get left(): NodeView { return this.node(0); }
    get operator(): TokenView { return this.token(1); }
    get right(): NodeView { return this.node(2); }
}

export type {
    ExpressionUnit,
    VisualCalculation,
    UdfBody,
    FormulaDefinition,
    Query,
    Define,
    Evaluate,
    OrderBy,
    OrderItem,
    StartAt,
    VisualShape,
    Axis,
    Group,
    Total,
    Densify,
    AxisPair,
    SortDirection,
    Variables,
    Variable,
    QueryVariable,
    Return,
    Lambda,
    Parameter,
    Measure,
    Function,
    Annotation,
    Call,
    Literal,
    Variation,
    Unary,
    Parentheses,
    ColumnDefinition,
    TableDefinition,
    MParameterDefinition,
    EntityDefinition,
    RowConstructor,
    TableConstructor,
    Binary,
    Membership,
};

export interface SyntaxMap {
    Name: LiveName;
    ReferenceUse: ReferenceUse;
    ParenthesizedExpression: Parentheses;
    PrefixUnaryExpression: Unary;
    BinaryExpression: Binary;
    MembershipExpression: Membership;
    CallExpression: Call;
    LiteralExpression: Literal;
    VariationExpression: Variation;
    IdentifierName: LiveName;
    QuotedName: LiveName;
    BracketedName: LiveName;
    QualifiedName: LiveName;
    DottedName: LiveName;
    ArgumentList: NodeView;
    Argument: Argument;
    OmittedArgument: Argument;
    AxisPair: AxisPair;
    SortDirection: SortDirection;
    VariableExpression: Variables;
    VariableDeclaration: Variable;
    ReturnClause: Return;
    TableConstructorExpression: TableConstructor;
    RowConstructorExpression: RowConstructor;
    LambdaExpression: Lambda;
    ParameterList: NodeView;
    Parameter: Parameter;
    ParameterTypeClause: NodeView;
    TypeHint: NodeView;
    SubtypeHint: NodeView;
    PassingModeHint: NodeView;
    DefaultValueClause: NodeView;
    ExpressionCompilationUnit: ExpressionUnit;
    UdfBodyCompilationUnit: UdfBody;
    QueryCompilationUnit: Query;
    VisualCalculationCompilationUnit: VisualCalculation;
    FormulaDefinitionCompilationUnit: FormulaDefinition;
    EvaluateStatement: Evaluate;
    OrderByClause: OrderBy;
    OrderByItem: OrderItem;
    StartAtClause: StartAt;
    DefineSection: Define;
    MeasureDefinition: Measure;
    ColumnDefinition: ColumnDefinition;
    TableDefinition: TableDefinition;
    QueryVariableDefinition: QueryVariable;
    FunctionDefinition: Function;
    MParameterDefinition: MParameterDefinition;
    EntityDefinition: EntityDefinition;
    DefinitionAnnotation: Annotation;
    VisualShapeClause: VisualShape;
    VisualAxisClause: Axis;
    VisualGroupClause: Group;
    VisualTotalClause: Total;
    VisualDensifyClause: Densify;
    SkippedTokens: NodeView;
    MissingExpression: NodeView;
    UnknownStatement: NodeView;
}
const filters = new Map<string, number>([
    ['Name', 1], ['ReferenceUse', 2],
    ['ParenthesizedExpression', 2000],
    ['PrefixUnaryExpression', 2001],
    ['BinaryExpression', 2002],
    ['MembershipExpression', 2003],
    ['CallExpression', 2004],
    ['LiteralExpression', 2005],
    ['VariationExpression', 2006],
    ['IdentifierName', 2200],
    ['QuotedName', 2201],
    ['BracketedName', 2202],
    ['QualifiedName', 2203],
    ['DottedName', 2204],
    ['ArgumentList', 2300],
    ['Argument', 2301],
    ['OmittedArgument', 2302],
    ['AxisPair', 2303],
    ['SortDirection', 2304],
    ['VariableExpression', 2400],
    ['VariableDeclaration', 2401],
    ['ReturnClause', 2402],
    ['TableConstructorExpression', 2500],
    ['RowConstructorExpression', 2501],
    ['LambdaExpression', 2600],
    ['ParameterList', 2601],
    ['Parameter', 2602],
    ['ParameterTypeClause', 2603],
    ['TypeHint', 2604],
    ['SubtypeHint', 2605],
    ['PassingModeHint', 2606],
    ['DefaultValueClause', 2607],
    ['ExpressionCompilationUnit', 3000],
    ['UdfBodyCompilationUnit', 3001],
    ['QueryCompilationUnit', 3002],
    ['VisualCalculationCompilationUnit', 3003],
    ['FormulaDefinitionCompilationUnit', 3004],
    ['EvaluateStatement', 3100],
    ['OrderByClause', 3101],
    ['OrderByItem', 3102],
    ['StartAtClause', 3103],
    ['DefineSection', 3104],
    ['MeasureDefinition', 3200],
    ['ColumnDefinition', 3201],
    ['TableDefinition', 3202],
    ['QueryVariableDefinition', 3203],
    ['FunctionDefinition', 3204],
    ['MParameterDefinition', 3205],
    ['EntityDefinition', 3206],
    ['DefinitionAnnotation', 3207],
    ['VisualShapeClause', 3300],
    ['VisualAxisClause', 3301],
    ['VisualGroupClause', 3302],
    ['VisualTotalClause', 3303],
    ['VisualDensifyClause', 3304],
    ['SkippedTokens', 4000],
    ['MissingExpression', 4001],
    ['UnknownStatement', 4002],
]);
const constructors = new Map<string, typeof LiveNode>([
    ['ExpressionCompilationUnit', ExpressionUnit],
    ['VisualCalculationCompilationUnit', VisualCalculation],
    ['UdfBodyCompilationUnit', UdfBody],
    ['FormulaDefinitionCompilationUnit', FormulaDefinition],
    ['QueryCompilationUnit', Query],
    ['DefineSection', Define],
    ['EvaluateStatement', Evaluate],
    ['OrderByClause', OrderBy],
    ['OrderByItem', OrderItem],
    ['StartAtClause', StartAt],
    ['VisualShapeClause', VisualShape],
    ['VisualAxisClause', Axis],
    ['VisualGroupClause', Group],
    ['VisualTotalClause', Total],
    ['VisualDensifyClause', Densify],
    ['AxisPair', AxisPair],
    ['SortDirection', SortDirection],
    ['VariableExpression', Variables],
    ['VariableDeclaration', Variable],
    ['QueryVariableDefinition', QueryVariable],
    ['ReturnClause', Return],
    ['LambdaExpression', Lambda],
    ['Parameter', Parameter],
    ['MeasureDefinition', Measure],
    ['FunctionDefinition', Function],
    ['DefinitionAnnotation', Annotation],
    ['CallExpression', Call],
    ['LiteralExpression', Literal],
    ['VariationExpression', Variation],
    ['PrefixUnaryExpression', Unary],
    ['ParenthesizedExpression', Parentheses],
    ['ColumnDefinition', ColumnDefinition],
    ['TableDefinition', TableDefinition],
    ['MParameterDefinition', MParameterDefinition],
    ['EntityDefinition', EntityDefinition],
    ['RowConstructorExpression', RowConstructor],
    ['TableConstructorExpression', TableConstructor],
    ['BinaryExpression', Binary],
    ['MembershipExpression', Membership],
    ['IdentifierName', LiveName],
    ['QuotedName', LiveName],
    ['BracketedName', LiveName],
    ['QualifiedName', LiveName],
    ['DottedName', LiveName],
    ['Argument', Argument],
    ['OmittedArgument', Argument],
]);
type NamedKind = 'Name' | 'ReferenceUse' | 'CallExpression' | 'IdentifierName' | 'QuotedName' | 'BracketedName' | 'QualifiedName' | 'DottedName' | 'VariableDeclaration' | 'QueryVariableDefinition' | 'Parameter' | 'MeasureDefinition' | 'FunctionDefinition' | 'DefinitionAnnotation' | 'ColumnDefinition' | 'TableDefinition' | 'MParameterDefinition' | 'EntityDefinition';
const namedKinds = new Set<string>(['Name', 'ReferenceUse', 'CallExpression', 'IdentifierName', 'QuotedName', 'BracketedName', 'QualifiedName', 'DottedName', 'VariableDeclaration', 'QueryVariableDefinition', 'Parameter', 'MeasureDefinition', 'FunctionDefinition', 'DefinitionAnnotation', 'ColumnDefinition', 'TableDefinition', 'MParameterDefinition', 'EntityDefinition']);
// END generated syntax

/** Format a whole source locally, releasing the temporary document even on refusal. */
export function format(source: string, options: ParseOptions & FormatOptions = {}): string {
    const doc = new DaxDocument(source, options);
    try { return doc.format(options); }
    finally { doc.free(); }
}

export function parse(source: string, options?: ParseOptions): ParseResult {
    const w = reply(wasm.parse(...parseArgs(source, options)));
    return { valid: !!w[3], diagnostics: diagnostics(w, 4) };
}
export function validate(source: string, options?: ParseOptions): boolean {
    return wasm.validate(...parseArgs(source, options));
}
export function references(source: string, options?: ParseOptions): Reference[] {
    const doc = new wasm.DaxDocument(...parseArgs(source, options));
    try { return readReferences(doc); } finally { doc.free(); }
}
function readReferences(doc: wasm.DaxDocument): Reference[] {
    const w = reply(doc.references());
    const strings = payload(w);
    const result = new Array<Reference>((w[0] - header) / 5);
    let cursor = 0;
    for (let i = header, j = 0; i < w[0]; i += 5, j++) {
        const start = w[i], length = w[i + 1], kind = refKinds[w[i + 2]];
        const nameEnd = w[i + 3], qualifierEnd = w[i + 4];
        const name = strings.slice(cursor, nameEnd);
        if (qualifierEnd === 0xffffffff) {
            result[j] = { start, length, kind, name };
            cursor = nameEnd;
        } else {
            result[j] = { start, length, kind, name, qualifier: strings.slice(nameEnd, qualifierEnd) };
            cursor = qualifierEnd;
        }
    }
    return result;
}
export function lex(source: string): LexResult {
    const w = reply(wasm.lex(text(source)));
    const strings = payload(w);
    const tokens = new Array<Token>(w[3]);
    let cursor = 0, i = 4;
    for (let j = 0; j < tokens.length; j++, i += tokenWords) {
        const end = w[i + 7];
        tokens[j] = token(w, i, strings.slice(cursor, end));
        cursor = end;
    }
    return { tokens, diagnostics: diagnostics(w, i) };
}
/** Facts for the first token, or EOF for trivia-only input. */
export function syntaxFacts(source: string): SyntaxFacts {
    return facts(reply(wasm.syntax_facts(text(source))));
}
export function stripComments(source: string): string { return checked(() => wasm.strip_comments(text(source))); }
function identifier(value: string): string {
    if (/[\r\n\u0085\u2028\u2029]/u.test(text(value))) {
        throw new RangeError('DAX identifiers cannot contain line breaks');
    }
    return value;
}
export function quoteTableName(value: string): string { return wasm.quote_table_name(identifier(value)); }
export function quoteBracketedName(value: string): string { return wasm.quote_bracketed_name(identifier(value)); }
export function quoteStringLiteral(value: string): string { return wasm.quote_string_literal(text(value)); }
