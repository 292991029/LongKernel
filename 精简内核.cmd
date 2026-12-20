@echo off
setlocal
pushd "%~dp0"
set "PYTHONUTF8=1"
set "LK_PY=python"
if exist ".venv\Scripts\python.exe" set "LK_PY=.venv\Scripts\python.exe"
"%LK_PY%" lab.py core %*
set "LK_RESULT=%ERRORLEVEL%"
if not "%LK_RESULT%"=="0" pause
popd
exit /b %LK_RESULT%
