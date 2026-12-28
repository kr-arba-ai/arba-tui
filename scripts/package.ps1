# 紐⑤뱺 ?꾨줈洹몃옩??release濡?鍮뚮뱶?섍퀬 諛고룷???뺤텞 ?뚯씪??留뚮뱺??
# 寃곌낵: dist/arba-tui-windows-x64.zip
$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot -Parent
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist 'arba-tui'
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Path (Join-Path $stage 'bin') | Out-Null

# 실행 파일에 이 PC의 사용자 이름과 폴더 경로가 남지 않게 하고, C 런타임을 실행 파일에 포함한다.
# RUSTFLAGS는 각 폴더의 .cargo/config.toml 설정을 덮어쓰므로 crt-static도 함께 넣는다.
$env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$env:USERPROFILE=~ --remap-path-prefix=$root=arba-tui"

foreach ($dir in Get-ChildItem $root -Directory -Filter 'arba-*-tui') {
    Push-Location $dir.FullName
    cargo build --release
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "鍮뚮뱶 ?ㅽ뙣: $($dir.Name)" }
    Pop-Location
    foreach ($exe in Get-ChildItem (Join-Path $dir.FullName 'target\release') -Filter '*.exe') {
        if ($dir.Name -eq 'arba-launcher-tui') { Copy-Item $exe.FullName $stage }
        else { Copy-Item $exe.FullName (Join-Path $stage 'bin') }
    }
}

Copy-Item (Join-Path $root 'arba-launcher-tui\programs.toml') $stage
Copy-Item (Join-Path $root 'arba-server-monitor-tui\servers.example.toml') $stage
Copy-Item (Join-Path $root 'README.md') $stage
Copy-Item (Join-Path $root 'arba-earth-monitor-tui\assets\LICENSE-world-atlas.txt') $stage

$zip = Join-Path $dist 'arba-tui-windows-x64.zip'
Compress-Archive -Path $stage -DestinationPath $zip
Get-Item $zip | Select-Object Name, @{n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }


