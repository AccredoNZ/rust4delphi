$ErrorActionPreference = 'Stop'
$kit = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
Import-Module (Join-Path $kit 'src\DelphiRustKit.psm1') -Force
$root = Join-Path $kit ('build\native-discovery-test-' + [guid]::NewGuid().ToString('N'))
$system = Join-Path $root 'System32'
New-Item -ItemType Directory -Force -Path $system | Out-Null
$savedWindir = $env:WINDIR
$cache = $null
try {
  $env:WINDIR = $root
  foreach ($name in @('kernel32.dll','kernelbase.dll','ntdll.dll','ucrtbase.dll','msvcrt.dll','oleaut32.dll','user32.dll','advapi32.dll','bcryptprimitives.dll','uncommon.dll','compat.dll')) {
    New-Item -ItemType File -Path (Join-Path $system $name) | Out-Null
  }
  $dumpbin = Join-Path $root 'dumpbin.cmd'
  @('@echo off', 'set "calllog=%~dp0calls.txt"', ':next', 'if "%~1"=="" exit /b 0',
    'if /I "%~x1"==".dll" (', 'echo Dump of file %~1',
    'if /I "%~nx1"=="uncommon.dll" echo 1 0 00001234 GetAdditional',
    'if /I "%~nx1"=="uncommon.dll" echo 2 1 00005678 OtherNative',
    'if /I "%~nx1"=="uncommon.dll" echo 3 2 00006789 GetAmbiguous',
    'if /I "%~nx1"=="ambiguous.dll" echo 3 2 00006789 GetAmbiguous',
    'if /I "%~nx1"=="compat.dll" echo 1 0 GetAdditional ^(forwarded to uncommon.GetAdditional^)',
    'echo %~nx1>>"%calllog%"', ')', 'shift', 'goto next') | Set-Content -LiteralPath $dumpbin -Encoding ascii
  $key = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($system))).Substring(0,16)
  $cache = Join-Path $kit "build\tools\windows-exports\Win64-$key.json"
  $undefined = Join-Path $root 'undefined.txt'
  $map = Join-Path $root 'native.map'
  $declarations = Join-Path $root 'native.inc'
  ' U GetAdditional' | Set-Content -LiteralPath $undefined
  Prepare-WindowsNativeImports -UndefinedSymbols $undefined -Arch Win64 -Dumpbin $dumpbin -DirectMap $map -DelphiDeclarations $declarations | Out-Null
  if ((Get-Content -LiteralPath $declarations -Raw) -notmatch "external 'uncommon.dll' name 'GetAdditional'") { throw 'Export forwarding did not resolve the actual provider' }
  if (-not (Test-Path -LiteralPath $cache)) { throw 'Export index was not cached' }
  Clear-Content -LiteralPath (Join-Path $root 'calls.txt')
  ' U __imp_OtherNative' | Set-Content -LiteralPath $undefined
  $bindings = Join-Path $root 'bindings.inc'
  Set-Content -LiteralPath $bindings -Value ''
  Prepare-WindowsImportSlots -UndefinedSymbols $undefined -Arch Win64 -Dumpbin $dumpbin -Bindings $bindings
  if ((Get-Content -LiteralPath $bindings -Raw) -notmatch "LoadLibraryA\('uncommon.dll'\)") { throw 'Additional import slot was not bound' }
  if ('uncommon.dll' -in @(Get-Content -LiteralPath (Join-Path $root 'calls.txt'))) { throw 'Cached export lookup rescanned additional DLLs' }
  Set-Content -LiteralPath (Join-Path $system 'uncommon.dll') -Value 'changed DLL'
  Clear-Content -LiteralPath (Join-Path $root 'calls.txt')
  Prepare-WindowsImportSlots -UndefinedSymbols $undefined -Arch Win64 -Dumpbin $dumpbin -Bindings $bindings
  if ('uncommon.dll' -notin @(Get-Content -LiteralPath (Join-Path $root 'calls.txt'))) { throw 'DLL change did not invalidate the export cache' }
  '{}' | Set-Content -LiteralPath $cache
  Clear-Content -LiteralPath (Join-Path $root 'calls.txt')
  Prepare-WindowsImportSlots -UndefinedSymbols $undefined -Arch Win64 -Dumpbin $dumpbin -Bindings $bindings
  if ('uncommon.dll' -notin @(Get-Content -LiteralPath (Join-Path $root 'calls.txt'))) { throw 'Malformed cache was not regenerated' }
  ' U __imp_MissingNative' | Set-Content -LiteralPath $undefined
  $rejected = $false
  try { Prepare-WindowsImportSlots -UndefinedSymbols $undefined -Arch Win64 -Dumpbin $dumpbin -Bindings $bindings } catch {
    if ($_.Exception.Message -notmatch 'MissingNative') { throw }
    $rejected = $true
  }
  if (-not $rejected) { throw 'Missing native export was accepted' }
  New-Item -ItemType File -Path (Join-Path $system 'ambiguous.dll') | Out-Null
  ' U GetAmbiguous' | Set-Content -LiteralPath $undefined
  $rejected = $false
  try { Prepare-WindowsNativeImports -UndefinedSymbols $undefined -Arch Win64 -Dumpbin $dumpbin -DirectMap $map -DelphiDeclarations $declarations | Out-Null } catch {
    if ($_.Exception.Message -notmatch 'Ambiguous native export GetAmbiguous') { throw }
    $rejected = $true
  }
  if (-not $rejected) { throw 'Ambiguous native export was accepted' }
  Write-Output 'PASS: additional providers, forwarded exports, import slots, cache reuse, DLL-change invalidation, malformed-cache recovery, missing-export rejection, and ambiguity rejection.'
} finally {
  $env:WINDIR = $savedWindir
  if ($cache -and (Test-Path -LiteralPath $cache)) { Remove-Item -LiteralPath $cache -Force }
  $resolvedRoot = [IO.Path]::GetFullPath($root)
  if (-not $resolvedRoot.StartsWith((Join-Path $kit 'build\native-discovery-test-'),[StringComparison]::OrdinalIgnoreCase)) { throw 'Unexpected test cleanup path' }
  Remove-Item -LiteralPath $resolvedRoot -Recurse -Force
}
