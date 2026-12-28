@echo off
setlocal

set "SRC=D:\Work\WorkPlan\rust\kria\Terminal\target\debug\kria-terminal.exe"
set "DST=D:\Work\WorkPlan\rust\kria\Terminal\kria-terminal.exe"

if not exist "%SRC%" (
    <nul set /p "=[ERROR] 找不到源文件: %SRC%"
    exit /b 1
)

copy /Y "%SRC%" "%DST%" >nul
if errorlevel 1 (
    <nul set /p "=[ERROR]"
    exit /b 1
)

<nul set /p "=[OK]"
endlocal