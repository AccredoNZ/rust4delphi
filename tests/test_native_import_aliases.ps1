$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot '..\src\DelphiRustKit.psm1') -Force

$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('native-import-alias-' + [guid]::NewGuid().ToString('N'))
$oldWindir = [Environment]::GetEnvironmentVariable('WINDIR')
New-Item -ItemType Directory -Path $testRoot | Out-Null
try {
  $systemDirectory = Join-Path $testRoot 'System32'
  New-Item -ItemType Directory -Path $systemDirectory | Out-Null
  foreach ($dll in @('kernel32.dll','kernelbase.dll','ntdll.dll','ucrtbase.dll','msvcrt.dll','oleaut32.dll','user32.dll','advapi32.dll','bcryptprimitives.dll')) {
    New-Item -ItemType File -Path (Join-Path $systemDirectory $dll) | Out-Null
  }
  [Environment]::SetEnvironmentVariable('WINDIR', $testRoot)

  $dumpbin = Join-Path $testRoot 'dumpbin.cmd'
  @('@echo off',
    'if /I "%~nx3"=="kernel32.dll" echo  1  0  00001234  NtAlpha',
    'if /I "%~nx3"=="kernelbase.dll" echo  2  0  00005678  RegBeta') |
    Set-Content -LiteralPath $dumpbin -Encoding ascii

  $undefined = Join-Path $testRoot 'undefined.txt'
  @('                 U RustNativeImport0001','                 U NtAlpha','                 U RegBeta') |
    Set-Content -LiteralPath $undefined -Encoding ascii
  $directMap = Join-Path $testRoot 'direct-map.txt'
  $declarations = Join-Path $testRoot 'native-declarations.inc'
  Prepare-WindowsNativeImports -UndefinedSymbols $undefined -Arch Win64 -Dumpbin $dumpbin -DirectMap $directMap -DelphiDeclarations $declarations | Out-Null

  $map = @{}
  foreach ($line in [IO.File]::ReadLines($directMap)) {
    $fields = $line -split '\s+'
    if ($fields.Count -ne 2) { throw "Malformed direct map line: $line" }
    $map[$fields[0]] = $fields[1]
  }
  if ($map.Count -ne 2) { throw "Expected two direct imports, found $($map.Count)." }
  $aliases = @($map.Values)
  if (@($aliases | Select-Object -Unique).Count -ne $aliases.Count) { throw 'Direct import aliases are not unique.' }
  if ($aliases -contains 'RustNativeImport0001') { throw 'A generated alias collides with a pre-existing undefined symbol.' }

  $declarationMap = @{}
  foreach ($line in [IO.File]::ReadLines($declarations)) {
    if ($line -notmatch "^procedure (?<alias>\w+); cdecl; external '(?<dll>[^']+)' name '(?<export>[^']+)';$") {
      throw "Malformed native declaration: $line"
    }
    $declarationMap[$Matches.alias] = "$($Matches.dll)!$($Matches.export)"
  }
  if ($declarationMap.Count -ne $map.Count) { throw 'The direct map and declaration counts differ.' }
  foreach ($symbol in $map.Keys) {
    $alias = $map[$symbol]
    if (-not $declarationMap.ContainsKey($alias)) { throw "No Delphi declaration for $symbol -> $alias." }
    $expected = switch ($symbol) {
      'NtAlpha' { 'kernel32.dll!NtAlpha' }
      'RegBeta' { 'kernelbase.dll!RegBeta' }
      default { throw "Unexpected direct import: $symbol" }
    }
    if ($declarationMap[$alias] -ne $expected) { throw "Map/declaration provider mismatch for $symbol -> $alias." }
  }
  Write-Output 'PASS: direct import aliases are unique and map to matching declarations.'
}
finally {
  [Environment]::SetEnvironmentVariable('WINDIR', $oldWindir)
  Remove-Item -LiteralPath $testRoot -Recurse -Force
}

