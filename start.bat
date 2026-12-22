@echo off
chcp 65001 >nul
cd /d "%~dp0"

set "PY=python"
if exist ".venv\Scripts\python.exe" set "PY=.venv\Scripts\python.exe"

%PY% -c "import flask" 1>nul 2>nul
if errorlevel 1 (
    echo.
    echo Flask не установлен. Выполните один раз:
    echo     python -m venv .venv
    echo     .venv\Scripts\python.exe -m pip install -r requirements.txt
    echo.
    pause
    exit /b 1
)

echo Запускаю конструктор путевых схем станции...
%PY% app.py %*
pause
