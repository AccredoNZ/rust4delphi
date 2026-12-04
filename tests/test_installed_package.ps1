[CmdletBinding()]
param(
  [Parameter(Mandatory)][string]$Package,
  [Parameter(Mandatory)][string]$WorkDirectory
)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$work = [IO.Path]::GetFullPath($WorkDirectory)
if ($work.StartsWith($repo,[StringComparison]::OrdinalIgnoreCase)) { throw 'Installed-package check requires a directory outside the checkout' }
if ((Test-Path -LiteralPath $work) -and @(Get-ChildItem -LiteralPath $work -Force).Count) { throw 'WorkDirectory must be new or empty' }
New-Item -ItemType Directory -Force $work | Out-Null
$results = Join-Path $work 'results'
New-Item -ItemType Directory -Force $results | Out-Null
$source = Join-Path $work 'package'
New-Item -ItemType Directory -Force $source | Out-Null
& tar -xzf ([IO.Path]::GetFullPath($Package)) -C $source
if ($LASTEXITCODE) { throw 'Package extraction failed' }
$manifest = @(Get-ChildItem -LiteralPath $source -Directory | ForEach-Object {Join-Path $_.FullName 'Cargo.toml'})
if ($manifest.Count -ne 1) { throw 'Expected one extracted package' }
$install = Join-Path $work 'install'
& cargo +1.97.0 clean --manifest-path $manifest[0] -p rust4delphi --release --target-dir (Join-Path $repo 'build/installed-package/cargo') *> (Join-Path $results 'clean-package.log')
if ($LASTEXITCODE) { throw 'Package cache reset failed' }
& cargo +1.97.0 install --path (Split-Path $manifest[0]) --root $install --locked --target-dir (Join-Path $repo 'build/installed-package/cargo') *> (Join-Path $results 'install.log')
if ($LASTEXITCODE) { throw 'Packaged source installation failed' }
$tool = Join-Path $install 'bin/rust4delphi.exe'
$resolvedSource = [IO.Path]::GetFullPath($source)
if (-not $resolvedSource.StartsWith($work+'\',[StringComparison]::OrdinalIgnoreCase)) { throw 'Unexpected extracted source path' }
Remove-Item -LiteralPath $resolvedSource -Recurse -Force
$savedCache = $env:LOCALAPPDATA
$savedPrefix = $env:LIBZ_RS_SYS_PREFIX
Push-Location $work
try {
  $env:LOCALAPPDATA = Join-Path $work 'cache'
  $kit = (& $tool kit-path).Trim()
  if ($LASTEXITCODE -or -not (Test-Path (Join-Path $kit 'src/allocator.rs'))) { throw 'Installed kit assets missing' }
  if (Test-Path (Join-Path $kit 'Cargo.toml')) { throw 'Installed kit unexpectedly requires tool sources' }
  $cases = @(
    @{name='starter';project='HelloRust';entry='rust_add';extra=@('-DebugSymbols');expected=@('20 + 22 = 42')},
    @{name='zlib-rs';project='ZlibDemo';entry='rustzlib_compress';extra=@();expected=@('zlib')},
    @{name='shared-allocator';project='SharedAllocator';entry='rust_sum';extra=@('-DelphiAllocator');expected=@('Rust sum: 15','Rust allocations through Delphi: 1; freed: 1')},
    @{name='panic-unwind';project='CaughtPanic';entry='rust_try_sum';extra=@('-PanicUnwind');expected=@('Rust sum: 15','Delphi caught: Rust request failed','Rust call after panic: 15')}
  )
  $runs = @()
  foreach ($case in $cases) {
    $application = Join-Path $work $case.name
    foreach ($item in Get-ChildItem -LiteralPath (Join-Path $repo "examples/$($case.name)") -Recurse -File) {
      if ($item.Extension -notin @('.toml','.lock','.rs','.dpr','.pas')) { continue }
      $destination = Join-Path $application $item.FullName.Substring((Join-Path $repo "examples/$($case.name)").Length+1)
      New-Item -ItemType Directory -Force (Split-Path $destination) | Out-Null
      Copy-Item -LiteralPath $item.FullName -Destination $destination
    }
    foreach ($arch in @('win32','win64')) {
      $env:LIBZ_RS_SYS_PREFIX = if ($case.name -eq 'zlib-rs') { 'rszng_' } else { $savedPrefix }
      $output = Join-Path $application "build/$arch"
      & $tool build -Arch $arch -CrateManifest (Join-Path $application 'Cargo.toml') -DelphiProject (Join-Path $application "delphi/$($case.project).dpr") -EntrySymbol $case.entry -BuildRoot $output -Run @($case.extra) *> (Join-Path $results "$($case.name)-$arch.log")
      if ($LASTEXITCODE) { throw "Installed $($case.name) $arch build failed" }
      $commands = Get-Content (Join-Path $output 'results/commands.log') -Raw
      $applicationLog = Get-Content (Join-Path $output 'results/application.log') -Raw
      if ($commands.Contains($repo) -or $commands.Contains('Build Rust tools')) { throw 'Installed build depends on the source checkout or rebuilds its tools' }
      foreach ($expected in $case.expected) { if (-not $applicationLog.Contains($expected)) { throw "Missing application output: $expected" } }
      $runs += @{example=$case.name;arch=$arch;tool='Rust';result='PASS'}
      if ($case.name -eq 'starter') {
        $pythonOutput = Join-Path $application "build/$arch-python"
        & $tool build -Arch $arch -CrateManifest (Join-Path $application 'Cargo.toml') -DelphiProject (Join-Path $application 'delphi/HelloRust.dpr') -EntrySymbol rust_add -BuildRoot $pythonOutput -Run -Tool Python *> (Join-Path $results "starter-$arch-python.log")
        if ($LASTEXITCODE) { throw "Installed Python $arch build failed" }
        if (-not (Get-Content (Join-Path $pythonOutput 'results/application.log') -Raw).Contains('20 + 22 = 42')) { throw 'Python starter output missing' }
        $runs += @{example='starter';arch=$arch;tool='Python';result='PASS'}
      }
      Write-Output "PASS installed $($case.name) $arch"
    }
  }
  @{package=(Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash;kit=$kit;extracted_source_removed=$true;runs=$runs} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $results 'PASS.json')
} finally {
  Pop-Location
  if ($null -eq $savedCache) { Remove-Item Env:LOCALAPPDATA -ErrorAction SilentlyContinue } else { $env:LOCALAPPDATA = $savedCache }
  if ($null -eq $savedPrefix) { Remove-Item Env:LIBZ_RS_SYS_PREFIX -ErrorAction SilentlyContinue } else { $env:LIBZ_RS_SYS_PREFIX = $savedPrefix }
}
