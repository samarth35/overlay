@echo off
setlocal
python.exe -c "import sys; import tkinter; sys.exit(sys.version_info < (3, 10))" >nul 2>nul
if not errorlevel 1 (
    python.exe "%~dp0overlay.py"
    if errorlevel 1 pause
    exit /b
)
py.exe -3 -c "import sys; import tkinter; sys.exit(sys.version_info < (3, 10))" >nul 2>nul
if not errorlevel 1 (
    py.exe -3 "%~dp0overlay.py"
    if errorlevel 1 pause
    exit /b
)
echo Choice Overlay needs Python 3.10 or later for Windows with Tcl/Tk enabled.
echo https://www.python.org/downloads/windows/
pause
exit /b 1
