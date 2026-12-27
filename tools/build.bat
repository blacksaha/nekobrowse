@echo off
rem Build wrapper: loads MSVC environment (link.exe + Windows SDK), then runs cargo.
rem Usage: tools\build.bat <cargo args>   e.g.  tools\build.bat build --release
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
cd /d "%~dp0.."
cargo +stable-x86_64-pc-windows-msvc %*
exit /b %ERRORLEVEL%
