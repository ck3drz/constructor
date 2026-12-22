@echo off
setlocal
chcp 65001 >nul
cd /d "%~dp0"

set "PY_EXE="
if exist "%~dp0.venv\Scripts\python.exe" set "PY_EXE=%~dp0.venv\Scripts\python.exe"
if not defined PY_EXE (
    where py >nul 2>nul
    if not errorlevel 1 set "PY_EXE=py"
)
if not defined PY_EXE (
    where python >nul 2>nul
    if not errorlevel 1 set "PY_EXE=python"
)
if not defined PY_EXE (
    echo Python не найден. Установите Python 3 и выполните:
    echo     python -m venv .venv
    echo     .venv\Scripts\python.exe -m pip install -r requirements.txt
    echo.
    pause
    exit /b 1
)

"%PY_EXE%" -c "import flask" >nul 2>nul
if errorlevel 1 (
    echo.
    echo Flask не установлен. Выполните один раз:
    echo     "%PY_EXE%" -m pip install -r requirements.txt
    echo.
    pause
    exit /b 1
)

echo Запускаю конструктор путевых схем станции...
"%PY_EXE%" "%~dp0app.py" %*
set "EXITCODE=%ERRORLEVEL%"
if not "%EXITCODE%"=="0" pause
exit /b %EXITCODE%
