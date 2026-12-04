[CmdletBinding()]
param(
  [ValidateSet('win32','win64')][string]$Arch = 'win64',
  [ValidateSet('Rust','Python')][string]$Tool = 'Rust',
  [string]$Studio = 'C:\Program Files (x86)\Embarcadero\Studio\37.0',
  [string]$MsvcTools = 'C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133'
)
$ErrorActionPreference = 'Stop'
$kit = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$fixture = Join-Path $PSScriptRoot 'fixtures\archive-dependencies'
$root = Join-Path $kit "build\auto-dependencies\$Arch-$Tool"
$native = Join-Path $root 'native'
New-Item -ItemType Directory -Force -Path $native | Out-Null
$msvcArch = if ($Arch -eq 'win64') { 'x64' } else { 'x86' }
$compiler = Join-Path $MsvcTools "bin\Hostx64\$msvcArch\cl.exe"
$objects = foreach ($name in @('first','second','leaf','unused')) {
  $object = Join-Path $native "$name.obj"
  & $compiler /nologo /c /Od /GS- /Zl ("/Fo$object") (Join-Path $fixture "$name.c") | Out-Host
  if ($LASTEXITCODE -ne 0) { throw "Could not compile $name" }
  $object
}
foreach ($name in @('fixture_native.lib','fixture_support.lib')) {
  $archive = Join-Path $native $name
  if (Test-Path -LiteralPath $archive) { Remove-Item -LiteralPath $archive -Force }
}
& (Join-Path $Studio 'bin64\llvm-ar.exe') rcs (Join-Path $native 'fixture_native.lib') $objects[0]
if ($LASTEXITCODE -ne 0) { throw 'Could not archive bundled native fixture' }
& (Join-Path $Studio 'bin64\llvm-ar.exe') rcs (Join-Path $native 'fixture_support.lib') @($objects[1..3])
if ($LASTEXITCODE -ne 0) { throw 'Could not archive native fixture' }
$environmentBefore = @{}
foreach ($name in @('RUSTC_BOOTSTRAP','RUSTFLAGS','CARGO_PROFILE_RELEASE_LTO','CARGO_PROFILE_RELEASE_CODEGEN_UNITS','CARGO_PROFILE_RELEASE_OPT_LEVEL','CARGO_PROFILE_RELEASE_PANIC','RUST4DELPHI_ROOT')) {
  $environmentBefore[$name] = @{ Exists=(Test-Path -LiteralPath "Env:$name"); Value=[Environment]::GetEnvironmentVariable($name) }
}
$saved = $env:RUST4DELPHI_TEST_NATIVE
try {
  $env:RUST4DELPHI_TEST_NATIVE = $native
  & (Join-Path $kit 'build.ps1') -Arch $Arch -Tool $Tool -CrateManifest (Join-Path $fixture 'Cargo.toml') -DelphiProject (Join-Path $kit 'examples\starter\delphi\HelloRust.dpr') -EntrySymbol rust_add -BuildRoot $root -Studio $Studio -MsvcTools $MsvcTools -Run
} finally {
  $env:RUST4DELPHI_TEST_NATIVE = $saved
}
foreach ($name in $environmentBefore.Keys) {
  if ((Test-Path -LiteralPath "Env:$name") -ne $environmentBefore[$name].Exists -or [Environment]::GetEnvironmentVariable($name) -cne $environmentBefore[$name].Value) { throw "Build environment was not restored: $name" }
}
$members = @(Get-Content -LiteralPath (Join-Path $root 'objects\archive-members.json') -Raw | ConvertFrom-Json)
foreach ($name in @('first.obj','second.obj','leaf.obj')) {
  if ($name -cnotin $members.Member) { throw "Required member was not resolved: $name" }
}
foreach ($name in @('second.obj','leaf.obj')) {
  $selection = @($members | Where-Object { $_.Member -ceq $name })
  if ($selection.Count -ne 1 -or [IO.Path]::GetFileName($selection[0].Archive) -ne 'fixture_support.lib') { throw "External native archive did not supply $name" }
}
if ('unused.obj' -cin $members.Member) { throw 'Unreferenced archive member was selected' }
$declarations = Get-Content -LiteralPath (Join-Path $root 'native-imports.inc') -Raw
$slots = Get-Content -LiteralPath (Join-Path $root 'bindings.inc') -Raw
if ($declarations -notmatch "external 'ws2_32.dll' name 'htonl'") { throw 'Missing automatically discovered direct Winsock import' }
if ($slots -notmatch "LoadLibraryA\('ws2_32.dll'\)" -or $slots -notmatch "GetProcAddress\(Module, 'htons'\)") { throw 'Missing automatically discovered Winsock import slot' }
if ((Get-Content -LiteralPath (Join-Path $root 'results\application.log') -Raw) -notmatch '20 \+ 22 = 42') { throw 'Native dependency chain returned the wrong result' }
Write-Output "PASS: $Arch $Tool recursive archive selection, unused-member exclusion, direct and slotted Winsock calls."
