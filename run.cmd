@echo off
cd /d "%~dp0"
if not exist "target\release\ym_rs_gui.exe" (
  echo Build first: cargo build --release
  pause
  exit /b 1
)
start "" "target\release\ym_rs_gui.exe"
