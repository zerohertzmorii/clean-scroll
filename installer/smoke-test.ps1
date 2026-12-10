# Run only on a fresh disposable GitHub-hosted Windows runner.
# Never overwrite any existing CleanScroll Run entry, and do not start a hook.
param([Parameter(Mandatory=$true)][string]$Setup)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Installer smoke test is restricted to disposable GitHub-hosted runners.'
}
$runPath = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$name = 'CleanScroll'
$root = Join-Path $env:RUNNER_TEMP ("clean-scroll-installer-" + [guid]::NewGuid().ToString('N'))
$own = Join-Path $root 'own'
$other = Join-Path $root 'foreign'
$foreignValue = '"C:\CleanScroll-CI-Foreign-Placeholder\Other.exe" --do-not-run'
function Read-Entry {
    if (!(Test-Path $runPath)) { return $null }
    $key = Get-Item -LiteralPath $runPath
    if ($key.GetValueNames() -notcontains $name) { return $null }
    return $key.GetValue($name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
}
function Run-Process([string]$File, [string[]]$Arguments) {
    $p = Start-Process -FilePath $File -ArgumentList $Arguments -Wait -PassThru
    return $p.ExitCode
}
function Install-Test([string]$Dir) {
    if (Test-Path $Dir) { throw "Nonempty test destination: $Dir" }
    $log = "$Dir-install.log"
    $code = Run-Process $Setup @('/VERYSILENT','/SUPPRESSMSGBOXES','/SP-','/NORESTART','/NOICONS',"/DIR=""$Dir""","/LOG=""$log""")
    if ($code -ne 0) { if (Test-Path $log) { Get-Content $log | Write-Host }; throw "Setup failed: $code" }
    if (!(Test-Path (Join-Path $Dir 'Clean Scroll.exe'))) { throw 'Installed executable missing.' }
}
function Uninstall-Test([string]$Dir) {
    $uninstaller = @(Get-ChildItem -LiteralPath $Dir -Filter 'unins*.exe')
    if ($uninstaller.Count -ne 1) { throw 'Expected exactly one uninstaller.' }
    $log = "$Dir-uninstall.log"
    $code = Run-Process $uninstaller[0].FullName @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',"/LOG=""$log""")
    if ($code -ne 0) { if (Test-Path $log) { Get-Content $log | Write-Host }; throw "Uninstall failed: $code" }
    if (Test-Path (Join-Path $Dir 'Clean Scroll.exe')) { throw 'Uninstall left the executable.' }
    if (!(Select-String -LiteralPath $log -SimpleMatch 'Autostart cleanup completed' -Quiet)) {
        Get-Content $log | Write-Host
        throw 'Autostart cleanup did not report success.'
    }
}
if ($null -ne (Read-Entry)) { throw 'Preexisting CleanScroll Run value; refusing to alter it.' }
New-Item -ItemType Directory -Path $root | Out-Null
if (!(Test-Path $runPath)) { New-Item -Path $runPath -Force | Out-Null }
$ownValue = '"' + (Join-Path $own 'Clean Scroll.exe') + '"'
try {
    Install-Test $own
    if ($null -ne (Read-Entry)) { throw 'Install unexpectedly enabled autostart.' }
    New-ItemProperty -LiteralPath $runPath -Name $name -PropertyType String -Value $ownValue | Out-Null
    Uninstall-Test $own
    if ($null -ne (Read-Entry)) { throw 'Own Run entry survived uninstall.' }

    Install-Test $other
    New-ItemProperty -LiteralPath $runPath -Name $name -PropertyType String -Value $foreignValue | Out-Null
    Uninstall-Test $other
    if ((Read-Entry) -cne $foreignValue) { throw 'Foreign Run entry changed.' }
    Write-Host 'Installer smoke test passed: own entry removed; foreign entry preserved.'
} finally {
    $existing = Read-Entry
    if ($existing -ceq $ownValue -or $existing -ceq $foreignValue) {
        Remove-ItemProperty -LiteralPath $runPath -Name $name
    }
}
