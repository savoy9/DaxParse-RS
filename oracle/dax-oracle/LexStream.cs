using System.Text;
using System.Text.Json;
using Semanticus.Dax;
using Semanticus.Dax.Tests;
using Semanticus.Dax.Text;

// Private transport for tools/lex-parity. Same fields/order as eval without
// parsing trees, escaping arbitrary text or requiring a JSON crate in Rust.
internal static class LexStream
{
    private static readonly UTF8Encoding Utf8 = new(false, true);

    public static void Write(string directory, string path, JsonSerializerOptions json)
    {
        using var writer = new BinaryWriter(File.Open(path, FileMode.CreateNew, FileAccess.Write), Utf8);
        writer.Write("DAXLEX1"u8);
        foreach (var file in new[] { "cases.jsonl", "bmp.jsonl", "stress.jsonl" })
        {
            foreach (var line in File.ReadLines(Path.Combine(directory, file), Utf8))
            {
                var request = JsonSerializer.Deserialize<Request>(line, json) ?? throw new JsonException();
                WriteCase(writer, request);
            }
        }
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
        writer.Write(0); // zero-length ID ends the stream
        writer.Write(index);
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
        writer.Write(result.Diagnostics.Count);
        foreach (var d in result.Diagnostics)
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
