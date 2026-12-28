@echo off
rem Opens the screensaver menu in a new full screen Windows Terminal window. Builds it on first run.
cd /d "%~dp0"
if not exist target\release\arba-saver.exe cargo build --release || (pause & exit /b 1)
start "" wt.exe -w new --fullscreen "%~dp0target\release\arba-saver.exe" %*
