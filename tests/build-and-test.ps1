[CmdletBinding()]
param(
  [Parameter(Mandatory)][ValidateSet('win32','win64')][string]$Arch,
  [switch]$DelphiAllocator,
  [switch]$PanicUnwind,
  [string]$Rustc = 'rustc',
  [string]$BuildRoot = (Join-Path (Split-Path -Parent $PSScriptRoot) 'build')
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
function Resolve-ProofInput {
  param([string]$File)
  $candidates = @((Join-Path $repo "tests\$File"), (Join-Path $repo "src\$File"), (Join-Path $repo "tools\python\$File"), (Join-Path $repo "tools\$File"))
  foreach ($candidate in $candidates) {
    if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
  }
  throw "Proof input missing: $File"
}
function Get-RelativeProofInputs {
  param([string[]]$Files)
  foreach ($file in $Files) { [IO.Path]::GetRelativePath($repo, (Resolve-ProofInput $file)) }
}
if ([IO.Path]::IsPathRooted($Rustc) -and -not (Test-Path -LiteralPath $Rustc -PathType Leaf)) { throw "Rustc must be an existing file: $Rustc" }
$studio = 'C:\Program Files (x86)\Embarcadero\Studio\37.0'
$python = 'C:\Python314\python.exe'
$dumpbinHost = if ($Arch -eq 'win64') { 'x64' } else { 'x86' }
$dumpbin = "C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133\bin\Hostx64\$dumpbinHost\dumpbin.exe"
$cdb = 'C:\Program Files (x86)\Windows Kits\10\Debuggers\x86\cdb.exe'
$rustAllocatorArgs = @()
$dccAllocatorArgs = @()
$passSuffix = ''
if ($DelphiAllocator) {
  $rustAllocatorArgs = @('--cfg','delphi_allocator')
  $dccAllocatorArgs = @('-DDELPHI_RUST_ALLOCATOR')
  $passSuffix = ' delphi_allocator=1'
}
$priorBootstrap = $env:RUSTC_BOOTSTRAP
$priorBacktrace = $env:RUST_BACKTRACE
Import-Module (Join-Path $repo 'src\DelphiRustKit.psm1') -Force

if (Test-Path -LiteralPath $BuildRoot) {
  if ((Get-ChildItem -Force -LiteralPath $BuildRoot | Measure-Object).Count -ne 0) {
    throw "BuildRoot must be new or empty: $BuildRoot"
  }
} else {
  New-Item -ItemType Directory -Force $BuildRoot | Out-Null
}
$BuildRoot = (Resolve-Path $BuildRoot).Path
$results = Join-Path $BuildRoot 'results'
New-Item -ItemType Directory -Force $results | Out-Null
$commands = Join-Path $results 'commands.log'

function Build-Variant {
  param([string]$Name, [bool]$FramePointers)
  $dir = Join-Path $BuildRoot $Name
  New-Item -ItemType Directory $dir | Out-Null
  foreach ($file in $win32Files) { Copy-Item (Resolve-ProofInput $file) $dir }
  Push-Location $dir
  try {
    if ($DelphiAllocator) {
      Test-AllocatorSource -SourceDir $dir -HostFile (Join-Path $dir 'extendedprobe.dpr')
      Test-AllocatorSource -SourceDir $dir -HostFile (Join-Path $dir 'stackprobe.dpr')
    }
    $frameArgs = @()
    if ($FramePointers) { $frameArgs = @('-C','force-frame-pointers=yes') }
    $rustArgs = @('stack.rs','--crate-name','rust','--crate-type','staticlib','--edition','2024','--target','i686-pc-windows-msvc','-C','opt-level=2') + $frameArgs + $rustAllocatorArgs + @('-C','panic=abort','-C','target-feature=+crt-static','-C','lto=fat','-C','codegen-units=1','-Z','tls-model=emulated','--print','native-static-libs','-o','rust.lib')
    Invoke-Zero -Name "$Name Rust staticlib" -Exe $Rustc -Arguments $rustArgs -Log (Join-Path $results "$Name-rust-staticlib.log") -Commands $commands -Results $results
    $member = Get-RustCodegenObject -ArchiveTool "$studio\bin64\llvm-ar.exe" -Archive 'rust.lib' -MemberPattern '^rust\.rust\..*-cgu\.0\.rcgu\.o$' -OriginalObject 'rust-original.obj' -ListLog (Join-Path $results "$Name-list-archive.log") -ExtractLog (Join-Path $results "$Name-extract-object.log") -ListName "$Name list archive" -ExtractName "$Name extract object" -Commands $commands -Results $results
    $stripped = @('_memcpy','_memcmp','_memset','_memmove','_strlen','___emutls_get_address','___CxxFrameHandler3')
    if ($DelphiAllocator) { $stripped += @('_DelphiRustAlloc','_DelphiRustAllocZeroed','_DelphiRustDealloc','_DelphiRustRealloc') }
    Convert-Win32RustSymbols -Nm "$studio\bin64\llvm-nm.exe" -Objcopy "$studio\bin64\llvm-objcopy.exe" -OriginalObject 'rust-original.obj' -Object 'rust.obj' -RenameFile 'rename-symbols.txt' -OriginalUndefinedLog (Join-Path $results "$Name-undefined-original.log") -UndefinedLog (Join-Path $results "$Name-undefined.log") -Bindings 'bindings.inc' -Name $Name -StrippedSymbols $stripped -Commands $commands -Results $results
    Invoke-Zero -Name "$Name disassemble probes" -Exe "$studio\bin64\llvm-objdump.exe" -Arguments @('-d','--disassemble-symbols=_rust_stack_inner,_rust_stack_outer','rust.obj') -Log (Join-Path $results "$Name-disassembly.log") -Commands $commands -Results $results
    $disasm = Get-Content -Raw (Join-Path $results "$Name-disassembly.log")
    if (-not $disasm.Contains('calll')) { throw "$Name nonleaf call absent" }
    if ($FramePointers) {
      $innerExtent = 0x15; $outerExtent = 0x1d
      if (($disasm -notmatch 'pushl\s+%ebp') -or ($disasm -notmatch '(?m)^\s+14:\s+c3') -or ($disasm -notmatch '(?m)^\s+1c:\s+c3')) { throw "$Name frame-pointer layout changed" }
    } else {
      $innerExtent = 0x0f; $outerExtent = 0x17
      if (($disasm -notmatch '(?m)^\s+e:\s+c3') -or ($disasm -notmatch '(?m)^\s+16:\s+c3')) { throw "$Name control function extents changed" }
    }
    Invoke-Zero -Name "$Name Delphi stack link" -Exe "$studio\bin\dcc32.exe" -Arguments (@('--no-config','-B','-GD') + $dccAllocatorArgs + @("-U$studio\lib\win32\release",'stackprobe.dpr')) -Log (Join-Path $results "$Name-delphi-stack-link.log") -Commands $commands -Results $results
    Invoke-Zero -Name "$Name stack walk" -Exe '.\stackprobe.exe' -Arguments @() -Log (Join-Path $results "$Name-stackwalk.log") -Commands $commands -Results $results
    $text = Get-Content -Raw (Join-Path $results "$Name-stackwalk.log")
    $inner = [Convert]::ToUInt32(([regex]::Match($text, 'rust_stack_inner=RVA 0x([0-9A-F]+)')).Groups[1].Value, 16)
    $outer = [Convert]::ToUInt32(([regex]::Match($text, 'rust_stack_outer=RVA 0x([0-9A-F]+)')).Groups[1].Value, 16)
    $frames = @([regex]::Matches($text, 'frame\[\d+\]=RVA 0x([0-9A-F]+)') | ForEach-Object { [Convert]::ToUInt32($_.Groups[1].Value, 16) })
    $innerIndex = [array]::FindIndex($frames, [Predicate[UInt32]]{ param($x) $x -gt $inner -and $x -lt ($inner + $innerExtent) })
    $outerIndex = [array]::FindIndex($frames, [Predicate[UInt32]]{ param($x) $x -gt $outer -and $x -lt ($outer + $outerExtent) })
    if ($FramePointers) {
      if (($innerIndex -lt 0) -or ($outerIndex -le $innerIndex)) { throw "$Name did not capture both Rust frames in order" }
    } elseif (($innerIndex -lt 0) -or ($outerIndex -ne -1)) {
      throw "$Name no-frame-pointer control did not lose only the outer frame"
    }
    "inner_index=$innerIndex outer_index=$outerIndex" | Set-Content (Join-Path $results "$Name-frame-result.txt")

    Invoke-Zero -Name "$Name Delphi allocation link" -Exe "$studio\bin\dcc32.exe" -Arguments (@('--no-config','-B') + $dccAllocatorArgs + @("-U$studio\lib\win32\release",'extendedprobe.dpr')) -Log (Join-Path $results "$Name-delphi-allocation-link.log") -Commands $commands -Results $results
    Invoke-Zero -Name "$Name allocation and TLS" -Exe '.\extendedprobe.exe' -Arguments @() -Log (Join-Path $results "$Name-allocation-tls.log") -Commands $commands -Results $results
    $normal = Get-Content -Raw (Join-Path $results "$Name-allocation-tls.log")
    foreach ($required in @('Delphi 32-bit: 900 String/Vec cycles passed','8 worker threads: TLS isolation and 64-byte alignment passed','Emulated TLS allocations=9, freed=9','Float probe passed: scale=3 half=4.5 measure=12.5,37')) {
      if (-not $normal.Contains($required)) { throw "$Name runtime evidence missing: $required" }
    }
    if ($DelphiAllocator) { Test-AllocatorCounts $normal "$Name runtime" }
    Invoke-PanicGate -WorkingDirectory $dir -Executable '.\stackprobe.exe' -ExecutableLabel 'stackprobe.exe' -CommandLabel $Name -LogPrefix "$Name-panic" -Results $results -Commands $commands -RequireNumericFrame -IncludePanicWord
    Invoke-PanicGate -WorkingDirectory $dir -Executable '.\extendedprobe.exe' -ExecutableLabel 'extendedprobe.exe' -CommandLabel "$Name final EXE" -LogPrefix "$Name-final-exe-panic" -Results $results -Commands $commands -RequireNumericFrame -IncludePanicWord
    Invoke-Zero -Name "$Name stack dependencies" -Exe $dumpbin -Arguments @('/dependents','stackprobe.exe') -Log (Join-Path $results "$Name-stack-dependencies.log") -Commands $commands -Results $results
    Check-Dependencies (Join-Path $results "$Name-stack-dependencies.log") -AllowAdvapi32
    Invoke-Zero -Name "$Name allocation dependencies" -Exe $dumpbin -Arguments @('/dependents','extendedprobe.exe') -Log (Join-Path $results "$Name-allocation-dependencies.log") -Commands $commands -Results $results
    Check-Dependencies (Join-Path $results "$Name-allocation-dependencies.log")
  } finally { Pop-Location }
}

function Invoke-Win64 {
  $files = @(
    'stack.rs','useful.rs','extendedprobe.dpr','runtime.inc','bindings.inc',
    'prepare_rust.py',
    'independent_validate.py','validate_bindings.py','check_stack_offsets.py','check_distinct_rdata_refs.py'
  )
  foreach ($file in $files) { Copy-Item (Resolve-ProofInput $file) (Join-Path $BuildRoot $file) }
  Write-SourceHashes -SourceDir $repo -Results $results -Files @(Get-RelativeProofInputs $files)

  Push-Location $BuildRoot
  try {
    if (Select-String -LiteralPath extendedprobe.dpr -SimpleMatch 'RtlAddFunctionTable' -Quiet) {
      throw 'RtlAddFunctionTable must not appear in the static solution'
    }
    if ($DelphiAllocator) { Test-AllocatorSource -SourceDir $BuildRoot -HostFile (Join-Path $BuildRoot 'extendedprobe.dpr') }
    Invoke-Zero -Name 'Rust staticlib' -Exe $Rustc -Arguments (@('stack.rs','--crate-name','rust','--crate-type','staticlib','--edition','2024','--target','x86_64-pc-windows-msvc','-C','opt-level=2') + $rustAllocatorArgs + @('-C','panic=abort','-C','target-feature=+crt-static','-C','lto=fat','-C','codegen-units=1','-Z','tls-model=emulated','--print','native-static-libs','-o','stack.lib')) -Commands $commands -Results $results
    $member = Get-RustCodegenObject -ArchiveTool "$studio\bin64\llvm-ar.exe" -Archive 'stack.lib' -MemberPattern '^stack\.rust\..*-cgu\.0\.rcgu\.o$' -OriginalObject 'rust-original.obj' -ListLog (Join-Path $results 'list-rust-archive.log') -ExtractLog (Join-Path $results 'extract-rust-object.log') -ListName 'List Rust archive' -ExtractName 'Extract Rust object' -Commands $commands -Results $results
    $count = Invoke-Win64ObjectPrepare -Nm "$studio\bin64\llvm-nm.exe" -Python $python -PrepareScript 'prepare_rust.py' -OriginalObject 'rust-original.obj' -Object 'rust.obj' -Undefined 'undefined.txt' -Bindings 'bindings.inc' -InspectLog (Join-Path $results 'inspect-rust-imports.log') -Results $results -Commands $commands
    Invoke-Zero -Name 'Delphi final link' -Exe "$studio\bin\dcc64.exe" -Arguments (@('--no-config','-B','-GD') + $dccAllocatorArgs + @("-U$studio\lib\win64\release",'extendedprobe.dpr')) -Commands $commands -Results $results
    Invoke-Win64HostGate -WorkingDirectory $BuildRoot -Python $python -PrepareScript 'prepare_rust.py' -OriginalObject 'rust-original.obj' -InputExe 'extendedprobe.exe' -MergedExe 'merged.exe' -Map 'extendedprobe.map' -DerivedPdata $count -RdataCheck 'check_distinct_rdata_refs.py' -MetadataCheck 'independent_validate.py' -Results $results -Commands $commands
    Invoke-Zero -Name 'Run normal integration' -Exe (Join-Path '.' 'merged.exe') -Arguments @() -Log (Join-Path $results 'run-normal-integration.log') -Commands $commands -Results $results
    $normal = Get-Content -Raw (Join-Path $results 'run-normal-integration.log')
    foreach ($required in @("Static Rust unwind records=$count",'Static unwind stack walk passed:','Delphi 64-bit: 900 String/Vec cycles passed','8 worker threads: TLS isolation and 64-byte alignment passed','Emulated TLS allocations=9, freed=9','Float probe passed: scale=3 half=4.5 measure=12.5,37')) {
      if (-not $normal.Contains($required)) { throw "Normal integration evidence missing: $required" }
    }
    if ($DelphiAllocator) { Test-AllocatorCounts $normal 'Normal integration' }
    Invoke-Zero -Name 'Disassemble stack probes' -Exe "$studio\bin64\llvm-objdump.exe" -Arguments @('-d','--disassemble-symbols=rust_stack_inner,rust_stack_outer','rust-original.obj') -Log (Join-Path $results 'disassemble-stack-probes.log') -Commands $commands -Results $results
    Invoke-Zero -Name 'Check stack return offsets' -Exe $python -Arguments @('check_stack_offsets.py',(Join-Path $results 'disassemble-stack-probes.log'),(Join-Path $results 'run-normal-integration.log')) -Log $null -Commands $commands -Results $results
    Invoke-Win64ImageReport -Dumpbin $dumpbin -Image 'merged.exe' -Results $results -Commands $commands
    Invoke-PanicGate -WorkingDirectory $BuildRoot -Executable '.\merged.exe' -ExecutableLabel '.\\merged.exe' -CommandLabel 'Panic' -LogPrefix 'panic' -Results $results -Commands $commands -RequireTenFrames
    "PASS derived_pdata=$count panic_exit=-1073740791$passSuffix" | Set-Content (Join-Path $results 'PASS.txt')
  } finally {
    Pop-Location
  }
}

function Invoke-Win32 {
  $script:win32Files = @('stack.rs','useful.rs','runtime.inc','extendedprobe.dpr','stackprobe.dpr')
  Write-SourceHashes -SourceDir $repo -Results $results -Files @(Get-RelativeProofInputs $win32Files)
  Build-Variant 'frame-pointer' $true
  Build-Variant 'no-frame-pointer-control' $false

  $fp = Join-Path $BuildRoot 'frame-pointer'
  @('sxn bpe','g','.echo ===STACK===','kb','.echo ===EXCEPTION===','!analyze -v','q') | Set-Content -Encoding ascii (Join-Path $fp 'cdb-commands.txt')
  $env:RUST_BACKTRACE = 'full'
  Invoke-Zero -Name 'frame-pointer CDB panic' -Exe $cdb -Arguments @('-o','-G','-cf',(Join-Path $fp 'cdb-commands.txt'),(Join-Path $fp 'stackprobe.exe'),'--panic') -Log (Join-Path $results 'frame-pointer-cdb-panic.log') -Commands $commands -Results $results
  foreach ($required in @('intentional Rust panic from Delphi integration test','ExceptionCode: c0000409','FAST_FAIL_FATAL_APP_EXIT','Stack unwind information not available. Following frames may be wrong.')) {
    if (-not (Select-String -LiteralPath (Join-Path $results 'frame-pointer-cdb-panic.log') -SimpleMatch $required -Quiet)) { throw "CDB evidence missing: $required" }
  }
  "PASS frame-pointer=inner+outer control=inner-only panic_exit=-1073740791$passSuffix" | Set-Content (Join-Path $results 'PASS.txt')
}

function Invoke-UnwindChild {
  param([string]$Name, [string]$Executable, [string[]]$Arguments, [int]$ExpectedExit,
        [string]$ExpectedText, [string]$Results)
  $stdout = Join-Path $Results "$Name.stdout.log"
  $stderr = Join-Path $Results "$Name.stderr.log"
  $launch = @{ FilePath = $Executable; WorkingDirectory = (Split-Path -Parent $Executable);
    RedirectStandardOutput = $stdout; RedirectStandardError = $stderr; PassThru = $true; WindowStyle = 'Hidden' }
  if ($Arguments.Count) { $launch.ArgumentList = $Arguments }
  $exeHash = (Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash
  $process = Start-Process @launch
  Add-Content $commands ("COMMAND {0}: pid={1} exe={2} sha256={3} args={4}" -f $Name,$process.Id,$Executable,$exeHash,(@($Arguments) -join ' '))
  if (-not $process.WaitForExit(60000)) { $process.Kill($true); throw "$Name timed out" }
  Add-Content $commands ("EXIT {0}: {1}" -f $Name,$process.ExitCode)
  if ($process.ExitCode -ne $ExpectedExit) { throw "$Name expected exit $ExpectedExit, got $($process.ExitCode)" }
  if ($ExpectedText -and -not (Select-String -LiteralPath $stdout -SimpleMatch $ExpectedText -Quiet)) {
    throw "$Name output did not contain: $ExpectedText"
  }
}

function Invoke-UnwindRecoveryGate {
  param([string]$Executable, [string]$Name, [string]$Results)
  Invoke-UnwindChild "$Name-single" $Executable @() 0 'PASS single normal=1 panic=1 guard_drops=1 payload_drops=1 panicking=false' $Results
  Invoke-UnwindChild "$Name-repeat" $Executable @('--repeat') 0 'PASS repeat=20 panic=10 normal=10 guard_drops=10 payload_drops=10 panicking=false' $Results
  foreach ($control in @(@('result',21,'result=-999 expected=-998'),@('guard',22,'guard drops=1 expected=0'),
                         @('payload',23,'payload drops=1 expected=0'),@('state',24,'thread::panicking state mismatch'))) {
    Invoke-UnwindChild "$Name-control-$($control[0])" $Executable @("--control-$($control[0])") $control[1] $control[2] $Results
  }
  $utf8 = [Text.Encoding]::UTF8
  $diagnostics = @(
    @{ Name='static'; Mode='--diag-static'; Status=1; Written=$utf8.GetByteCount('static diagnostic'); Required=$utf8.GetByteCount('static diagnostic') },
    @{ Name='owned'; Mode='--diag-owned'; Status=1; Written=$utf8.GetByteCount('owned diagnostic'); Required=$utf8.GetByteCount('owned diagnostic') },
    @{ Name='opaque'; Mode='--diag-opaque'; Status=3; Written=$utf8.GetByteCount('<non-string panic payload>'); Required=$utf8.GetByteCount('<non-string panic payload>') },
    @{ Name='opaque-small'; Mode='--diag-opaque-small'; Status=2; Written=4; Required=$utf8.GetByteCount('<non-string panic payload>') },
    @{ Name='unicode'; Mode='--diag-unicode'; Status=1; Written=$utf8.GetByteCount('unicode diagnostic ☃'); Required=$utf8.GetByteCount('unicode diagnostic ☃') },
    @{ Name='nul'; Mode='--diag-nul'; Status=1; Written=$utf8.GetByteCount("embedded`0nul"); Required=$utf8.GetByteCount("embedded`0nul") },
    @{ Name='exact'; Mode='--diag-exact'; Status=1; Written=$utf8.GetByteCount('owned diagnostic'); Required=$utf8.GetByteCount('owned diagnostic') },
    @{ Name='small'; Mode='--diag-small'; Status=2; Written=4; Required=$utf8.GetByteCount('owned diagnostic') },
    @{ Name='zero'; Mode='--diag-zero'; Status=2; Written=0; Required=$utf8.GetByteCount('unicode diagnostic ☃') },
    @{ Name='unicode-small'; Mode='--diag-unicode-small'; Status=2; Written=19; Required=$utf8.GetByteCount('unicode diagnostic ☃') }
  )
  Invoke-UnwindChild "$Name-diagnostic-repeat" $Executable @('--diag-repeat') 0 'PASS diagnostic repeat normal_between=1 stale_diagnostic=false guard_drops=2 payload_drops=0 panicking=false' $Results
  foreach ($item in $diagnostics) {
    $expected = "PASS diagnostic case=$($item.Mode) status=$($item.Status) written=$($item.Written) required=$($item.Required)"
    Invoke-UnwindChild "$Name-diagnostic-$($item.Name)" $Executable @($item.Mode) 0 $expected $Results
  }
  foreach ($control in @(@('text',31,'diagnostic text mismatch'),@('length',32,'diagnostic lengths/status mismatch'),
                         @('translation',33,'diagnostic translation control'),@('finally',34,'diagnostic finally did not run'),
                         @('cleanup',35,'diagnostic payload cleanup mismatch'),@('state',36,'diagnostic state control'))) {
    Invoke-UnwindChild "$Name-diagnostic-control-$($control[0])" $Executable @("--diag-control-$($control[0])") $control[1] "FAIL $($control[2])" $Results
  }
  if ($DelphiAllocator) {
    foreach ($log in @((Join-Path $Results "$Name-single.stdout.log"),(Join-Path $Results "$Name-repeat.stdout.log"),
                       (Join-Path $Results "$Name-diagnostic-static.stdout.log"),(Join-Path $Results "$Name-diagnostic-repeat.stdout.log"))) {
      $match = [regex]::Match((Get-Content -Raw $log),'Rust global allocator via Delphi: allocs=(\d+) deallocs=(\d+) reallocs=(\d+)')
      if (-not $match.Success -or [long]$match.Groups[1].Value -le 0 -or $match.Groups[1].Value -ne $match.Groups[2].Value) {
        throw "Unwind allocator accounting failed: $log"
      }
    }
  }
}
function Add-RealTypeInfoInclude {
  param([string]$Path)
  $text = Get-Content -Raw -LiteralPath $Path
  if (-not $text.Contains('{$I typeinfo.inc}')) {
    $marker = '{$I runtime.inc}'
    if (-not $text.Contains($marker)) { throw "Runtime include not found in $Path" }
    $directives = $marker + "`r`n" + '{$IFDEF REAL_TYPE_INFO}' + "`r`n" + '{$I unwind_runtime.inc}' + "`r`n" + '{$I typeinfo.inc}' + "`r`n" + '{$ENDIF}'
    $text = $text.Replace($marker, $directives)
    Set-Content -LiteralPath $Path -Value $text -Encoding utf8NoBOM
  }
  if (-not (Select-String -LiteralPath $Path -SimpleMatch '{$I typeinfo.inc}' -Quiet)) { throw "Genuine type-info include missing from $Path" }
  if (-not (Select-String -LiteralPath $Path -SimpleMatch '{$I unwind_runtime.inc}' -Quiet)) { throw "Unwind runtime import include missing from $Path" }
}

function Invoke-UnwindWin32Variant {
  param([string]$Name, [bool]$FramePointers)
  $dir = Join-Path $BuildRoot "unwind-$Name"
  $variantResults = Join-Path $results "unwind-$Name"
  New-Item -ItemType Directory $dir | Out-Null
  New-Item -ItemType Directory $variantResults | Out-Null
  $files = @('stack.rs','useful.rs','runtime.inc','extendedprobe.dpr','stackprobe.dpr','prepare_rust.py')
  foreach ($file in $files) { Copy-Item (Resolve-ProofInput $file) (Join-Path $dir $file) }
  foreach ($file in @('unwind.rs','unwindprobe.dpr','unwind_runtime.inc','typeinfo.inc','extract_typeinfo.py','merge_xdata.py','check_xdata_merge.py')) {
    Copy-Item (Resolve-ProofInput $file) (Join-Path $dir $file)
  }
  foreach ($file in @('extendedprobe.dpr','stackprobe.dpr')) { Add-RealTypeInfoInclude (Join-Path $dir $file) }
  $allocatorDefine = @(); if ($DelphiAllocator) { $allocatorDefine = @('-DDELPHI_RUST_ALLOCATOR') }
  $rustCfg = @(); if ($DelphiAllocator) { $rustCfg = @('--cfg','delphi_allocator') }
  $frameArgs = @(); if ($FramePointers) { $frameArgs = @('-C','force-frame-pointers=yes') }
  Push-Location $dir
  try {
    if ($DelphiAllocator) {
      Test-AllocatorSource -SourceDir $dir -HostFile (Join-Path $dir 'extendedprobe.dpr')
      Test-AllocatorSource -SourceDir $dir -HostFile (Join-Path $dir 'stackprobe.dpr')
      Test-AllocatorSource -SourceDir $dir -HostFile (Join-Path $dir 'unwindprobe.dpr')
    }
    $rustArgs = @('unwind.rs','--crate-name','rust','--crate-type','staticlib','--edition','2024','--target','i686-pc-windows-msvc','-C','opt-level=2') + $frameArgs + $rustCfg + @('-C','panic=unwind','-C','target-feature=+crt-static','-C','lto=fat','-C','codegen-units=1','-Z','tls-model=emulated','--print','native-static-libs','-o','rust.lib')
    Invoke-Zero -Name "$Name Rust unwind staticlib" -Exe $Rustc -Arguments $rustArgs -Log (Join-Path $variantResults "$Name-rust-staticlib.log") -Commands $commands -Results $variantResults
    Get-RustCodegenObject -ArchiveTool "$studio\bin64\llvm-ar.exe" -Archive 'rust.lib' -MemberPattern '^rust\.rust\..*-cgu\.0\.rcgu\.o$' -OriginalObject 'rust-original.obj' -ListLog (Join-Path $variantResults "$Name-list-archive.log") -ExtractLog (Join-Path $variantResults "$Name-extract-object.log") -ListName "$Name list archive" -ExtractName "$Name extract object" -Commands $commands -Results $variantResults | Out-Null
    Get-FileHash -LiteralPath 'rust-original.obj' -Algorithm SHA256 | Select-Object Path,Hash | Format-List | Out-String | Set-Content (Join-Path $variantResults "$Name-rust-original-hash.txt")
    $libcmt = 'C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133\lib\x86\libcmt.lib'
    Invoke-Zero -Name "$Name extract genuine CRT type info" -Exe $python -Arguments @('extract_typeinfo.py','--arch','win32','--libcmt',$libcmt,'--llvm-ar',"$studio\bin64\llvm-ar.exe",'--build-root',$dir) -Log (Join-Path $variantResults "$Name-typeinfo-extract.log") -Commands $commands -Results $variantResults
    Copy-Item 'delete.obj' 'delete-original.obj'
    Invoke-Zero -Name "$Name normalize CRT free import" -Exe "$studio\bin64\llvm-objcopy.exe" -Arguments @('--redefine-sym=_free=free','delete.obj','delete-normalized.obj') -Log (Join-Path $variantResults "$Name-delete-normalize.log") -Commands $commands -Results $variantResults
    Move-Item -LiteralPath 'delete-normalized.obj' -Destination 'delete.obj' -Force
    Invoke-Zero -Name "$Name merge xdata contributions" -Exe $python -Arguments @('merge_xdata.py','rust-original.obj','rust-xdata-merged.obj') -Log (Join-Path $variantResults "$Name-merge-xdata.log") -Commands $commands -Results $variantResults
    Get-FileHash -LiteralPath 'rust-xdata-merged.obj' -Algorithm SHA256 | Select-Object Path,Hash | Format-List | Out-String | Set-Content (Join-Path $variantResults "$Name-merged-object-hash.txt")
    Invoke-Zero -Name "$Name xdata preservation and corruption controls" -Exe $python -Arguments @('check_xdata_merge.py','--corrupt-demo','rust-original.obj','rust-xdata-merged.obj') -Log (Join-Path $variantResults "$Name-xdata-controls.log") -Commands $commands -Results $variantResults
    $renames = @('__CxxThrowException@8 RustCxxThrowException')
    Set-Content -LiteralPath 'panic-renames.txt' -Value $renames -Encoding ascii
    Invoke-Zero -Name "$Name rename panic runtime symbol" -Exe "$studio\bin64\llvm-objcopy.exe" -Arguments @('--redefine-syms=panic-renames.txt','rust-xdata-merged.obj','rust-panic.obj') -Log (Join-Path $variantResults "$Name-panic-renames.log") -Commands $commands -Results $variantResults
    $stripped = @('_memcpy','_memcmp','_memset','_memmove','_strlen','___emutls_get_address','___CxxFrameHandler3')
    if ($DelphiAllocator) { $stripped += @('_DelphiRustAlloc','_DelphiRustAllocZeroed','_DelphiRustDealloc','_DelphiRustRealloc') }
    Convert-Win32RustSymbols -Nm "$studio\bin64\llvm-nm.exe" -Objcopy "$studio\bin64\llvm-objcopy.exe" -OriginalObject 'rust-panic.obj' -Object 'rust.obj' -RenameFile 'rename-symbols.txt' -OriginalUndefinedLog (Join-Path $variantResults "$Name-undefined-original.log") -UndefinedLog (Join-Path $variantResults "$Name-undefined.log") -Bindings 'bindings.inc' -Name $Name -StrippedSymbols $stripped -Commands $commands -Results $variantResults
    Invoke-Zero -Name "$Name disassemble stack probes" -Exe "$studio\bin64\llvm-objdump.exe" -Arguments @('-d','--disassemble-symbols=_rust_stack_inner,_rust_stack_outer','rust.obj') -Log (Join-Path $variantResults "$Name-disassembly.log") -Commands $commands -Results $variantResults
    $disasm = Get-Content -Raw (Join-Path $variantResults "$Name-disassembly.log")
    if (-not $disasm.Contains('calll')) { throw "$Name nonleaf call absent" }
    if ($FramePointers) {
      $innerExtent = 0x15; $outerExtent = 0x1d
      if (($disasm -notmatch 'pushl\s+%ebp') -or ($disasm -notmatch '(?m)^\s+14:\s+c3') -or ($disasm -notmatch '(?m)^\s+1c:\s+c3')) { throw "$Name frame-pointer layout changed" }
    } else {
      $innerExtent = 0x0f; $outerExtent = 0x17
      if (($disasm -notmatch '(?m)^\s+e:\s+c3') -or ($disasm -notmatch '(?m)^\s+16:\s+c3')) { throw "$Name control function extents changed" }
    }
    $dccDefines = @('-DREAL_TYPE_INFO') + $allocatorDefine
    Invoke-Zero -Name "$Name link stack probe" -Exe "$studio\bin\dcc32.exe" -Arguments (@('--no-config','-B','-GD') + $dccDefines + @("-U$studio\lib\win32\release",'stackprobe.dpr')) -Log (Join-Path $variantResults "$Name-stack-link.log") -Commands $commands -Results $variantResults
    Invoke-Zero -Name "$Name run stack walk" -Exe '.\stackprobe.exe' -Arguments @() -Log (Join-Path $variantResults "$Name-stackwalk.log") -Commands $commands -Results $variantResults
    $walk = Get-Content -Raw (Join-Path $variantResults "$Name-stackwalk.log")
    $inner = [Convert]::ToUInt32(([regex]::Match($walk,'rust_stack_inner=RVA 0x([0-9A-F]+)')).Groups[1].Value,16)
    $outer = [Convert]::ToUInt32(([regex]::Match($walk,'rust_stack_outer=RVA 0x([0-9A-F]+)')).Groups[1].Value,16)
    $frames = @([regex]::Matches($walk,'frame\[\d+\]=RVA 0x([0-9A-F]+)') | ForEach-Object { [Convert]::ToUInt32($_.Groups[1].Value,16) })
    $innerIndex = [array]::FindIndex($frames,[Predicate[UInt32]]{ param($x) $x -gt $inner -and $x -lt ($inner + $innerExtent) })
    $outerIndex = [array]::FindIndex($frames,[Predicate[UInt32]]{ param($x) $x -gt $outer -and $x -lt ($outer + $outerExtent) })
    if ($FramePointers) { if (($innerIndex -lt 0) -or ($outerIndex -le $innerIndex)) { throw "$Name Rust frames missing or out of order" } }
    elseif (($innerIndex -lt 0) -or ($outerIndex -ne -1)) { throw "$Name no-frame-pointer control did not lose only the outer frame" }
    Invoke-Zero -Name "$Name link extended runtime probe" -Exe "$studio\bin\dcc32.exe" -Arguments (@('--no-config','-B') + $dccDefines + @("-U$studio\lib\win32\release",'extendedprobe.dpr')) -Log (Join-Path $variantResults "$Name-extended-link.log") -Commands $commands -Results $variantResults
    Invoke-Zero -Name "$Name normal extended runtime" -Exe '.\extendedprobe.exe' -Arguments @() -Log (Join-Path $variantResults "$Name-extended-normal.log") -Commands $commands -Results $variantResults
    $normal = Get-Content -Raw (Join-Path $variantResults "$Name-extended-normal.log")
    foreach ($required in @('Delphi 32-bit: 900 String/Vec cycles passed','8 worker threads: TLS isolation and 64-byte alignment passed','Emulated TLS allocations=9, freed=9','Float probe passed: scale=3 half=4.5 measure=12.5,37')) { if (-not $normal.Contains($required)) { throw "$Name missing runtime evidence: $required" } }
    if ($DelphiAllocator) { Test-AllocatorCounts $normal "$Name unwind runtime" }
    Invoke-PanicGate -WorkingDirectory $dir -Executable '.\stackprobe.exe' -ExecutableLabel 'stackprobe.exe' -CommandLabel $Name -LogPrefix "$Name-stack-panic" -Results $variantResults -Commands $commands -RequireNumericFrame -IncludePanicWord
    Invoke-PanicGate -WorkingDirectory $dir -Executable '.\extendedprobe.exe' -ExecutableLabel 'extendedprobe.exe' -CommandLabel "$Name extended EXE" -LogPrefix "$Name-extended-panic" -Results $variantResults -Commands $commands -RequireNumericFrame -IncludePanicWord
    Invoke-Zero -Name "$Name stack dependencies" -Exe $dumpbin -Arguments @('/dependents','stackprobe.exe') -Log (Join-Path $variantResults "$Name-stack-dependencies.log") -Commands $commands -Results $variantResults
    Check-Dependencies (Join-Path $variantResults "$Name-stack-dependencies.log") -AllowAdvapi32
    Invoke-Zero -Name "$Name extended dependencies" -Exe $dumpbin -Arguments @('/dependents','extendedprobe.exe') -Log (Join-Path $variantResults "$Name-extended-dependencies.log") -Commands $commands -Results $variantResults
    Check-Dependencies (Join-Path $variantResults "$Name-extended-dependencies.log")
    Invoke-Zero -Name "$Name link unwind recovery probe" -Exe "$studio\bin\dcc32.exe" -Arguments (@('--no-config','-B') + $dccDefines + @("-U$studio\lib\win32\release",'unwindprobe.dpr')) -Log (Join-Path $variantResults "$Name-recovery-link.log") -Commands $commands -Results $variantResults
    Invoke-UnwindRecoveryGate (Join-Path $dir 'unwindprobe.exe') $Name $variantResults
    Invoke-Zero -Name "$Name recovery dependencies" -Exe $dumpbin -Arguments @('/dependents','unwindprobe.exe') -Log (Join-Path $variantResults "$Name-recovery-dependencies.log") -Commands $commands -Results $variantResults
    Check-Dependencies (Join-Path $variantResults "$Name-recovery-dependencies.log") -AllowAdvapi32
    Invoke-PanicGate -WorkingDirectory $dir -Executable '.\unwindprobe.exe' -ExecutableLabel 'unwindprobe.exe' -CommandLabel "$Name recovery fatal panic" -LogPrefix "$Name-recovery-fatal" -Results $variantResults -Commands $commands -RequireNumericFrame -IncludePanicWord
  } finally { Pop-Location }
}

function Invoke-UnwindWin64 {
  $dir = Join-Path $BuildRoot 'unwind-win64'; $variantResults = Join-Path $results 'unwind-win64'
  New-Item -ItemType Directory $dir | Out-Null; New-Item -ItemType Directory $variantResults | Out-Null
  foreach ($file in @('stack.rs','useful.rs','extendedprobe.dpr','runtime.inc','bindings.inc','prepare_rust.py','validate_bindings.py','check_stack_offsets.py')) { Copy-Item (Resolve-ProofInput $file) (Join-Path $dir $file) }
  foreach ($file in @('unwind.rs','unwindprobe.dpr','unwind_runtime.inc','typeinfo.inc','extract_typeinfo.py','independent_validate_unwind.py','check_unwind_rdata_refs.py')) { Copy-Item (Resolve-ProofInput $file) (Join-Path $dir $file) }
  Add-RealTypeInfoInclude (Join-Path $dir 'extendedprobe.dpr')
  if ($DelphiAllocator) { Test-AllocatorSource -SourceDir $dir -HostFile (Join-Path $dir 'extendedprobe.dpr'); Test-AllocatorSource -SourceDir $dir -HostFile (Join-Path $dir 'unwindprobe.dpr') }
  $dccDefines = @('-DREAL_TYPE_INFO') + $(if ($DelphiAllocator) { @('-DDELPHI_RUST_ALLOCATOR') } else { @() })
  $rustCfg = @(); if ($DelphiAllocator) { $rustCfg = @('--cfg','delphi_allocator') }
  Push-Location $dir
  try {
    $rustArgs = @('unwind.rs','--crate-name','rust','--crate-type','staticlib','--edition','2024','--target','x86_64-pc-windows-msvc','-C','opt-level=2') + $rustCfg + @('-C','panic=unwind','-C','target-feature=+crt-static','-C','lto=fat','-C','codegen-units=1','-Z','tls-model=emulated','--print','native-static-libs','-o','stack.lib')
    Invoke-Zero -Name 'unwind win64 Rust staticlib' -Exe $Rustc -Arguments $rustArgs -Log (Join-Path $variantResults 'rust-staticlib.log') -Commands $commands -Results $variantResults
    Get-RustCodegenObject -ArchiveTool "$studio\bin64\llvm-ar.exe" -Archive 'stack.lib' -MemberPattern '^stack\.rust\..*-cgu\.0\.rcgu\.o$' -OriginalObject 'rust-original.obj' -ListLog (Join-Path $variantResults 'list-archive.log') -ExtractLog (Join-Path $variantResults 'extract-object.log') -ListName 'Unwind win64 list archive' -ExtractName 'Unwind win64 extract object' -Commands $commands -Results $variantResults | Out-Null
    Get-FileHash -LiteralPath 'rust-original.obj' -Algorithm SHA256 | Select-Object Path,Hash | Format-List | Out-String | Set-Content (Join-Path $variantResults 'rust-original-hash.txt')
    $libcmt = 'C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133\lib\x64\libcmt.lib'
    Invoke-Zero -Name 'unwind win64 extract genuine CRT type info' -Exe $python -Arguments @('extract_typeinfo.py','--arch','win64','--libcmt',$libcmt,'--llvm-ar',"$studio\bin64\llvm-ar.exe",'--build-root',$dir) -Log (Join-Path $variantResults 'typeinfo-extract.log') -Commands $commands -Results $variantResults
    $count = Invoke-Win64ObjectPrepare -Nm "$studio\bin64\llvm-nm.exe" -Python $python -PrepareScript 'prepare_rust.py' -OriginalObject 'rust-original.obj' -Object 'rust.obj' -Undefined 'undefined.txt' -Bindings 'bindings.inc' -InspectLog (Join-Path $variantResults 'inspect-imports.log') -Results $variantResults -Commands $commands
    Invoke-Zero -Name 'unwind win64 Delphi extended link' -Exe "$studio\bin\dcc64.exe" -Arguments (@('--no-config','-B','-GD') + $dccDefines + @("-U$studio\lib\win64\release",'extendedprobe.dpr')) -Log (Join-Path $variantResults 'extended-link.log') -Commands $commands -Results $variantResults
    New-Item -ItemType Directory (Join-Path $variantResults 'extended-image') | Out-Null
    Invoke-Win64HostGate -WorkingDirectory $dir -Python $python -PrepareScript 'prepare_rust.py' -OriginalObject 'rust-original.obj' -InputExe 'extendedprobe.exe' -MergedExe 'merged-extended.exe' -Map 'extendedprobe.map' -DerivedPdata $count -RdataCheck 'check_unwind_rdata_refs.py' -MetadataCheck 'independent_validate_unwind.py' -Results $variantResults -Commands $commands
    Invoke-Zero -Name 'unwind win64 required .data corruption control' -Exe $python -Arguments @('independent_validate_unwind.py','--require-data-relocation','--corrupt-demo','rust-original.obj','merged-extended.exe','extendedprobe.map','extendedprobe.exe') -Log (Join-Path $variantResults 'data-relocation-control.log') -Commands $commands -Results $variantResults
    Invoke-Zero -Name 'unwind win64 normal extended runtime' -Exe '.\merged-extended.exe' -Arguments @() -Log (Join-Path $variantResults 'extended-normal.log') -Commands $commands -Results $variantResults
    $normal = Get-Content -Raw (Join-Path $variantResults 'extended-normal.log')
    foreach ($required in @("Static Rust unwind records=$count",'Static unwind stack walk passed:','Delphi 64-bit: 900 String/Vec cycles passed','8 worker threads: TLS isolation and 64-byte alignment passed','Emulated TLS allocations=9, freed=9','Float probe passed: scale=3 half=4.5 measure=12.5,37')) { if (-not $normal.Contains($required)) { throw "Unwind win64 missing runtime evidence: $required" } }
    if ($DelphiAllocator) { Test-AllocatorCounts $normal 'Unwind win64 runtime' }
    Invoke-Zero -Name 'unwind win64 disassemble stack probes' -Exe "$studio\bin64\llvm-objdump.exe" -Arguments @('-d','--disassemble-symbols=rust_stack_inner,rust_stack_outer','rust-original.obj') -Log (Join-Path $variantResults 'disassemble-stack.log') -Commands $commands -Results $variantResults
    Invoke-Zero -Name 'unwind win64 stack offsets' -Exe $python -Arguments @('check_stack_offsets.py',(Join-Path $variantResults 'disassemble-stack.log'),(Join-Path $variantResults 'extended-normal.log')) -Log $null -Commands $commands -Results $variantResults
    Invoke-Win64ImageReport -Dumpbin $dumpbin -Image 'merged-extended.exe' -Results (Join-Path $variantResults 'extended-image') -Commands $commands
    Invoke-PanicGate -WorkingDirectory $dir -Executable '.\merged-extended.exe' -ExecutableLabel '.\merged-extended.exe' -CommandLabel 'Unwind extended panic' -LogPrefix 'extended-panic' -Results $variantResults -Commands $commands -RequireTenFrames
    Invoke-Zero -Name 'unwind win64 recovery host link' -Exe "$studio\bin\dcc64.exe" -Arguments (@('--no-config','-B','-GD') + $dccDefines + @("-U$studio\lib\win64\release",'unwindprobe.dpr')) -Log (Join-Path $variantResults 'recovery-link.log') -Commands $commands -Results $variantResults
    New-Item -ItemType Directory (Join-Path $variantResults 'recovery-image') | Out-Null
    Invoke-Win64HostGate -WorkingDirectory $dir -Python $python -PrepareScript 'prepare_rust.py' -OriginalObject 'rust-original.obj' -InputExe 'unwindprobe.exe' -MergedExe 'merged-recovery.exe' -Map 'unwindprobe.map' -DerivedPdata $count -RdataCheck 'check_unwind_rdata_refs.py' -MetadataCheck 'independent_validate_unwind.py' -Results (Join-Path $variantResults 'recovery-image') -Commands $commands
    Invoke-Zero -Name 'unwind win64 recovery .data corruption control' -Exe $python -Arguments @('independent_validate_unwind.py','--require-data-relocation','--corrupt-demo','rust-original.obj','merged-recovery.exe','unwindprobe.map','unwindprobe.exe') -Log (Join-Path $variantResults 'recovery-data-relocation-control.log') -Commands $commands -Results $variantResults
    Invoke-UnwindRecoveryGate (Join-Path $dir 'merged-recovery.exe') 'unwind-win64' $variantResults
    Invoke-Zero -Name 'unwind win64 recovery dependencies' -Exe $dumpbin -Arguments @('/dependents','merged-recovery.exe') -Log (Join-Path $variantResults 'recovery-dependencies.log') -Commands $commands -Results $variantResults
    Check-Dependencies (Join-Path $variantResults 'recovery-dependencies.log') -AllowAdvapi32
    Invoke-PanicGate -WorkingDirectory $dir -Executable '.\merged-recovery.exe' -ExecutableLabel '.\merged-recovery.exe' -CommandLabel 'Unwind recovery fatal panic' -LogPrefix 'recovery-fatal' -Results $variantResults -Commands $commands -RequireTenFrames
  } finally { Pop-Location }
}

function Invoke-PanicUnwind {
  $unwindFiles = @('build-and-test.ps1','DelphiRustKit.psm1','stack.rs','useful.rs','runtime.inc','prepare_rust.py',
    'extendedprobe.dpr','stackprobe.dpr','unwind.rs','unwindprobe.dpr',
    'typeinfo.inc','unwind_runtime.inc','extract_typeinfo.py','merge_xdata.py',
    'check_xdata_merge.py','independent_validate_unwind.py','check_unwind_rdata_refs.py')
  $hashResults = Join-Path $results 'unwind-source'
  New-Item -ItemType Directory $hashResults | Out-Null
  Write-SourceHashes -SourceDir $repo -Results $hashResults -Files @(Get-RelativeProofInputs $unwindFiles)
  if ($Arch -eq 'win64') { Invoke-UnwindWin64 } else {
    Invoke-UnwindWin32Variant 'frame-pointer' $true
    Invoke-UnwindWin32Variant 'no-frame-pointer-control' $false
    $fp = Join-Path $BuildRoot 'unwind-frame-pointer'
    $fpResults = Join-Path $results 'unwind-frame-pointer'
    @('sxn bpe','g','.echo ===STACK===','kb','.echo ===EXCEPTION===','!analyze -v','q') | Set-Content -Encoding ascii (Join-Path $fp 'cdb-commands.txt')
    $priorBacktrace = $env:RUST_BACKTRACE; $env:RUST_BACKTRACE = 'full'
    try {
      Invoke-Zero -Name 'unwind win32 frame-pointer CDB fatal panic' -Exe $cdb -Arguments @('-o','-G','-cf',(Join-Path $fp 'cdb-commands.txt'),(Join-Path $fp 'stackprobe.exe'),'--panic') -Log (Join-Path $fpResults 'cdb-fatal-panic.log') -Commands $commands -Results $results
      foreach ($required in @('intentional Rust panic from Delphi integration test','ExceptionCode: c0000409','FAST_FAIL_FATAL_APP_EXIT','Stack unwind information not available. Following frames may be wrong.')) { if (-not (Select-String -LiteralPath (Join-Path $fpResults 'cdb-fatal-panic.log') -SimpleMatch $required -Quiet)) { throw "Unwind Win32 CDB evidence missing: $required" } }
    } finally { $env:RUST_BACKTRACE = $priorBacktrace }
  }
}

try {
  $env:RUSTC_BOOTSTRAP = '1'
  if ($Arch -eq 'win64') { Invoke-Win64 } else { Invoke-Win32 }
  if ($PanicUnwind) {
    Move-Item -LiteralPath (Join-Path $results 'PASS.txt') -Destination (Join-Path $results 'abort-baseline-PASS.txt')
    Invoke-PanicUnwind
    "PASS abort_baseline=1 panic_unwind=1$passSuffix" | Set-Content (Join-Path $results 'PASS.txt')
  }
} finally {
  $env:RUSTC_BOOTSTRAP = $priorBootstrap
  $env:RUST_BACKTRACE = $priorBacktrace
}
