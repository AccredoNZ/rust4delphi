[CmdletBinding()]
param(
  [Parameter(Mandatory)][ValidateSet('win32','win64')][string]$Arch,
  [string]$Studio = 'C:\Program Files (x86)\Embarcadero\Studio\37.0',
  [string]$Python = 'C:\Python314\python.exe',
  [string]$MsvcTools = 'C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133',
  [string]$Cargo = 'cargo',
  [ValidateSet('Python','Rust')][string]$Tool = 'Python'
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$example = Join-Path $repo 'examples\zlib-rs'
$build = Join-Path $repo "build\zlib-$Arch"
$triple = if ($Arch -eq 'win64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
$msvcArch = if ($Arch -eq 'win64') { 'x64' } else { 'x86' }
$dumpbin = Join-Path $MsvcTools "bin\Hostx64\$msvcArch\dumpbin.exe"
$llvm = Join-Path $Studio 'bin64'
$results = Join-Path $build 'results'
$commands = Join-Path $results 'commands.log'
New-Item -ItemType Directory -Force $results | Out-Null
Set-Content -LiteralPath $commands -Value ''
Import-Module (Join-Path $repo 'src\DelphiRustKit.psm1') -Force
$rustTools = ''
if ($Tool -eq 'Rust') {
  & $Cargo build --release --locked --manifest-path (Join-Path $repo 'Cargo.toml') --target-dir (Join-Path $repo 'build\tools-target')
  if ($LASTEXITCODE -ne 0) { throw "Rust tooling build failed: $LASTEXITCODE" }
  $rustTools = Join-Path $repo 'build\tools-target\release\rust4delphi.exe'
}

$oldBootstrap = $env:RUSTC_BOOTSTRAP
$oldFlags = $env:RUSTFLAGS
$oldPrefix = $env:LIBZ_RS_SYS_PREFIX
try {
  $env:RUSTC_BOOTSTRAP = '1'
  $env:RUSTFLAGS = '-C target-feature=+crt-static -Z tls-model=emulated'
  if ($Arch -eq 'win32') { $env:RUSTFLAGS += ' -C force-frame-pointers=yes' }
  $env:LIBZ_RS_SYS_PREFIX = 'rszng_'
  & $Cargo build --locked --release --target $triple --target-dir (Join-Path $repo 'build\zlib-target') --manifest-path (Join-Path $example 'Cargo.toml')
  if ($LASTEXITCODE -ne 0) { throw "Cargo build failed: $LASTEXITCODE" }
} finally {
  $env:RUSTC_BOOTSTRAP = $oldBootstrap
  $env:RUSTFLAGS = $oldFlags
  $env:LIBZ_RS_SYS_PREFIX = $oldPrefix
}

Copy-Item (Join-Path $repo 'src\bindings.inc') (Join-Path $build 'bindings.inc') -Force
Copy-Item (Join-Path $example 'delphi\RustZlib.pas') $build -Force
Copy-Item (Join-Path $PSScriptRoot 'delphi\RustZlibCheck.pas') $build -Force
Copy-Item (Join-Path $PSScriptRoot 'delphi\RustZlibTest.dpr') $build -Force
$archive = Join-Path $repo "build\zlib-target\$triple\release\rustzlib.lib"
$prepared = Prepare-DelphiRustStaticObject -Arch $Arch -RustArchive $archive -EntrySymbol 'rustzlib_compress' `
  -WorkDirectory (Join-Path $build 'objects') -OutputObject (Join-Path $build 'rust.obj') `
  -UndefinedSymbols (Join-Path $build 'undefined.txt') -Bindings (Join-Path $build 'bindings.inc') `
  -NativeDeclarations (Join-Path $build 'native-imports.inc') `
  -RuntimeTemplate (Join-Path $repo 'src\runtime.inc') -RuntimeInclude (Join-Path $build 'runtime.inc') `
  -ArchiveTool (Join-Path $llvm 'llvm-ar.exe') -Nm (Join-Path $llvm 'llvm-nm.exe') `
  -Objcopy (Join-Path $llvm 'llvm-objcopy.exe') -Python $Python `
  -CoffScript (Join-Path $repo 'tools\python\prepare_rust.py') -RustTools $rustTools `
  -ValidateBindingsScript (Join-Path $repo 'tools\python\validate_bindings.py') -Dumpbin $dumpbin `
  -Commands $commands -Results $results

$corpus = Join-Path $build 'corpus'
New-Item -ItemType Directory -Force $corpus | Out-Null
[IO.File]::WriteAllBytes((Join-Path $corpus 'hello.txt'), [Text.Encoding]::UTF8.GetBytes(('Hello from Delphi and zlib-rs. ' * 40)))
[IO.File]::WriteAllBytes((Join-Path $corpus 'bytes.bin'), [byte[]](0..255))

Push-Location $build
try {
  $dcc = Join-Path $Studio "bin\dcc$($Arch.Substring(3)).exe"
  $arguments = @('--no-config','-B')
  $arguments += '-GD'
  $arguments += "-U$Studio\lib\$Arch\release"
  $arguments += 'RustZlibTest.dpr'
  Invoke-Zero 'Link Delphi zlib host' $dcc $arguments (Join-Path $results 'delphi-link.log') $commands $results
  if ($Arch -eq 'win64') {
    Invoke-Win64HostGate -WorkingDirectory $build -Python $Python -RustTools $rustTools `
      -PrepareScript (Join-Path $repo 'tools\python\prepare_rust.py') -OriginalObject $prepared.CombinedObject `
      -InputExe 'RustZlibTest.exe' -MergedExe 'merged.exe' -Map 'RustZlibTest.map' -DerivedPdata $prepared.DerivedPdata `
      -RdataCheck (Join-Path $repo 'tools\python\check_distinct_rdata_refs.py') `
      -MetadataCheck (Join-Path $repo 'tools\python\independent_validate.py') `
      -DirectMap $prepared.DirectMap -NativeDeclarations $prepared.NativeDeclarations `
      -Results $results -Commands $commands
    $exe = '.\merged.exe'
  } else { $exe = '.\RustZlibTest.exe' }
  Publish-DelphiRustSymbols -Map (Join-Path $build 'RustZlibTest.map') -SymbolNames $prepared.SymbolNames -Application (Join-Path $build $exe)
  Invoke-Zero 'Run Delphi zlib comparison' $exe @($corpus) (Join-Path $results 'run.log') $commands $results
  if (-not (Select-String -LiteralPath (Join-Path $results 'run.log') -SimpleMatch 'RustZlibTest PASS' -Quiet)) {
    throw 'Zlib comparison result missing'
  }
  Get-Content (Join-Path $results 'run.log') | Select-Object -Last 5
} finally { Pop-Location }
