# Builds the JAR that runs Java IR plugins, from the Java sources in src/ and the classes in this
# directory. Needs a JDK 17 or later; downloads nothing.
param([Parameter(Mandatory)] [string] $Output)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$Output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)

$candidates = @()
if ($env:JAVA_HOME) { $candidates += Join-Path $env:JAVA_HOME 'bin' }
$command = Get-Command javac -ErrorAction SilentlyContinue
if ($command) { $candidates += Split-Path -Parent $command.Source }
$installed = Get-ChildItem -Path (Join-Path $env:ProgramFiles 'Java\jdk*'), (Join-Path $env:ProgramFiles 'Eclipse Adoptium\jdk*'), (Join-Path $env:ProgramFiles 'Microsoft\jdk*') -Directory -ErrorAction SilentlyContinue
$candidates += $installed | ForEach-Object { Join-Path $_.FullName 'bin' }
$jdk = $null
foreach ($candidate in $candidates) {
    $javac = Join-Path $candidate 'javac.exe'
    if (!(Test-Path -LiteralPath $javac) -or !(Test-Path -LiteralPath (Join-Path $candidate 'jar.exe'))) { continue }
    # javac 8 writes its version to stderr, and so prints nothing here.
    $version = & cmd /c "`"$javac`" -version 2>nul"
    if ("$version" -match '^javac (\d+)' -and [int] $Matches[1] -ge 17) { $jdk = $candidate; break }
}
if (!$jdk) { throw 'A JDK 17 or later is required to build the IR worker.' }

$work = Join-Path ([IO.Path]::GetTempPath()) "rustoraja-ir-worker-$PID"
$classes = Join-Path $work 'classes'
$java = 'bms\player\beatoraja'
try {
    New-Item -ItemType Directory -Force $classes | Out-Null
    $libraries = 'gdx', 'jbms-parser', 'jbmstable-parser' | ForEach-Object { Join-Path $root "lib\$_.jar" }
    Push-Location $classes
    try {
        foreach ($library in $libraries) {
            & (Join-Path $jdk 'jar.exe') xf $library
            if ($LASTEXITCODE -ne 0) { throw "Cannot unpack $library." }
        }
    } finally { Pop-Location }
    Remove-Item -LiteralPath (Join-Path $classes 'META-INF\MANIFEST.MF'), (Join-Path $classes 'module-info.class') -ErrorAction SilentlyContinue

    # The classes of this directory replace the ones that would pull in the whole game.
    $sources = @(
        (Join-Path $root "src\$java\ir\IRWorkerMain.java"),
        (Join-Path $root "src\$java\TableDataAccessor.java"),
        (Join-Path $root "src\$java\song\SongDatabaseAccessor.java"),
        (Join-Path $PSScriptRoot "$java\MainController.java"),
        (Join-Path $PSScriptRoot "$java\MainLoader.java")
    )
    & (Join-Path $jdk 'javac.exe') -encoding UTF-8 --release 17 -nowarn -Xlint:none -proc:none -implicit:class -d $classes -sourcepath "$PSScriptRoot;$(Join-Path $root 'src')" -cp ($libraries -join ';') @sources
    if ($LASTEXITCODE -ne 0) { throw "Compiling the IR worker failed ($LASTEXITCODE)." }

    $jar = Join-Path $work 'ir-worker.jar'
    & (Join-Path $jdk 'jar.exe') cfe $jar bms.player.beatoraja.ir.IRWorkerMain -C $classes .
    if ($LASTEXITCODE -ne 0) { throw "Packing the IR worker failed ($LASTEXITCODE)." }
    New-Item -ItemType Directory -Force (Split-Path -Parent $Output) | Out-Null
    Copy-Item -LiteralPath $jar -Destination $Output -Force
    Write-Host "Built $Output"
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
