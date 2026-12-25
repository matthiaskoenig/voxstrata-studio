# WARP as Microsoft releases it, for the tests on Windows (the CI runners have no GPU): put beside
# each test executable, where Direct3D 12 takes it before the one of Windows (as wgpu's own CI
# does). The WARP of Windows Server 2025 (10.0.26100.33648) takes the process down in the mesh
# kernels: an access violation as it compiles a compute shader at the first submit, in
# d3d10warp!ComputeShaderTransformer::ConstructLoadStoreSets (from Task_CompileShader), its shader
# optimised or not. The package has fixed since "a crash while compiling compute shaders with
# non-uniform control flow" (1.0.15). `target/test-executables.txt` lists the executables.
$ErrorActionPreference = 'Stop'
$version = '1.0.20'
$sha256 = 'E5FE5DE661CE98B58EF9CFB736E73C0A7A2623D3BBF5F14839B2D55566D87E40'

$dir = Join-Path $env:RUNNER_TEMP 'warp'
New-Item -ItemType Directory -Force $dir | Out-Null
$zip = Join-Path $dir 'warp.zip'
Invoke-WebRequest "https://www.nuget.org/api/v2/package/Microsoft.Direct3D.WARP/$version" `
    -OutFile $zip -MaximumRetryCount 5 -RetryIntervalSec 5
$found = (Get-FileHash $zip -Algorithm SHA256).Hash
if ($found -ne $sha256) { throw "WARP ${version}: sha256 $found, not $sha256" }
Expand-Archive $zip $dir -Force
$dll = Join-Path $dir 'build/native/bin/x64/d3d10warp.dll'

# Windows takes a WARP beside the executable in developer mode only
$unlock = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock'
if (-not (Test-Path $unlock)) { New-Item $unlock -Force | Out-Null }
Set-ItemProperty $unlock AllowDevelopmentWithoutDevLicense 1 -Type DWord

$folders = Get-Content 'target/test-executables.txt' | Split-Path | Sort-Object -Unique
$folders | ForEach-Object { Copy-Item $dll $_ }
"WARP $version beside the executables of $(@($folders).Count) folders"
