@echo off
rem Opens the launcher in a new Windows Terminal window. Builds it on first run.
cd /d "%~dp0"
if not exist target\release\arba-launcher.exe cargo build --release || (pause & exit /b 1)
start "" wt.exe -w new --size 130,38 "%~dp0target\release\arba-launcher.exe"
