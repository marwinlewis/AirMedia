@echo off
setlocal
echo Starting AirMedia Player Production Build...
powershell -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0scripts\build_windows.ps1" %*
if %ERRORLEVEL% neq 0 (
    echo Build failed with error code %ERRORLEVEL%
    exit /b %ERRORLEVEL%
)
echo Build completed successfully.
endlocal
