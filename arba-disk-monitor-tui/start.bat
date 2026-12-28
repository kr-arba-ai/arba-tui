@echo off
rem Opens the monitor in a new Windows Terminal window. Builds it on first run.
cd /d "%~dp0"
if not exist target\release\arba-diskmon.exe cargo build --release || (pause & exit /b 1)
start "" wt.exe -w new --size 150,42 "%~dp0target\release\arba-diskmon.exe" %*
