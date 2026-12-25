@echo off
setlocal

set "SRC=D:\Work\WorkPlan\rust\kria\Terminal\target\debug\kria-terminal.exe"
set "DST=D:\Work\WorkPlan\rust\kria\Terminal\kria-terminal.exe"

if not exist "%SRC%" (
    echo [ERROR] 找不到源文件: %SRC%
    exit /b 1
)

copy /Y "%SRC%" "%DST%" >nul
if errorlevel 1 (
    echo [ERROR]
    exit /b 1
)

echo [OK]
endlocal