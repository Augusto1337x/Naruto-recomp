@echo off
setlocal
cd /d "%~dp0"

set "EXE=target\release\naruto_recomp.exe"

if exist "%EXE%" (
  echo Iniciando Naruto (recomp)...
  "%EXE%"
) else (
  echo Compilando o recomp (primeira vez, pode demorar)...
  cargo run --release
)

if errorlevel 1 pause
endlocal
