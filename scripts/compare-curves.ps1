#requires -Version 5.1
# Compare model work using the exact same harness and compiler on both revisions.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ReferenceRoot,
    [Parameter(Mandatory = $true)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$candidateRoot = Split-Path $PSScriptRoot
$reference = (Resolve-Path -LiteralPath $ReferenceRoot).Path
$out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
[void][IO.Directory]::CreateDirectory($out)
$referenceScripts = Join-Path $reference 'scripts'
[void][IO.Directory]::CreateDirectory($referenceScripts)
$referenceHarness = Join-Path $referenceScripts 'curve-workload.rs'
$candidateHarness = Join-Path $PSScriptRoot 'curve-workload.rs'
if (Test-Path -LiteralPath $referenceHarness) {
    if ((Get-FileHash -LiteralPath $referenceHarness).Hash -ne (Get-FileHash -LiteralPath $candidateHarness).Hash) {
        throw 'Reference already contains a different curve harness.'
    }
} else { Copy-Item -LiteralPath $candidateHarness -Destination $referenceHarness }
foreach ($revision in @('reference', 'candidate')) {
    $root = if ($revision -eq 'reference') { $reference } else { $candidateRoot }
    $binary = Join-Path ([IO.Path]::GetTempPath()) ("CleanScroll-$revision-curves-" + [Guid]::NewGuid().ToString('N') + '.exe')
    & rustc +1.100.0-x86_64-pc-windows-gnu --edition=2021 -O --target x86_64-pc-windows-gnu `
        (Join-Path $root 'scripts/curve-workload.rs') -o $binary
    if ($LASTEXITCODE -ne 0) { throw "Could not compile $revision curves." }
    & $binary | Set-Content -LiteralPath (Join-Path $out "$revision-curves.csv") -Encoding utf8
    if ($LASTEXITCODE -ne 0) { throw "$revision curve workload failed." }
    Remove-Item -LiteralPath $binary
}
$before = @(Import-Csv -LiteralPath (Join-Path $out 'reference-curves.csv'))
$after = @(Import-Csv -LiteralPath (Join-Path $out 'candidate-curves.csv'))
if ($before.Count -ne $after.Count) { throw 'Curve scenario count changed.' }
$fewerFrames = 0
for ($i = 0; $i -lt $before.Count; $i++) {
    foreach ($field in @('profile', 'delta', 'speed', 'smoothing_ms', 'step_ms', 'output', 'output_frames')) {
        if ($before[$i].$field -ne $after[$i].$field) { throw "Curve $i changed $field." }
    }
    if ([Math]::Abs([double]$before[$i].remaining - [double]$after[$i].remaining) -gt 1e-8) {
        throw "Curve $i changed residual distance."
    }
    if ([int]$after[$i].frames -gt [int]$before[$i].frames) { throw "Curve $i needs more frames." }
    if ([int]$after[$i].frames -lt [int]$before[$i].frames) { $fewerFrames++ }
}
"Curve comparison: $($before.Count) scenarios; $fewerFrames use fewer model frames; distance and nonzero frame counts preserved."
foreach ($revision in @('reference', 'candidate')) {
    Import-Csv -LiteralPath (Join-Path $out "$revision-curves.csv") |
        Where-Object { $_.delta -eq '120' -and $_.speed -eq '100' -and $_.smoothing_ms -eq '160' -and $_.step_ms -eq '12' } |
        ForEach-Object { "$revision $($_.profile): frames=$($_.frames), output_frames=$($_.output_frames), output=$($_.output), remaining=$($_.remaining)" }
}
