# Run from a Visual Studio 2022 x64 Developer PowerShell.
[CmdletBinding()]
param([switch]$Offline, [switch]$Smoke)
$ErrorActionPreference = "Stop"
$root = (Resolve-Path "$PSScriptRoot/../..").Path
if ($env:VSCMD_ARG_TGT_ARCH -notin @('x64','amd64')) { throw "Use an x64 MSVC developer shell." }
$deps = @($env:OPUS_LIB_DIR)
$features = @()
if (!$Offline) {
    $deps += $env:DATACHANNEL_LIB_DIR
    $features = @('--features','native')
}
foreach ($dir in $deps) {
    if (!$dir -or ![IO.Path]::IsPathFullyQualified($dir) -or !(Test-Path -LiteralPath $dir -PathType Container)) {
        throw "Set absolute OPUS_LIB_DIR and DATACHANNEL_LIB_DIR with the vendor import libraries."
    }
}
$libs = @(
    "$env:OPUS_LIB_DIR/opus.lib", "kernel32.lib", "ntdll.lib", "user32.lib", "gdi32.lib",
    "shell32.lib", "comctl32.lib", "comdlg32.lib", "advapi32.lib", "ole32.lib", "oleaut32.lib",
    "uuid.lib", "propsys.lib", "mmdevapi.lib", "windowsapp.lib", "runtimeobject.lib", "strmiids.lib",
    "mfuuid.lib", "mfplat.lib", "wmcodecdspuuid.lib", "dxguid.lib", "d3d11.lib", "delayimp.lib",
    "ws2_32.lib", "crypt32.lib", "secur32.lib", "ncrypt.lib", "bcrypt.lib", "userenv.lib",
    "synchronization.lib", "dbghelp.lib", "iphlpapi.lib", "winmm.lib"
)
if (!$Offline) { $libs += "$env:DATACHANNEL_LIB_DIR/datachannel.lib" }
$compiler = @('/nologo','/std:c++20','/utf-8','/EHsc','/O2','/MD','/permissive-','/Zc:__cplusplus','/W4',
              '/DUNICODE','/D_UNICODE','/D_WIN32_WINNT=0x0A00','/DWINVER=0x0A00','/guard:cf')
$work = "$root/target/win32"
$name = 'PicoVoice-windows-x64'
if ($Offline) { $name += '-offline' }
$dist = "$root/dist"
$package = "$work/$name-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Force -Path $package,$dist | Out-Null

Push-Location $root
try {
    cargo build --release --locked -p pico-core @features
    if ($LASTEXITCODE) { throw "Rust build failed" }
} finally { Pop-Location }

# Copy the dependency closure from the two trusted build prefixes only. Do not
# copy an entire package-manager bin/ or DLLs discovered in user PATH.
function Copy-Imports([string]$binary) {
    $imports = dumpbin.exe /nologo /dependents $binary
    if ($LASTEXITCODE) { throw "Cannot read PE imports" }
    foreach ($line in $imports) {
        if ($line -notmatch '^\s*([\w.-]+\.dll)\s*$') { continue }
        $leaf = $Matches[1]
        if (Test-Path -LiteralPath "$package/$leaf") { continue }
        if (Test-Path -LiteralPath "$env:SystemRoot/System32/$leaf") { continue }
        foreach ($dir in $deps) {
            $source = "$dir/../bin/$leaf"
            if (Test-Path -LiteralPath $source -PathType Leaf) {
                Copy-Item -LiteralPath $source -Destination $package
                Copy-Imports "$package/$leaf"
                break
            }
        }
        if (!(Test-Path -LiteralPath "$package/$leaf") -and $leaf -notlike 'api-ms-*') {
            throw "Unresolved runtime DLL $leaf"
        }
    }
}

Push-Location $work
try {
    cl.exe @compiler "$PSScriptRoot/tests/policy.cpp" /Fe:policy.exe
    if ($LASTEXITCODE) { throw "Test build failed" }
    & ./policy.exe
    if ($LASTEXITCODE) { throw "Policy tests failed" }

    $exe = "$package/PicoVoice.exe"
    $sources = @("$PSScriptRoot/app.cpp","$PSScriptRoot/audio.cpp","$PSScriptRoot/video.cpp")
    cl.exe @compiler @sources "/Fe:$exe" /link "$root/target/release/pico_core.lib" @libs /SUBSYSTEM:WINDOWS /MACHINE:X64 /GUARD:CF /DYNAMICBASE /NXCOMPAT /OPT:REF /OPT:ICF /DELAYLOAD:mfplat.dll /DELAYLOAD:d3d11.dll "/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    if ($LASTEXITCODE) { throw "Native build failed" }
    # These app-owned libraries are never satisfied by a machine-wide installation.
    Copy-Item -LiteralPath "$env:OPUS_LIB_DIR/../bin/opus.dll" -Destination $package
    Copy-Imports "$package/opus.dll"
    if (!$Offline) {
        Copy-Item -LiteralPath "$env:DATACHANNEL_LIB_DIR/../bin/datachannel.dll" -Destination $package
        Copy-Imports "$package/datachannel.dll"
    }
    Copy-Imports $exe
    Copy-Item -LiteralPath $env:OPUS_LICENSE -Destination "$package/LICENSE-opus.txt"
    if (!$Offline) {
        Copy-Item -LiteralPath $env:RTC_LICENSE -Destination "$package/LICENSE-datachannel.txt"
    }
    if ($Smoke) {
        $p = Start-Process -PassThru -FilePath $exe -ArgumentList '--smoke'
        if (!$p.WaitForExit(20000)) {
            $p.Kill()
            throw "Desktop smoke test timed out"
        }
        if ($p.ExitCode) { throw "Desktop smoke test failed ($($p.ExitCode))" }
    }
    $zip = "$dist/$name.zip"
    Compress-Archive -Force -Path "$package/*" -DestinationPath $zip
    Write-Output "$zip ($((Get-Item -LiteralPath $zip).Length) bytes)"
} finally { Pop-Location }
