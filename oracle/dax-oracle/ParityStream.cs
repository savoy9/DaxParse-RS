using System.Text;
using System.Text.Json;
using Semanticus.Dax;
using Semanticus.Dax.Syntax;
using Semanticus.Dax.Tests;
using Semanticus.Dax.Text;

// Private transport for tools/lex-parity. Same fields/order as eval without
// escaping arbitrary text or requiring a JSON crate in Rust.
internal static class ParityStream
{
    private static readonly UTF8Encoding Utf8 = new(false, true);

    public static void Write(string directory, string path, JsonSerializerOptions json, Func<SyntaxNode, string>? render)
    {
        using var writer = new BinaryWriter(File.Open(path, FileMode.CreateNew, FileAccess.Write), Utf8);
        writer.Write(render == null ? "DAXLEX1"u8 : "DAXCST1"u8);
        foreach (var file in new[] { "cases.jsonl", "bmp.jsonl", "stress.jsonl" })
        {
            foreach (var line in File.ReadLines(Path.Combine(directory, file), Utf8))
            {
                var request = JsonSerializer.Deserialize<Request>(line, json) ?? throw new JsonException();
                if (render == null) WriteCase(writer, request);
                else WriteTree(writer, request, render);
            }
        }
        var index = 0;
        if (render == null) index = LexCases(writer);
        else
        {
            foreach (var (source, options) in ParserFuzzTests.ParseInputs())
            {
                var id = $"fuzz-{index++}";
                try { Utf8.GetByteCount(source); }
                catch (EncoderFallbackException) { continue; }
                WriteTree(writer, new Request(JsonSerializer.SerializeToElement(id), source,
                    options.SourceKind.ToString(), options.AllowLeadingEquals, options.MaximumNestingDepth), render);
            }
            WriteTree(writer, new Request(JsonSerializer.SerializeToElement("boundary-power"),
                string.Concat(Enumerable.Repeat("1^", 10_000)) + "1"), render);
            // Parser lexing ignores fixture-specific limits. Exercise both
            // logical-EOF paths at the actual default thresholds.
            WriteTree(writer, new Request(JsonSerializer.SerializeToElement("boundary-length"),
                "1 + " + new string('x', 1_048_577) + " + 2"), render);
            WriteTree(writer, new Request(JsonSerializer.SerializeToElement("boundary-elements"),
                "1" + new string('\n', 999_999) + "2"), render);
        }
        writer.Write(0); // zero-length ID ends the stream
        writer.Write(index);
    }

    private static int LexCases(BinaryWriter writer)
    {
        var index = 0;
        foreach (var source in FuzzTests.LexInputs())
        {
            var id = $"fuzz-{index++}";
            try { Utf8.GetByteCount(source); }
            catch (EncoderFallbackException) { continue; }
            WriteCase(writer, new Request(JsonSerializer.SerializeToElement(id), source));
        }
        for (int extra = 0; extra <= 1; extra++)
        {
            var source = "\"" + new string('x', 1_048_572 + extra) + "\U0001F600\"";
            WriteCase(writer, new Request(JsonSerializer.SerializeToElement($"boundary-{extra}"), source));
        }
        return index;
    }

    private static void WriteTree(BinaryWriter writer, Request request, Func<SyntaxNode, string> render)
    {
        var kind = Enum.Parse<DaxSourceKind>(request.SourceKind);
        var tree = request.Parse(DaxSourceText.From(request.Source), kind);
        if (tree.Root.ToFullString() != request.Source)
            throw new InvalidDataException($"Oracle round trip failed: {request.Id}");
        Text(writer, request.Id.GetString()!);
        writer.Write((byte)kind);
        writer.Write(request.AllowLeadingEquals);
        writer.Write(request.MaxDepth);
        Text(writer, request.Source);
        Text(writer, render(tree.Root));
        Diagnostics(writer, tree.GetDiagnostics());
    }

    private static void WriteCase(BinaryWriter writer, Request request)
    {
        var result = request.Lex(DaxSourceText.From(request.Source));
        Text(writer, request.Id.GetString()!);
        writer.Write(request.MaxElements);
        writer.Write(request.MaxCandidateLen);
        Text(writer, request.Source);
        writer.Write(result.Tokens.Count);
        foreach (var t in result.Tokens)
        {
            writer.Write((byte)t.Kind);
            writer.Write(t.Span.Start);
            writer.Write(t.Span.Length);
            writer.Write(t.IsTerminated);
            writer.Write(Capture.IsTerminal(t));
            Text(writer, t.ValueText);
            Trivia(writer, t.LeadingTrivia);
            Trivia(writer, t.TrailingTrivia);
        }
        Diagnostics(writer, result.Diagnostics);
    }

    private static void Diagnostics(BinaryWriter writer, IReadOnlyList<DaxDiagnostic> diagnostics)
    {
        writer.Write(diagnostics.Count);
        foreach (var d in diagnostics)
        {
            Text(writer, d.Code);
            writer.Write((byte)d.Severity);
            writer.Write(d.Span.Start);
            writer.Write(d.Span.Length);
        }
    }

    private static void Text(BinaryWriter writer, string text)
    {
        writer.Write(Utf8.GetByteCount(text));
        writer.Write(text.AsSpan());
    }

    private static void Trivia(BinaryWriter writer, IReadOnlyList<DaxTrivia> items)
    {
        writer.Write(items.Count);
        foreach (var t in items)
        {
            writer.Write((byte)t.Kind);
            writer.Write(t.Span.Start);
            writer.Write(t.Span.Length);
            writer.Write(t.IsTerminated);
        }
    }
}
