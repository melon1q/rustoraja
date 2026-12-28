param(
    [switch] $DebugBuild,
    [switch] $SmokeTest
)

$ErrorActionPreference = 'Stop'
$project = $PSScriptRoot
$root = Split-Path -Parent $project
$cargo = Get-Command cargo -ErrorAction SilentlyContinue
$cargoPath = if ($cargo) { $cargo.Source } else { Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
if (!(Test-Path -LiteralPath $cargoPath)) { throw 'Rustup and Cargo are required.' }

# Prefer Ninja if available, including the copy shipped with Visual Studio.
# The cmake crate sets up the MSVC compiler environment automatically.
$oldGenerator = $env:CMAKE_GENERATOR
$oldPath = $env:Path
$oldVideo = $env:SDL_VIDEODRIVER
$oldAudio = $env:SDL_AUDIODRIVER
try {
    if (!$env:CMAKE_GENERATOR) {
        $ninja = Get-Command ninja -ErrorAction SilentlyContinue
        if (!$ninja) {
            $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
            if (Test-Path -LiteralPath $vswhere) {
                $installation = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1
                if ($installation) {
                    $directory = Join-Path $installation 'Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja'
                    if (Test-Path -LiteralPath (Join-Path $directory 'ninja.exe')) {
                        $env:Path = "$directory;$env:Path"
                        $ninja = Get-Command ninja -ErrorAction SilentlyContinue
                    }
                }
            }
        }
        if ($ninja) { $env:CMAKE_GENERATOR = 'Ninja' }
    }

    Push-Location $root
    try {
        $cargoArgs = @('build', '--manifest-path', (Join-Path $project 'Cargo.toml'), '--locked', '--bin', 'rustoraja')
        $profile = 'debug'
        if (!$DebugBuild) { $cargoArgs += '--release'; $profile = 'release' }
        & $cargoPath @cargoArgs
        if ($LASTEXITCODE -ne 0) { throw "Cargo build failed ($LASTEXITCODE)." }

        $executable = Join-Path $project "target\$profile\rustoraja.exe"
        Write-Host "Built $executable"
        # Only the IR plugins need it, so the program can be built without a JDK.
        try {
            & (Join-Path $project 'ir-worker\build.ps1') -Output (Join-Path $project "target\$profile\ir-worker.jar")
        } catch {
            Write-Warning "IR plugins will not be available: $_"
        }
        if ($SmokeTest) {
            $env:SDL_VIDEODRIVER = 'dummy'
            $env:SDL_AUDIODRIVER = 'dummy'
            & $executable --root $root --smoke-test
            if ($LASTEXITCODE -ne 0) { throw "Native smoke test failed ($LASTEXITCODE)." }
        }
    } finally { Pop-Location }
} finally {
    $env:CMAKE_GENERATOR = $oldGenerator
    $env:Path = $oldPath
    $env:SDL_VIDEODRIVER = $oldVideo
    $env:SDL_AUDIODRIVER = $oldAudio
}
