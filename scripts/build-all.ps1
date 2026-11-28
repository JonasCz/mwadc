<#
.SYNOPSIS
  Build the mwadc CLI, mirror this repository into MISRC-GUI (third_party/mwadc) and build MISRC-GUI.

.DESCRIPTION
  1. scripts\build.ps1: dist\mwadc.exe (no MISRC-GUI dependency).
  2. Mirror the working tree of this repository (tracked files plus new files git does not ignore, so
     uncommitted changes are included) into <MisrcGui>\third_party\mwadc. Files there that this
     repository no longer has are deleted; files MISRC-GUI's git ignores there (target\, docs\datasheets\)
     are left alone. AGENTS.md and CLAUDE.md are written into the mirror so that people and coding
     agents working in MISRC-GUI make mwadc changes here instead. Nothing is committed in MISRC-GUI.
  3. Build MISRC-GUI's misrc_gui target and mwadc_ffi.dll (meson -Dmwadc=enabled; no mwadc.exe) with the
     MSYS2 UCRT64 toolchain.

.PARAMETER MisrcGui
  MISRC-GUI checkout. Default: MISRC-GUI next to this repository.

.PARAMETER BuildDir
  Meson build directory, relative to MisrcGui. Configured with MesonArgs if it does not exist yet.

.PARAMETER MesonArgs
  Extra `meson setup` options for a new build directory (-Dmwadc=enabled is always added).

.PARAMETER Msys2
  MSYS2 root (its ucrt64\bin has meson, ninja and gcc).

.PARAMETER SkipCli / SkipSync / SkipGui
  Leave out a step.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\build-all.ps1
  powershell -ExecutionPolicy Bypass -File scripts\build-all.ps1 -SkipGui
#>
param(
    [string]$MisrcGui = "",
    [string]$BuildDir = ".deps\build-gui",
    [string[]]$MesonArgs = @("-Drtlsdr=disabled", "-Dmodern_monitor_codecs=disabled"),
    [string]$Msys2 = "C:\msys64",
    [switch]$SkipCli,
    [switch]$SkipSync,
    [switch]$SkipGui
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if (-not $MisrcGui) { $MisrcGui = Join-Path (Split-Path -Parent $root) "MISRC-GUI" }
$MisrcGui = (Resolve-Path $MisrcGui).Path
$mirrorRel = "third_party/mwadc"
$mirror = Join-Path $MisrcGui $mirrorRel
$upstreamUrl = "https://github.com/JonasCz/mwadc"

function Invoke-Checked([string]$exe, [string[]]$argv) {
    Write-Host "> $exe $($argv -join ' ')"
    & $exe @argv
    if ($LASTEXITCODE -ne 0) { throw "$exe failed (exit $LASTEXITCODE)" }
}

# git ls-files as a list of repo-relative paths with '/' separators
function Get-GitFiles([string]$repo, [string[]]$pathspec) {
    $out = & git -C $repo -c core.quotepath=off ls-files --cached --others --exclude-standard -z -- @pathspec
    if ($LASTEXITCODE -ne 0) { throw "git ls-files failed in $repo" }
    # deleted-but-tracked files are still listed by --cached; keep only what exists
    @(($out -join "") -split "`0" | Where-Object { $_ -and (Test-Path -LiteralPath (Join-Path $repo $_) -PathType Leaf) })
}

# ---- 1. CLI -------------------------------------------------------------------------------------
if (-not $SkipCli) {
    Write-Host "== mwadc CLI"
    & (Join-Path $PSScriptRoot "build.ps1")
}

# ---- 2. mirror into MISRC-GUI -------------------------------------------------------------------
if (-not $SkipSync) {
    Write-Host "== mirror $root -> $mirror"
    if (-not (Test-Path (Join-Path $MisrcGui "misrc_tools\meson.build"))) {
        throw "$MisrcGui does not look like a MISRC-GUI checkout (no misrc_tools\meson.build)"
    }
    $generated = @("AGENTS.md", "CLAUDE.md")
    $src = Get-GitFiles $root @(".")
    foreach ($g in $generated) {
        if ($src -contains $g) { throw "$g exists in mwadc; it is generated in the mirror only" }
    }
    $keep = @{}
    foreach ($f in $src + $generated) { $keep[$f] = $true }

    # delete mirror files this repo no longer has (only ones MISRC-GUI's git would track)
    $removed = 0
    if (Test-Path $mirror) {
        foreach ($f in (Get-GitFiles $MisrcGui @($mirrorRel))) {
            $rel = $f.Substring($mirrorRel.Length + 1)
            if (-not $keep.ContainsKey($rel)) {
                Remove-Item -LiteralPath (Join-Path $MisrcGui $f) -Force
                $removed++
            }
        }
        # drop directories left empty (deepest first), but not ignored build output
        Get-ChildItem $mirror -Recurse -Directory | Sort-Object { $_.FullName.Length } -Descending |
            Where-Object { -not (Get-ChildItem -LiteralPath $_.FullName -Force) } |
            ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force }
    }

    # copy (byte for byte, so LF line endings stay LF)
    $copied = 0
    foreach ($f in $src) {
        $from = Join-Path $root $f
        $to = Join-Path $mirror $f
        $dir = Split-Path -Parent $to
        if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        $same = (Test-Path -LiteralPath $to) -and
            ((Get-FileHash -LiteralPath $from).Hash -eq (Get-FileHash -LiteralPath $to).Hash)
        if (-not $same) { Copy-Item -LiteralPath $from -Destination $to -Force; $copied++ }
    }

    $rev = (& git -C $root rev-parse --short HEAD).Trim()
    $dirty = if (& git -C $root status --porcelain) { " plus uncommitted changes" } else { "" }
    $note = @"
# third_party/mwadc is a mirror: do not edit it here

Everything in this directory is copied from the standalone mwadc repository,
$upstreamUrl (commit $rev$dirty), by that repository's
``scripts/build-all.ps1``. The next sync overwrites any change made here and deletes files
that mwadc does not have.

**Coding agents and contributors:** make changes to mwadc (``core/``, ``cli/``, the C API in
``ffi/`` and ``ffi/include/mwadc.h``, ``docs/``, ``tools/``, ``scripts/``) in
$upstreamUrl, then run its ``scripts/build-all.ps1`` to bring them here.
If you only have this checkout, describe the needed mwadc change instead of editing these files.

The MISRC-GUI side of the integration belongs to MISRC-GUI and is edited here as usual:
``misrc_tools/misrc_gui/input/gui_mwadc.c``, ``gui_mwadc.h`` and the ``mwadc`` parts of
``misrc_tools/meson.build`` / ``meson_options.txt``.
"@
    $note = $note -replace "`r`n", "`n"
    $utf8 = New-Object System.Text.UTF8Encoding $false
    foreach ($g in $generated) {
        [IO.File]::WriteAllText((Join-Path $mirror $g), $note + "`n", $utf8)
    }
    Write-Host "mirrored $($src.Count) files ($copied updated, $removed removed); MISRC-GUI changes are not committed"
}

# ---- 3. MISRC-GUI (GUI + mwadc_ffi.dll, no mwadc CLI) -------------------------------------------
if (-not $SkipGui) {
    Write-Host "== MISRC-GUI"
    $ucrt = Join-Path $Msys2 "ucrt64\bin"
    if (-not (Test-Path (Join-Path $ucrt "meson.exe"))) {
        throw "meson not found in $ucrt (install MSYS2 UCRT64 with mingw-w64-ucrt-x86_64-meson, or pass -Msys2)"
    }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "cargo not found; MISRC-GUI's meson build needs it for mwadc_ffi.dll"
    }
    $env:PATH = "$ucrt;$env:PATH"
    if (-not $env:HOME) { $env:HOME = $env:USERPROFILE }   # meson under MSYS2 python wants it
    Push-Location $MisrcGui
    try {
        if (-not (Test-Path (Join-Path $BuildDir "build.ninja"))) {
            Invoke-Checked "meson" (@("setup", $BuildDir, "misrc_tools", "-Dbuildtype=release", "-Dmwadc=enabled") + $MesonArgs)
        } else {
            Invoke-Checked "meson" @("configure", $BuildDir, "-Dmwadc=enabled")
        }
        # ninja rather than `meson compile <target>`: ninja regenerates build.ninja first when meson.build
        # changed, while meson compile resolves target names from the previous configuration.
        Invoke-Checked "ninja" @("-C", $BuildDir, "misrc_gui.exe", "mwadc_ffi.dll")
        $bin = (Resolve-Path $BuildDir).Path
        Write-Host ""
        Write-Host "built $bin\misrc_gui.exe and $bin\mwadc_ffi.dll (run them from the same folder)"
    } finally {
        Pop-Location
    }
}
