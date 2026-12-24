# Run only on a fresh disposable GitHub-hosted Windows runner.
# Never overwrite any existing CleanScroll Run entry, and do not start a hook.
param([Parameter(Mandatory=$true)][string]$Setup)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Installer smoke test is restricted to disposable GitHub-hosted runners.'
}
$runPath = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$name = 'CleanScroll'
$uninstallRoot = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$legacyKey = Join-Path $uninstallRoot 'CleanScroll-0.26_is1'
$currentKey = Join-Path $uninstallRoot 'CleanScroll-0.27_is1'
$legacyOwned = $false
$legacySnapshot = $null
$settingsKey = 'HKCU:\Software\CleanScroll'
$settingsSnapshot = $null
$root = Join-Path $env:RUNNER_TEMP ("clean-scroll-installer-" + [guid]::NewGuid().ToString('N'))
$own = Join-Path $root 'own'
$other = Join-Path $root 'foreign'
$legacy = Join-Path $root 'legacy'
$duplicate = Join-Path $root 'duplicate'
$occupied = Join-Path $root 'occupied'
$foreignValue = '"C:\CleanScroll-CI-Foreign-Placeholder\Other.exe" --do-not-run'
function Read-Entry {
    if (!(Test-Path $runPath)) { return $null }
    $key = Get-Item -LiteralPath $runPath
    if ($key.GetValueNames() -notcontains $name) { return $null }
    return $key.GetValue($name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
}
function RegistrySnapshot([string]$Path) {
    if (!(Test-Path -LiteralPath $Path)) { throw "Expected registry key missing: $Path" }
    $key = Get-Item -LiteralPath $Path
    $values = [ordered]@{}
    foreach ($n in ($key.GetValueNames() | Sort-Object)) {
        $values[$n] = [ordered]@{
            kind = $key.GetValueKind($n).ToString()
            value = $key.GetValue($n, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        }
    }
    return ($values | ConvertTo-Json -Compress -Depth 4)
}
function Assert-Legacy {
    if ((RegistrySnapshot $settingsKey) -cne $settingsSnapshot) { throw 'Shared SettingsV1 changed.' }
    if ((RegistrySnapshot $legacyKey) -cne $legacySnapshot) { throw 'Legacy registration changed.' }
    if ((Get-FileHash -LiteralPath (Join-Path $legacy 'sentinel.txt') -Algorithm SHA256).Hash -cne $legacyHash) {
        throw 'Legacy file changed.'
    }
}
function Refuse-Test([string]$Dir, [string]$Expected) {
    $log = Join-Path $root ("refused-" + [guid]::NewGuid().ToString('N') + '.log')
    $code = Run-Process $Setup @('/VERYSILENT','/SUPPRESSMSGBOXES','/SP-','/NORESTART','/NOICONS',"/DIR=""$Dir""","/LOG=""$log""")
    if ($code -eq 0 -or (Test-Path -LiteralPath (Join-Path $Dir 'Clean Scroll.exe'))) {
        throw "Unsafe setup acceptance: $Expected"
    }
    if (!(Test-Path -LiteralPath $log) -or !(Select-String -LiteralPath $log -SimpleMatch "Clean Scroll setup refused: $Expected" -Quiet)) {
        throw "Refusal not attributed to the expected guard: $Expected (exit $code)"
    }
    Assert-Legacy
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
    if (!(Test-Path -LiteralPath $currentKey)) { throw 'Version 0.27 uninstall record missing.' }
    if ((Get-ItemProperty -LiteralPath $currentKey -Name DisplayVersion).DisplayVersion -cne '0.27.0') { throw 'Wrong registered version.' }
    if ((Get-Item -LiteralPath (Join-Path $Dir 'Clean Scroll.exe')).VersionInfo.FileMinorPart -ne 27) {
        throw 'Wrong installed executable version.'
    }
    Assert-Legacy
}
function Uninstall-Test([string]$Dir) {
    $uninstaller = @(Get-ChildItem -LiteralPath $Dir -Filter 'unins*.exe')
    if ($uninstaller.Count -ne 1) { throw 'Expected exactly one uninstaller.' }
    $log = "$Dir-uninstall.log"
    $code = Run-Process $uninstaller[0].FullName @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',"/LOG=""$log""")
    if ($code -ne 0) { if (Test-Path $log) { Get-Content $log | Write-Host }; throw "Uninstall failed: $code" }
    if (Test-Path (Join-Path $Dir 'Clean Scroll.exe')) { throw 'Uninstall left the executable.' }
    if (Test-Path -LiteralPath $currentKey) { throw 'Uninstall left the 0.27 registration.' }
    Assert-Legacy
    if (!(Select-String -LiteralPath $log -SimpleMatch 'Autostart cleanup completed' -Quiet)) {
        Get-Content $log | Write-Host
        throw 'Autostart cleanup did not report success.'
    }
}
if ($null -ne (Read-Entry) -or (Test-Path -LiteralPath $legacyKey) -or (Test-Path -LiteralPath $currentKey) -or (Test-Path -LiteralPath $settingsKey)) {
    throw 'Preexisting Clean Scroll state; refusing to alter it.'
}
New-Item -ItemType Directory -Path $root | Out-Null
if (!(Test-Path $runPath)) { New-Item -Path $runPath -Force | Out-Null }
$ownValue = '"' + (Join-Path $own 'Clean Scroll.exe') + '"'
try {
    # Exact shared SettingsV1 fixture: version 1, disabled, fine on,
    # Fluid selected, speed 125%, smoothing 180 ms. No running app.
    New-Item -Path $settingsKey | Out-Null
    New-ItemProperty -LiteralPath $settingsKey -Name SettingsV1 -PropertyType Binary -Value ([byte[]](1,0,1,1,125,0,180,0)) | Out-Null
    $settingsSnapshot = RegistrySnapshot $settingsKey
    # Synthetic legacy registration and file, not a second actual installed build.
    if (!(Test-Path -LiteralPath $uninstallRoot)) { New-Item -Path $uninstallRoot -Force | Out-Null }
    New-Item -ItemType Directory -Path $legacy | Out-Null
    Set-Content -LiteralPath (Join-Path $legacy 'sentinel.txt') -Value 'Disposable legacy fixture' -Encoding ASCII
    $legacyHash = (Get-FileHash -LiteralPath (Join-Path $legacy 'sentinel.txt') -Algorithm SHA256).Hash
    New-Item -Path $legacyKey | Out-Null
    $legacyOwned = $true
    New-ItemProperty -LiteralPath $legacyKey -Name DisplayName -PropertyType String -Value 'Clean Scroll 0.26 (CI fixture)' | Out-Null
    New-ItemProperty -LiteralPath $legacyKey -Name InstallLocation -PropertyType String -Value ($legacy + '\') | Out-Null
    New-ItemProperty -LiteralPath $legacyKey -Name UninstallString -PropertyType String -Value ('"' + (Join-Path $legacy 'not-a-real-uninstaller.exe') + '"') | Out-Null
    $legacySnapshot = RegistrySnapshot $legacyKey
    New-Item -ItemType Directory -Path $occupied | Out-Null
    Set-Content -LiteralPath (Join-Path $occupied 'sentinel.txt') -Value 'Existing path' -Encoding ASCII
    $occupiedHash = (Get-FileHash -LiteralPath (Join-Path $occupied 'sentinel.txt') -Algorithm SHA256).Hash
    Refuse-Test $legacy 'The selected path belongs to the older version.'
    Refuse-Test $occupied 'The selected path already exists.'
    if ((Get-FileHash -LiteralPath (Join-Path $occupied 'sentinel.txt') -Algorithm SHA256).Hash -cne $occupiedHash) {
        throw 'Existing destination file changed.'
    }

    Install-Test $own
    $currentSnapshot = RegistrySnapshot $currentKey
    Refuse-Test $duplicate 'Clean Scroll 0.27 is already registered.'
    if ((RegistrySnapshot $currentKey) -cne $currentSnapshot) { throw 'Duplicate setup changed current registration.' }
    if ($null -ne (Read-Entry)) { throw 'Install unexpectedly enabled autostart.' }
    New-ItemProperty -LiteralPath $runPath -Name $name -PropertyType String -Value $ownValue | Out-Null
    Uninstall-Test $own
    if ($null -ne (Read-Entry)) { throw 'Own Run entry survived uninstall.' }

    Install-Test $other
    New-ItemProperty -LiteralPath $runPath -Name $name -PropertyType String -Value $foreignValue | Out-Null
    Uninstall-Test $other
    if ((Read-Entry) -cne $foreignValue) { throw 'Foreign Run entry changed.' }
    Assert-Legacy
    Write-Host 'SettingsV1 bytes preserved across installation, refusal and uninstallation.'
    Write-Host 'Installer smoke test passed: version isolation with synthetic legacy record, duplicate and occupied destination refusal, own entry removed; foreign entry preserved.'
} finally {
    if ($null -ne $settingsSnapshot -and (Test-Path -LiteralPath $settingsKey)) {
        if ((RegistrySnapshot $settingsKey) -ceq $settingsSnapshot -and @(Get-ChildItem -LiteralPath $settingsKey).Count -eq 0) {
            Remove-Item -LiteralPath $settingsKey
        } else { Write-Warning 'Settings fixture changed; preserving it for diagnosis.' }
    }
    $existing = Read-Entry
    if ($existing -ceq $ownValue -or $existing -ceq $foreignValue) {
        Remove-ItemProperty -LiteralPath $runPath -Name $name
    }
    if ($legacyOwned -and $null -ne $legacySnapshot -and (Test-Path -LiteralPath $legacyKey) -and
        (RegistrySnapshot $legacyKey) -cne $legacySnapshot) { throw 'Legacy fixture changed; preserving it for diagnosis.' }
    if ($legacyOwned -and $null -ne $legacySnapshot -and (Test-Path -LiteralPath $legacyKey)) {
        Remove-Item -LiteralPath $legacyKey
    }
}
