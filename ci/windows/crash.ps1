# What the mesh kernels do on the WARP the test executables find: each test of the kernels which
# makes or runs them, in a process of its own; for one which dies its last stage
# (VOXSTRATA_KERNEL_TRACE) and, from the event log and the debugger where there is one, the module
# it died in. It says what it finds and fails nothing: the tests decide.
param([string]$Title)
$ErrorActionPreference = 'Continue'
$env:VOXSTRATA_KERNEL_TRACE = '1'
$env:VOXSTRATA_GOLDEN = 'skip'
$began = Get-Date
"== $Title"
$windows = "$env:SystemRoot\System32\d3d10warp.dll"
if (Test-Path $windows) { "the WARP of Windows: $((Get-Item $windows).VersionInfo.FileVersionRaw)" }
$crate = Get-Content 'target/test-executables.txt' |
    Where-Object { (Split-Path $_ -Leaf) -match '^(voxstrata_kernels|mesh)-' -and $_ -match 'voxstrata-kernels' }
$dead = $null
foreach ($exe in $crate) {
    $beside = Join-Path (Split-Path $exe) 'd3d10warp.dll'
    if (Test-Path $beside) { "beside $(Split-Path $exe -Leaf): $((Get-Item $beside).VersionInfo.FileVersionRaw)" }
    $tests = & $exe --list --format terse | Where-Object { $_ -match ': test$' } |
        ForEach-Object { $_ -replace ': test$', '' }
    foreach ($test in $tests) {
        $said = & $exe --exact $test 2>&1 | ForEach-Object { "$_" }
        $code = $LASTEXITCODE
        if ($code -eq 0) { "ok    $test"; continue }
        $stage = $said | Where-Object { $_ -like 'mesh kernels*' } | Select-Object -Last 1
        "DIED  $test (0x$('{0:x8}' -f $code)) at: $stage"
        if (-not $dead) { $dead = @($exe, $test) }
    }
}
if ($dead) {
    # the shaders optimised (a debug build has FXC skip it): does it die then too?
    $env:WGPU_DEBUG = '0'
    & $dead[0] --exact $dead[1] *> $null
    "with the shaders optimised, $($dead[1]) ends with 0x$('{0:x8}' -f $LASTEXITCODE)"
    Remove-Item Env:WGPU_DEBUG
    $cdb = "${env:ProgramFiles(x86)}\Windows Kits\10\Debuggers\x64\cdb.exe"
    if (Test-Path $cdb) {
        '-- the debugger'
        & $cdb -g -G -c 'k 25; lmvm d3d10warp; q' $dead[0] --exact $dead[1] 2>&1 | Select-Object -Last 60
    }
    '-- the event log'
    Start-Sleep 5
    Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = 'Application Error'; StartTime = $began } `
        -ErrorAction SilentlyContinue | Select-Object -First 3 | ForEach-Object { $_.Message }
}
exit 0
