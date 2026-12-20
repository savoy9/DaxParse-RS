using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using Semanticus.Dax;
using Semanticus.Dax.Syntax;
using Semanticus.Dax.Tests;
using Semanticus.Dax.Text;

CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
var utf8 = new UTF8Encoding(false, true);
var json = new JsonSerializerOptions
{
    PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
    UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow
};

if (args is ["export-corpus", "--out", var directory])
{
    Export(directory);
    return 0;
}

if (args is ["lex-stream", "--fixtures", var fixtures, "--output", var streamPath])
{
    LexStream.Write(fixtures, streamPath, json);
    return 0;
}

const string usage = "Usage: dax-oracle eval [--input FILE] [--output FILE] | export-corpus --out DIR | lex-stream --fixtures DIR --output FILE";
string? input = null, output = null;
if (args.Length == 0 || args[0] != "eval" || args.Length % 2 == 0)
    throw new ArgumentException(usage);
for (int i = 1; i < args.Length; i += 2)
{
    switch (args[i])
    {
        case "--input" when input is null: input = args[i + 1]; break;
        case "--output" when output is null: output = args[i + 1]; break;
        default: throw new ArgumentException(usage);
    }
}
if (input != null && output != null && string.Equals(Path.GetFullPath(input), Path.GetFullPath(output),
    OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal))
    throw new ArgumentException("Input and output must be distinct files.");
using var reader = new StreamReader(input is null ? Console.OpenStandardInput() : File.OpenRead(input), utf8);
using var writer = new StreamWriter(output is null ? Console.OpenStandardOutput() : File.Create(output), utf8)
    { NewLine = "\n", AutoFlush = output is null };
var success = true;
while (reader.ReadLine() is { } line)
{
    var request = JsonSerializer.Deserialize<Request>(line, json);
    if (request?.Source is null || request.Id.ValueKind is not (JsonValueKind.String or JsonValueKind.Number)
        || !Enum.TryParse<DaxSourceKind>(request.SourceKind, out var kind) || !Enum.IsDefined(kind)
        || request.SourceKind != kind.ToString())
    {
        Console.Error.WriteLine("Expected an id, source string and a single DaxSourceKind name.");
        return 2;
    }
    var source = DaxSourceText.From(request.Source);
    var lex = request.Lex(source);
    // The v1.0.1 parser always re-lexes with DaxLexOptions.Default.
    var tree = DaxSyntaxTree.Parse(source, new DaxParseOptions
    {
        SourceKind = kind,
        AllowLeadingEquals = request.AllowLeadingEquals,
        MaximumNestingDepth = request.MaxDepth
    });
    var roundtrip = tree.Root.ToFullString() == request.Source && Tiles(lex);
    success &= roundtrip;
    writer.WriteLine(JsonSerializer.Serialize(new
    {
        request.Id,
        LexTokens = lex.Tokens.Select(t => new object[] { (byte)t.Kind, t.Span.Start, t.Span.Length,
            t.IsTerminated, Capture.IsTerminal(t), t.ValueText, Trivia(t.LeadingTrivia), Trivia(t.TrailingTrivia) }),
        TreeRender = Render(tree.Root),
        Diagnostics = new { Lex = Diagnostics(lex.Diagnostics), Parse = Diagnostics(tree.GetDiagnostics()) },
        RoundtripOk = roundtrip
    }, json));
}
return success ? 0 : 1;

static IEnumerable<object[]> Trivia(IEnumerable<DaxTrivia> items) => items.Select(t =>
    new object[] { (byte)t.Kind, t.Span.Start, t.Span.Length, t.IsTerminated });

static IEnumerable<object[]> Diagnostics(IEnumerable<DaxDiagnostic> items) => items.Select(d =>
    new object[] { d.Code, (byte)d.Severity, d.Span.Start, d.Span.Length });

static bool Tiles(DaxLexResult result)
{
    int offset = 0;
    bool Match(TextSpan span, string text)
    {
        if (span.Start != offset || !result.Source.Text.AsSpan(offset, span.Length).SequenceEqual(text))
            return false;
        offset += span.Length;
        return true;
    }
    foreach (var token in result.Tokens)
    {
        foreach (var t in token.LeadingTrivia) if (!Match(t.Span, t.Text)) return false;
        if (!Match(token.Span, token.Text)) return false;
        foreach (var t in token.TrailingTrivia) if (!Match(t.Span, t.Text)) return false;
    }
    return offset == result.Source.Length && result.Tokens[^1].Kind == DaxTokenKind.EndOfFileToken;
}

// Numeric depth and FullSpan avoid quadratic indentation and repeated left-spine
// walks for Span on the 200,000-term binary-chain fixtures.
static string Render(SyntaxNode root)
{
    var text = new StringBuilder();
    var pending = new Stack<(SyntaxNode? Node, SyntaxToken Token, int Depth)>();
    pending.Push((root, default, 0));
    while (pending.TryPop(out var item))
    {
        var (node, token, depth) = item;
        var span = node?.FullSpan ?? token.Span;
        text.Append(depth).Append(' ').Append((int)(node?.Kind ?? token.Kind))
            .Append(' ').Append(span.Start).Append(' ').Append(span.Length);
        if (node != null)
        {
            if (node.IsRecoveryNode) text.Append(" RECOVERY");
            if (node.ContainsRecovery) text.Append(" CONTAINS_RECOVERY");
            foreach (var child in node.ChildNodesAndTokens().Reverse())
                pending.Push((child.AsNode(), child.AsToken(), depth + 1));
        }
        else
        {
            if (token.IsMissing) text.Append(" MISSING");
            // Parser recovery prepends one structured trivia to the next accepted token.
            foreach (var trivia in token.LeadingTrivia)
                if (trivia.GetStructure() is { } structure)
                    pending.Push((structure, default, depth + 1));
        }
        if (node?.ContainsDiagnostics ?? token.ContainsDiagnostics) text.Append(" DIAGNOSTICS");
        text.Append('\n');
    }
    return text.ToString();
}

void Export(string path)
{
    var cases = Capture.Run();
    Directory.CreateDirectory(path);
    using var regular = File.CreateText(Path.Combine(path, "cases.jsonl"));
    using var bmp = File.CreateText(Path.Combine(path, "bmp.jsonl"));
    using var stress = File.CreateText(Path.Combine(path, "stress.jsonl"));
    int count = 0, excluded = 0;
    var ids = new Dictionary<string, int>();
    foreach (var (row, suite) in cases)
    {
        try { utf8.GetByteCount(row.Source); }
        catch (EncoderFallbackException) { excluded++; continue; }
        if (row.Source.Length == 1 && row == new Input(row.Source))
        {
            var id = $"BMP-{(int)row.Source[0]:X4}";
            bmp.Write(JsonSerializer.Serialize(new { id, row.Source }, json));
            bmp.Write('\n');
        }
        else
        {
            var file = row.Source.Length >= 1024 ? stress : regular;
            ids[suite] = ids.GetValueOrDefault(suite) + 1;
            var id = $"{suite}-{ids[suite]:D4}";
            var request = new Request(JsonSerializer.SerializeToElement(id), row.Source, row.SourceKind.ToString(),
                row.AllowLeadingEquals, row.MaxDepth, row.MaxElements, row.MaxCandidateLen);
            file.Write(JsonSerializer.Serialize(request, json));
            file.Write('\n');
        }
        count++;
    }
    Console.Error.WriteLine($"Exported {count} distinct requests; excluded {excluded} with unpaired surrogates.");
}

sealed record Request(JsonElement Id, string Source, string SourceKind = nameof(DaxSourceKind.Expression),
    bool AllowLeadingEquals = false, int MaxDepth = 256, int MaxElements = 1_000_000, int MaxCandidateLen = 1_048_576)
{
    public DaxLexResult Lex(DaxSourceText source) => DaxLexer.Lex(source, new DaxLexOptions
    {
        MaximumLexicalElementCount = MaxElements,
        MaximumCandidateLength = MaxCandidateLen
    });
}
