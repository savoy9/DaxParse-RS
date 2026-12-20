using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using Semanticus.Dax.Syntax;
using Semanticus.Dax.Text;

CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
if (args.Length > 1) throw new ArgumentException("Usage: Bench [SpaceParts fixture directory]");

// Extract the actual pinned tuple literals, not a second handwritten workload.
// Only these public samples and the generated query are handed off on disk.
const string inputs = "tools/bench/obj/inputs";
Directory.CreateDirectory(inputs);
var program = File.ReadAllText(".oracle-ref/dax-parser/samples/Quickstart/Program.cs").ReplaceLineEndings("\n");
var literals = Regex.Matches(program,
    "\\(DaxSourceKind\\.(\\w+), (?:\"\"\"\\n(.*?)\\n {12}\"\"\"|\"([^\"]*)\")\\)", RegexOptions.Singleline);
if (literals.Count != 6) throw new InvalidDataException("Expected six pinned Quickstart literals");
var quick = literals.Select(m => new Input(
    Enum.Parse<DaxSourceKind>(m.Groups[1].Value),
    m.Groups[2].Success ? string.Join('\n', m.Groups[2].Value.Split('\n').Select(line => line[12..])) : m.Groups[3].Value
)).ToArray();
var query = new StringBuilder("DEFINE\n");
for (int i = 0; query.Length < 100_000; i++)
    query.Append($" MEASURE 'Sales'[Metric {i}] = SUM('Sales'[Amount]) + {i}\n");
query.Append("EVALUATE ROW(\"Value\", [Metric 0])");
var large = new Input(DaxSourceKind.Query, query.ToString());
foreach (var (sample, i) in quick.Append(large).Select((s, i) => (s, i)))
{
    var tree = sample.Parse();
    if (tree.Root.ToFullString() != sample.Text) throw new InvalidDataException("Not lossless");
    File.WriteAllText($"{inputs}/{i}.dax", $"{sample.Kind}\n{sample.Text}");
}

Console.WriteLine("case,bytes/row,rows,MB/s,p50_us,p95_us,allocated_B/row,rows/s,check");
Run("quick-parse", quick, 12_000, s => s.Parse().Root.FullSpan.Length);
Run("large-parse", [large], 100, s => s.Parse().Root.FullSpan.Length);
Run("quick-roundtrip", quick, 12_000, RoundTrip);
Run("large-roundtrip", [large], 100, RoundTrip);
if (args.Length == 1)
{
    var files = Directory.GetFiles(args[0], "*.dax").Order(StringComparer.Ordinal).ToArray();
    if (files.Length != 6) throw new InvalidDataException("Expected six external .dax files");
    foreach (var file in files)
        Run(Path.GetFileName(file), [new(DaxSourceKind.Query, File.ReadAllText(file))], 2_000, Rewrite);
}
Run("batch-10000", quick[..4], 10_000, Rename);

static int RoundTrip(Input s)
{
    var text = s.Parse().Root.ToFullString();
    if (text != s.Text) throw new InvalidDataException("Round trip failed");
    return text.Length;
}

static int Rewrite(Input s)
{
    var tree = s.Parse();
    EvaluateStatementSyntax? site = null;
    int count = 0;
    foreach (var n in tree.Root.DescendantNodes())
    {
        count++;
        if (n is EvaluateStatementSyntax statement)
            site = site is null ? statement : throw new InvalidDataException("Multiple EVALUATEs");
    }
    var span = (site ?? throw new InvalidDataException("Missing EVALUATE")).Expression.Span;
    var result = tree.WithChanges(
        new TextChange(new TextSpan(span.Start, 0), "CALCULATETABLE("),
        new TextChange(new TextSpan(span.End, 0), ")"));
    Input.Validate(result);
    return count + result.Root.FullSpan.Length + span.Start * 31 + span.End;
}

static int Rename(Input s)
{
    var tree = s.Parse();
    var token = tree.Root.DescendantTokens().First(t => t.Kind == SyntaxKind.BracketedIdentifierToken);
    var result = tree.WithChanges(new TextChange(token.Span, "[Renamed]"));
    Input.Validate(result);
    return result.Root.FullSpan.Length + token.Span.Start;
}

static void Run(string name, Input[] samples, int rows, Func<Input, int> operation)
{
    var expected = samples.Select(operation).ToArray();
    int warm = rows == 100 ? 12 : 1_200;
    for (int i = 0; i < warm; i++) operation(samples[i % samples.Length]);
    var ticks = new long[rows];
    long bytes = samples.Sum(s => (long)Encoding.UTF8.GetByteCount(s.Text)) * (rows / samples.Length);
    long before = GC.GetAllocatedBytesForCurrentThread();
    long start = Stopwatch.GetTimestamp();
    for (int i = 0; i < rows; i++)
    {
        int j = i % samples.Length;
        long t = Stopwatch.GetTimestamp();
        int check = operation(samples[j]);
        ticks[i] = Stopwatch.GetTimestamp() - t;
        if (check != expected[j]) throw new InvalidDataException("Unstable result");
    }
    double seconds = Stopwatch.GetElapsedTime(start).TotalSeconds;
    long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
    Array.Sort(ticks);
    double P(int p) => ticks[rows * p / 100 - 1] * 1e6 / Stopwatch.Frequency;
    Console.WriteLine($"{name},{(double)bytes/rows:F2},{rows},{bytes/seconds/1e6:F2},{P(50):F3},{P(95):F3},{(double)allocated/rows:F1},{rows/seconds:F0},{expected.Sum()}");
}

record Input(DaxSourceKind Kind, string Text)
{
    private readonly DaxParseOptions options = new() { SourceKind = Kind };

    public DaxSyntaxTree Parse()
    {
        var t = DaxSyntaxTree.Parse(DaxSourceText.From(Text), options);
        Validate(t);
        return t;
    }

    public static void Validate(DaxSyntaxTree t)
    {
        if (t.GetDiagnostics().Count != 0) throw new InvalidDataException("DAX diagnostics");
    }
}
