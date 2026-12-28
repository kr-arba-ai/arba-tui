@echo off
rem Opens the monitor in a new Windows Terminal window. Builds it on first run.
rem Pass --demo to try it with fake local servers.
cd /d "%~dp0"
if not exist target\release\arba-server-monitor.exe cargo build --release || (pause & exit /b 1)
start "" wt.exe -w new --size 140,42 -d "%~dp0." "%~dp0target\release\arba-server-monitor.exe" %*
