#requires -Version 5.1
# Preview payloads from the pinned hosted checkout only. Never include client evidence.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$CandidateExe,
    [Parameter(Mandatory=$true)][string]$Setup,
    [Parameter(Mandatory=$true)][string]$OutputDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not [Environment]::Is64BitProcess) {
    throw 'Release packaging requires hosted Windows CI.'
}
$repo = Split-Path -Parent $PSScriptRoot
$head = (& git -C $repo rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0 -or $head -cne $env:GITHUB_SHA -or $head -notmatch '^[0-9a-f]{40}$') {
    throw 'Checkout identity mismatch.'
}
$docs = @('README.md','LICENSE','CHANGELOG.md','docs/v0.27-preview.md')
& git -C $repo diff --exit-code HEAD -- $docs
if ($LASTEXITCODE -ne 0) { throw 'Release documents differ from committed source.' }
foreach ($doc in $docs) {
    & git -C $repo ls-files --error-unmatch -- $doc | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Untracked release document: $doc" }
    $text = Get-Content -LiteralPath (Join-Path $repo $doc) -Raw
    if ($text -match '(?i)[A-Z]:[\\/]+Users[\\/]+[^\\/\s]+' -or
        $text -match '(?i)/(?:home|Users)/[^/\s]+' -or
        $text -match '(?i)github_pat_[A-Za-z0-9_]{40,}|gh[pousr]_[A-Za-z0-9]{30,}|AKIA[A-Z0-9]{16}|-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----') {
        throw "Potential private data in release document: $doc"
    }
}
$exe = Get-Item -LiteralPath $CandidateExe
$installer = Get-Item -LiteralPath $Setup
foreach ($file in @($exe,$installer)) {
    $v = $file.VersionInfo
    if ($v.FileMajorPart -ne 0 -or $v.FileMinorPart -ne 27 -or
        $v.FileBuildPart -ne 0 -or $v.FilePrivatePart -ne 0) {
        throw "Unexpected binary version: $($file.Name)"
    }
}
$out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $out) { throw 'Release output directory already exists.' }
$stage = Join-Path $env:RUNNER_TEMP ('clean-scroll-package-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $out,$stage | Out-Null
try {
    $portable = Join-Path $out 'Clean-Scroll-0.27-Portable.zip'
    $setupCopy = Join-Path $out 'Clean-Scroll-0.27-Setup.exe'
    $notes = Join-Path $out 'RELEASE-NOTES.md'
    Copy-Item -LiteralPath $exe.FullName -Destination (Join-Path $stage 'Clean Scroll.exe')
    foreach ($doc in @('README.md','LICENSE','CHANGELOG.md')) {
        Copy-Item -LiteralPath (Join-Path $repo $doc) -Destination (Join-Path $stage $doc)
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($stage,$portable,[IO.Compression.CompressionLevel]::Optimal,$false)
    $zip = [IO.Compression.ZipFile]::OpenRead($portable)
    try {
        $expected = @('CHANGELOG.md','Clean Scroll.exe','LICENSE','README.md') | Sort-Object
        $actual = @($zip.Entries | ForEach-Object { $_.FullName } | Sort-Object)
        if (($actual -join '|') -cne ($expected -join '|')) { throw 'Unexpected ZIP entry list.' }
        $entry = $zip.GetEntry('Clean Scroll.exe')
        $stream = $entry.Open()
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            $inside = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','')
            if ($inside -cne (Get-FileHash -LiteralPath $exe.FullName -Algorithm SHA256).Hash) { throw 'Portable executable differs from tested build.' }
        } finally { $sha.Dispose(); $stream.Dispose() }
    } finally { $zip.Dispose() }
    Copy-Item -LiteralPath $installer.FullName -Destination $setupCopy
    if ((Get-FileHash -LiteralPath $setupCopy -Algorithm SHA256).Hash -cne (Get-FileHash -LiteralPath $installer.FullName -Algorithm SHA256).Hash) {
        throw 'Packaged installer differs from tested build.'
    }
    Copy-Item -LiteralPath (Join-Path $repo 'docs/v0.27-preview.md') -Destination $notes
    $items = @(Get-Item -LiteralPath $portable,$setupCopy,$notes | ForEach-Object {
        [ordered]@{ name = $_.Name; bytes = $_.Length; sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
    })
    $checksums = Join-Path $out 'SHA256SUMS.txt'
    $items | ForEach-Object { "$($_.sha256.ToLowerInvariant())  $($_.name)" } |
        Set-Content -LiteralPath $checksums -Encoding ASCII
    $items += [ordered]@{ name = 'SHA256SUMS.txt'; bytes = (Get-Item -LiteralPath $checksums).Length
        sha256 = (Get-FileHash -LiteralPath $checksums -Algorithm SHA256).Hash }
    [ordered]@{
        version = '0.27.0'; channel = 'preview candidate'; commit = $head
        runner = $env:ImageOS; runner_image = $env:ImageVersion
        rust = '1.100.0-x86_64-pc-windows-gnu'; signed = $false
        full_client_acceptance = $false
        executable_sha256 = (Get-FileHash -LiteralPath $exe.FullName -Algorithm SHA256).Hash
        assets = $items
    } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $out 'RELEASE-IDENTITY.json') -Encoding UTF8
    $expectedOutput = @('Clean-Scroll-0.27-Portable.zip','Clean-Scroll-0.27-Setup.exe','RELEASE-NOTES.md','SHA256SUMS.txt','RELEASE-IDENTITY.json') | Sort-Object
    $actualOutput = @(Get-ChildItem -LiteralPath $out -Force | ForEach-Object { $_.Name } | Sort-Object)
    if (($actualOutput -join '|') -cne ($expectedOutput -join '|')) { throw 'Unexpected release output list.' }
    Write-Host 'Preview packages built from exact tested binary and explicit document allowlist.'
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force
}
