@echo off
chcp 65001 >nul
setlocal enabledelayedexpansion

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"

echo [1/3] 构建前端资源 (desktop)...
cd /d "%ROOT%\desktop"
call npm.cmd run build
if errorlevel 1 (
    echo [错误] 前端构建失败！
    goto :fail
)

echo.
echo [2/3] 编译桌面端 Release 程序 (Rust + Tauri)...
cd /d "%ROOT%\desktop\src-tauri"
cargo build --release --features custom-protocol
if errorlevel 1 (
    echo [错误] Rust 编译失败！
    goto :fail
)

echo.
echo [3/3] 更新根目录 diting-desktop.exe...
tasklist /FI "IMAGENAME eq diting-desktop.exe" 2>nul | find /I "diting-desktop.exe" >nul
if not errorlevel 1 (
    echo 检测到正在运行的 diting-desktop.exe，正在关闭以替换文件...
    taskkill /F /IM diting-desktop.exe >nul 2>&1
    timeout /t 1 /nobreak >nul
)

copy /Y "%ROOT%\desktop\src-tauri\target\release\diting-desktop.exe" "%ROOT%\diting-desktop.exe" >nul
if errorlevel 1 (
    echo [错误] 复制 exe 失败，请确认 diting-desktop.exe 未被占用！
    goto :fail
)

echo.
echo [完成] 已生成最新程序：%ROOT%\diting-desktop.exe
if /I not "%~1"=="--no-pause" pause
exit /b 0

:fail
echo.
if /I not "%~1"=="--no-pause" pause
exit /b 1
