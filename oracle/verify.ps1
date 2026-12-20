# PowerShell 7; run after setup-oracle.ps1 and dotnet build.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$project = Join-Path $PSScriptRoot 'dax-oracle'
$fixtures = Join-Path $PSScriptRoot '..\fixtures'
$scratch = Join-Path $project "obj\verify-$([guid]::NewGuid())"
$counts = @{ cases = 3441; bmp = 63488; stress = 52 }
$diagnostics = 'messages.tsv','diagnostics.tsv'
try {
    dotnet run --no-build --project $project -- export-diagnostics --out $scratch
    if ($LASTEXITCODE) { throw 'Diagnostic export failed' }
    foreach ($name in $diagnostics) {
        if ((Get-FileHash (Join-Path $fixtures $name)).Hash -ne (Get-FileHash (Join-Path $scratch $name)).Hash) {
            throw "$name differs from the pinned diagnostic fixtures"
        }
    }
    Write-Output 'Diagnostic messages and ordered UTF-16 spans matched'
    dotnet run --no-build --project $project -- export-corpus --out $scratch
    if ($LASTEXITCODE) { throw 'Export failed' }
    foreach ($name in $counts.Keys) {
        $file = Join-Path $scratch "$name.jsonl"
        $original = Join-Path $fixtures "$name.jsonl"
        if ((Get-FileHash $original).Hash -ne (Get-FileHash $file).Hash) {
            throw "$name differs from the committed corpus"
        }
        $output = Join-Path $scratch "$name.out"
        dotnet run --no-build --project $project -- eval --input $file --output $output
        if ($LASTEXITCODE) { throw "$name evaluation failed" }
        $n = 0
        foreach ($line in [IO.File]::ReadLines($output)) {
            if (!$line.EndsWith(',"roundtrip_ok":true}')) { throw "$name failed at row $($n+1)" }
            $n++
        }
        if ($n -ne $counts[$name]) { throw "Unexpected $name count: $n" }
        Write-Output "${name}: $n round trips"
    }

    foreach ($invalid in 'Query, Measure','10') {
        $answer = @{id = 1; source = '1'; source_kind = $invalid} | ConvertTo-Json -Compress |
            dotnet run --no-build --project $project -- eval 2>$null
        if ($LASTEXITCODE -ne 2 -or $answer) { throw "Accepted invalid source_kind: $invalid" }
    }
    Write-Output 'Rejected composite and numeric source kinds'
    $recovery = '{"id":1,"source":"f(g(1))","max_depth":1}' |
        dotnet run --no-build --project $project -- eval | ConvertFrom-Json
    if ($LASTEXITCODE -or !$recovery.tree_render.Contains("6 1 3 0 MISSING DIAGNOSTICS`n6 2 3 0 MISSING`n")) {
        throw 'Coincident missing tokens lost their independent diagnostic flags'
    }

    # One supplementary scalar distinguishes UTF-16 units from both bytes and scalars.
    $pair = [char]::ConvertFromUtf32(0x1F600)
    $answers = 0,1 | ForEach-Object {
        @{id = $_; source = '"' + ('a' * (1048572 + $_)) + $pair + '"'} | ConvertTo-Json -Compress
    } | dotnet run --no-build --project $project -- eval | ConvertFrom-Json
    if ($LASTEXITCODE -or $answers.Count -ne 2 -or !$answers[0].roundtrip_ok -or !$answers[1].roundtrip_ok -or
        $answers[0].diagnostics.lex.Count -ne 0 -or $answers[0].lex_tokens[0][2] -ne 1048576 -or
        !$answers[1].lex_tokens[0][4] -or $answers[1].diagnostics.lex[0][0] -ne 'DAXL1007' -or
        $answers[1].diagnostics.lex[0][3] -ne 1048577) { throw 'UTF-16 candidate boundary failed' }
    Write-Output 'UTF-16 candidate boundary: accepted at 1048576, terminal at 1048577'
} finally {
    if (Test-Path -LiteralPath $scratch) {
        foreach ($name in $diagnostics) {
            $file = Join-Path $scratch $name
            if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file }
        }
        foreach ($name in $counts.Keys) {
            foreach ($extension in 'jsonl','out') {
                $file = Join-Path $scratch "$name.$extension"
                if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file }
            }
        }
        [IO.Directory]::Delete($scratch)
    }
}
