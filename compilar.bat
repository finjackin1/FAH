@echo off
rem compilar.bat = dist\ ; compilar.bat <pasta> = <pasta>\FAH and <pasta>\FAH-win-x64.zip, ready to publish
setlocal
cd /d "%~dp0"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "SAI=dist"
if not "%~1"=="" set "SAI=%~f1\FAH"
rem the paths of this PC stay out of the program
cargo build --release --locked --config "build.rustflags=['--remap-path-prefix=%USERPROFILE%=pc','--remap-path-prefix=%CD%=FAH']" || goto erro
if not exist "%SAI%\licencas" mkdir "%SAI%\licencas"
copy /y target\release\FAH.exe "%SAI%\FAH.exe" >nul || goto erro
rem Microsoft runtime beside the program: a clean Windows may not have it
set "VS="
for /f "usebackq delims=" %%v in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath`) do set "VS=%%v"
for /d %%d in ("%VS%\VC\Redist\MSVC\14.*") do for /d %%c in ("%%d\x64\Microsoft.VC*.CRT") do for %%f in (msvcp140 msvcp140_1 vcruntime140 vcruntime140_1) do copy /y "%%c\%%f.dll" "%SAI%" >nul
for %%f in (msvcp140 msvcp140_1 vcruntime140 vcruntime140_1) do if not exist "%SAI%\%%f.dll" goto erro
copy /y dados\licencas\*.txt "%SAI%\licencas" >nul
copy /y LICENSE "%SAI%\licencas\FAH.txt" >nul
copy /y THIRD-PARTY-NOTICES.txt "%SAI%\licencas" >nul
if not "%~1"=="" "%SystemRoot%\System32\tar.exe" -a -c -f "%~f1\FAH-win-x64.zip" -C "%~f1" FAH || goto erro
exit /b 0
:erro
echo Nao compilou.
if "%~1"=="" pause
exit /b 1
