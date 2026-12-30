@echo off
cd /d "%~dp0"
if not exist dist\FAH.exe call compilar.bat
start "" dist\FAH.exe
