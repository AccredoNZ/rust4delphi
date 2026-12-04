[CmdletBinding()]
param(
  [Parameter(Mandatory)][ValidateSet('win32','win64')][string]$Arch,
  [Parameter(Mandatory)][string]$BaseRoot,
  [Parameter(Mandatory)][string]$ControlRoot,
  [switch]$DelphiAllocator
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$BaseRoot = (Resolve-Path $BaseRoot).Path
if (Test-Path -LiteralPath $ControlRoot) {
  if ((Get-ChildItem -Force -LiteralPath $ControlRoot | Measure-Object).Count -ne 0) {
    throw "ControlRoot must be new or empty: $ControlRoot"
  }
} else {
  New-Item -ItemType Directory -Force $ControlRoot | Out-Null
}
$ControlRoot = (Resolve-Path $ControlRoot).Path
$Results = Join-Path $ControlRoot 'results'
New-Item -ItemType Directory -Force $Results | Out-Null
$Commands = Join-Path $Results 'commands.log'

$studio = 'C:\Program Files (x86)\Embarcadero\Studio\37.0'
$kitDir = Split-Path -Parent $PSScriptRoot
Import-Module (Join-Path $kitDir 'src\DelphiRustKit.psm1') -Force

$variant = if ($Arch -eq 'win64') { '' } else { 'frame-pointer' }
$baseDir = if ($variant) { Join-Path $BaseRoot $variant } else { $BaseRoot }
if (-not (Test-Path -LiteralPath $baseDir -PathType Container)) { throw "Float build variant missing: $baseDir" }
$symbol = if ($Arch -eq 'win64') { '_fltused' } else { '__fltused' }
$runtimePattern = if ($Arch -eq 'win64') {
  '\{\$IFDEF CPUX64\}\r?\nvar\r?\n\s*_fltused: Integer = \$9875;\r?\n\{\$ENDIF\}\r?\n?'
} else {
  '\{\$IFDEF CPUX86\}\r?\nvar\r?\n\s*__fltused: Integer = \$9875;\r?\n\{\$ENDIF\}\r?\n?'
}

foreach ($file in @('extendedprobe.dpr','runtime.inc','bindings.inc','rust.obj','rust-original.obj')) {
  $sourceFile = Join-Path $baseDir $file
  if (-not (Test-Path -LiteralPath $sourceFile -PathType Leaf)) { throw "Float build input missing: $sourceFile" }
  Copy-Item -LiteralPath $sourceFile -Destination (Join-Path $ControlRoot $file)
}
$runtimePath = Join-Path $ControlRoot 'runtime.inc'
$runtime = [IO.File]::ReadAllText($runtimePath)
$updatedRuntime = [regex]::Replace($runtime, $runtimePattern, '')
if ($updatedRuntime -eq $runtime) { throw "Could not remove $symbol definition from control runtime" }
[IO.File]::WriteAllText($runtimePath, $updatedRuntime, (New-Object Text.UTF8Encoding($false)))

$nm = "$studio\bin64\llvm-nm.exe"
$originalObject = Join-Path $ControlRoot 'rust-original.obj'
$undefinedLog = Join-Path $Results 'undefined-float.log'
Invoke-Zero -Name 'Inspect float undefined symbol' -Exe $nm -Arguments @('-u',$originalObject) -Log $undefinedLog -Commands $Commands -Results $Results
if (-not (Select-String -LiteralPath $undefinedLog -SimpleMatch $symbol -Quiet)) {
  throw "Float object did not reference required symbol: $symbol"
}

$dcc = if ($Arch -eq 'win64') { "$studio\bin\dcc64.exe" } else { "$studio\bin\dcc32.exe" }
$libArch = if ($Arch -eq 'win64') { 'win64' } else { 'win32' }
$dccArgs = @('--no-config','-B','-GD')
if ($DelphiAllocator) { $dccArgs += '-DDELPHI_RUST_ALLOCATOR' }
$dccArgs += "-U$studio\lib\$libArch\release"
$dccArgs += 'extendedprobe.dpr'
$linkLog = Join-Path $Results 'missing-float-definition-link.log'
Add-Content $Commands ("COMMAND missing float definition link: exe={0} args={1}" -f ($dcc | ConvertTo-Json -Compress),(@($dccArgs) | ConvertTo-Json -Compress))
Push-Location $ControlRoot
try {
  $saved = $ErrorActionPreference
  $global:LASTEXITCODE = $null
  try {
    $ErrorActionPreference = 'Continue'
    & $dcc @dccArgs *> $linkLog
    $code = $LASTEXITCODE
  } finally {
    $ErrorActionPreference = $saved
  }
} finally {
  Pop-Location
}
Add-Content $Commands ("EXIT missing float definition link: {0}" -f $code)
if (($null -eq $code) -or ($code -eq 0)) { throw 'Missing float definition control unexpectedly linked' }
$diagnostic = Get-Content -Raw $linkLog
if ($diagnostic -notmatch '(?i)E2065' -or $diagnostic -notmatch [regex]::Escape($symbol)) {
  throw "Missing float definition control did not report E2065 for $symbol"
}

"PASS float-symbol=$symbol link_exit=$code diagnostic=E2065" | Set-Content (Join-Path $Results 'PASS.txt')
