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

function reply(ptr: number): Uint32Array {
    return new Uint32Array(memory.buffer, ptr);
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
            error === 'overlapping edits' ? 'Conflict' : 'InvalidRange');
        throw error;
    }
}

function pack(edits: readonly TextEdit[], single?: Uint32Array): [Uint32Array, string] {
    if (!Array.isArray(edits)) throw new TypeError('Expected an array of edits');
    const count = edits.length;
    const ranges = count === 1 && single ? single : new Uint32Array(3 * count);
    let replacements = '';
    for (let i = 0; i < count; i++) {
        const { start, length, replacement } = edits[i];
        ranges[3 * i] = unit(start);
        ranges[3 * i + 1] = unit(length);
        replacements += text(replacement);
        ranges[3 * i + 2] = unit(replacements.length);
    }
    return [ranges, replacements];
}

export function applyEdits(source: string, edits: readonly TextEdit[]): string {
    const [ranges, replacements] = pack(edits);
    return checked(() => wasm.apply_edits(text(source), ranges, replacements));
}

function parseArgs(source: string, {
    sourceKind = 'Expression', allowLeadingEquals = false, maxDepth = 256,
}: ParseOptions = {}) {
    const kind = kinds.indexOf(sourceKind);
    if (kind < 0) throw coded(new RangeError('Unknown DAX source kind'), 'InvalidOptions');
    if (!Number.isInteger(maxDepth) || maxDepth < 0 || maxDepth > 256) {
        throw coded(new RangeError('maxDepth must be an integer in 0..256'), 'InvalidOptions');
    }
    if (typeof allowLeadingEquals !== 'boolean') throw coded(new TypeError('Expected a boolean'), 'InvalidOptions');
    return [text(source), kind, allowLeadingEquals, maxDepth] as const;
}

export class DaxDocument {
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
        const args = parseArgs(source, options);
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
    applyEdits(edits: readonly TextEdit[]): void {
        const [ranges, replacements] = pack(edits, this.#singleEdit);
        if (!replacements.length && (ranges.length === 3 ? !ranges[1] :
            !ranges.some((n, i) => i % 3 === 1 && n !== 0))) {
            const source = this.source;
            for (let i = 0; i < ranges.length; i += 3) {
                const p = ranges[i];
                if (p > source.length || (p && source.codePointAt(p - 1)! > 0xffff)) {
                    throw coded(new RangeError('Invalid UTF-16 position'), 'InvalidRange');
                }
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
    valid(): boolean { return this.#doc.valid(); }
    diagnostics(): Diagnostic[] { return diagnostics(reply(this.#doc.diagnostics()), header); }
    references(): Reference[] {
        const w = reply(this.#doc.references());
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

export function parse(source: string, options?: ParseOptions): ParseResult {
    const w = reply(wasm.parse(...parseArgs(source, options)));
    return { valid: !!w[3], diagnostics: diagnostics(w, 4) };
}
export function validate(source: string, options?: ParseOptions): boolean {
    return wasm.validate(...parseArgs(source, options));
}
export function references(source: string, options?: ParseOptions): Reference[] {
    const doc = new DaxDocument(source, options);
    try { return doc.references(); } finally { doc.free(); }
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
