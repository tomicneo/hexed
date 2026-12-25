# Builds hexed.exe as it is passed on. Rust writes the paths of the source files into a program, for the
# messages of a panic, and with them the name of whoever built it. Here they are cut down to what is public.
$ErrorActionPreference = 'Stop'
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
$cut = "$PSScriptRoot=hexed", "$cargo=cargo", "$(rustc --print sysroot)=rust" | ForEach-Object { "'--remap-path-prefix=$_'" }
cargo build --release --manifest-path "$PSScriptRoot\Cargo.toml" --config "target.x86_64-pc-windows-msvc.rustflags=[$($cut -join ',')]" @args
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$exe = "$PSScriptRoot\target\release\hexed.exe"
$text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($exe)) -replace "`0"
if ($text -match [regex]::Escape($HOME)) { throw "$exe still contains the path of your home folder" }
$exe
